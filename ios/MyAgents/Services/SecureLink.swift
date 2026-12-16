import CryptoKit
import Foundation
import Network

enum WSConnectionState: Equatable {
    case disconnected
    case connecting
    case connected
    case reconnecting
}

/// Дорога до ПК. Шифрование одинаковое на обеих, разница только в скорости.
enum LinkRoute: String {
    /// Напрямую по Wi-Fi, когда телефон и ПК в одной сети.
    case lan
    /// Через встроенный туннель Cloudflare: мобильный интернет, чужой Wi-Fi.
    case tunnel
}

enum LinkError: LocalizedError, Equatable {
    case unreachable
    case closed
    case timeout
    case serverMismatch
    case badResponse

    var errorDescription: String? {
        switch self {
        case .unreachable:
            return L("Нет связи с ПК: проверьте, что My Agents запущен на компьютере", "Can't reach the computer: check that My Agents is running")
        case .closed:
            return L("Соединение с ПК прервалось", "The connection to the computer was interrupted")
        case .timeout:
            return L("ПК не ответил вовремя", "The computer did not answer in time")
        case .serverMismatch:
            return L("Ответил не тот ПК: ключ не совпадает с QR-кодом", "A different computer answered: its key does not match the QR code")
        case .badResponse:
            return L("Непонятный ответ ПК", "Unexpected reply from the computer")
        }
    }
}

struct LinkEndpoints: Equatable {
    /// Адреса ПК в локальной сети вида `192.168.1.42:8787`.
    var lanHosts: [String]
    /// `https://….trycloudflare.com`
    var tunnelURL: String?
}

struct LinkKeys {
    /// Постоянный открытый ключ ПК из QR-кода.
    let serverKey: Data
    let phoneKey: Curve25519.KeyAgreement.PrivateKey
}

/// Ответ на один запрос внутри шифра.
struct StreamResult {
    let status: Int
    let headers: [String: String]
    let body: Data
    /// Куда записан ответ, если просили сохранить в файл.
    let file: URL?
}

enum RequestBody {
    case none
    case data(Data)
    case file(URL)
}

/// Куда складывается ответ потока.
private final class StreamSink {
    let file: URL?
    private var handle: FileHandle?
    private var head = Data()
    private var headerParsed = false
    private var status = 0
    private var headers: [String: String] = [:]
    private var body = Data()
    private var outcome: Result<StreamResult, Error>?
    private var continuation: CheckedContinuation<StreamResult, Error>?

    init(file: URL?) {
        self.file = file
        if let file {
            FileManager.default.createFile(atPath: file.path, contents: nil)
            handle = try? FileHandle(forWritingTo: file)
        }
    }

    func append(_ chunk: Data) {
        guard outcome == nil else { return }
        if headerParsed {
            writeBody(chunk)
            return
        }
        head.append(chunk)
        guard let range = head.range(of: Data("\r\n\r\n".utf8)) else { return }
        let headText = String(decoding: head[head.startIndex..<range.lowerBound], as: UTF8.self)
        let rest = head.subdata(in: range.upperBound..<head.endIndex)
        head = Data()
        headerParsed = true
        var lines = headText.components(separatedBy: "\r\n")
        let statusLine = lines.isEmpty ? "" : lines.removeFirst()
        status = Int(statusLine.split(separator: " ").dropFirst().first ?? "") ?? 0
        for line in lines {
            guard let colon = line.firstIndex(of: ":") else { continue }
            let key = line[..<colon].trimmingCharacters(in: .whitespaces)
            headers[key] = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
        }
        writeBody(rest)
    }

    private func writeBody(_ data: Data) {
        guard !data.isEmpty else { return }
        if let handle {
            handle.write(data)
        } else {
            body.append(data)
        }
    }

    func finish(reset: Bool) {
        try? handle?.close()
        handle = nil
        if reset || !headerParsed {
            complete(.failure(LinkError.badResponse))
        } else {
            complete(.success(StreamResult(status: status, headers: headers, body: body, file: file)))
        }
    }

    func complete(_ result: Result<StreamResult, Error>) {
        guard outcome == nil else { return }
        if case .failure = result {
            try? handle?.close()
            handle = nil
            if let file { try? FileManager.default.removeItem(at: file) }
        }
        outcome = result
        continuation?.resume(with: result)
        continuation = nil
    }

    /// Вызывается только изнутри `SecureSession`, как и всё остальное здесь.
    func attach(_ cont: CheckedContinuation<StreamResult, Error>) {
        if let outcome {
            cont.resume(with: outcome)
        } else {
            continuation = cont
        }
    }
}

/// Одно зашифрованное соединение с ПК. После рукопожатия каждое сообщение WebSocket —
/// зашифрованная запись; запросы приложения идут в ней потоками.
actor SecureSession {
    nonisolated let route: LinkRoute
    nonisolated let id = UUID()

    private static let chunk = 64 * 1024

    private let task: URLSessionWebSocketTask
    private let urlSession: URLSession
    private var sendCipher: E2E.Cipher
    private var recvCipher: E2E.Cipher
    private var nextStream: UInt32 = 1
    private var streams: [UInt32: StreamSink] = [:]
    private var closed = false
    private var retiring = false
    private var onEvent: (@Sendable (Data) -> Void)?
    private var onClose: (@Sendable () -> Void)?

    private init(route: LinkRoute, task: URLSessionWebSocketTask, urlSession: URLSession, send: E2E.Cipher, recv: E2E.Cipher) {
        self.route = route
        self.task = task
        self.urlSession = urlSession
        self.sendCipher = send
        self.recvCipher = recv
    }

    /// Открывает сокет и проходит рукопожатие. Ошибка — если ПК не ответил за `timeout`
    /// или ответил не тот ПК.
    static func open(url: URL, route: LinkRoute, keys: LinkKeys, timeout: TimeInterval) async throws -> SecureSession {
        // Время на рукопожатие ограничивает `timeout` ниже; таймаут запроса URLSession остаётся
        // обычным (60 с), чтобы тихое соединение между пингами не считалось зависшим.
        let config = URLSessionConfiguration.ephemeral
        config.waitsForConnectivity = false
        let urlSession = URLSession(configuration: config)
        let task = urlSession.webSocketTask(with: url)
        // По умолчанию у Apple лимит 1 МБ — длинные чаты обрывали бы соединение.
        task.maximumMessageSize = 32 * 1024 * 1024
        task.resume()
        let hs = E2E.hello(phone: keys.phoneKey, serverKey: keys.serverKey)
        let hello = hs.hello

        do {
            let reply: Data = try await withTaskCancellationHandler {
                try await withThrowingTaskGroup(of: Data.self) { group in
                    group.addTask {
                        try await task.send(.data(hello))
                        guard case let .data(data) = try await task.receive() else {
                            throw LinkError.badResponse
                        }
                        return data
                    }
                    group.addTask {
                        try await Task.sleep(nanoseconds: UInt64(timeout * 1_000_000_000))
                        throw LinkError.timeout
                    }
                    do {
                        guard let first = try await group.next() else { throw LinkError.badResponse }
                        group.cancelAll()
                        return first
                    } catch {
                        // receive() не всегда слышит отмену задачи — закрываем сам сокет.
                        task.cancel(with: .goingAway, reason: nil)
                        throw error
                    }
                }
            } onCancel: {
                task.cancel(with: .goingAway, reason: nil)
            }
            let (send, recv, _) = try E2E.finish(hs, phone: keys.phoneKey, reply: reply)
            try Task.checkCancellation()
            return SecureSession(route: route, task: task, urlSession: urlSession, send: send, recv: recv)
        } catch {
            task.cancel(with: .goingAway, reason: nil)
            urlSession.invalidateAndCancel()
            if let failure = error as? E2E.Failure, failure == .serverMismatch {
                throw LinkError.serverMismatch
            }
            throw error
        }
    }

    func start(onEvent: @escaping @Sendable (Data) -> Void, onClose: @escaping @Sendable () -> Void) {
        self.onEvent = onEvent
        self.onClose = onClose
        Task { await self.receiveLoop() }
    }

    private func receiveLoop() async {
        while !closed {
            do {
                let message = try await task.receive()
                guard case let .data(sealed) = message else { throw E2E.Failure.badRecord }
                let plain = try recvCipher.open(sealed)
                guard let rec = E2E.parseRecord(plain) else { throw E2E.Failure.badRecord }
                handle(kind: rec.kind, stream: rec.stream, payload: rec.payload)
            } catch {
                close()
                return
            }
        }
    }

    private func handle(kind: UInt8, stream: UInt32, payload: Data) {
        switch E2E.RecordKind(rawValue: kind) {
        case .event:
            onEvent?(payload)
        case .data:
            streams[stream]?.append(payload)
        case .end:
            streams.removeValue(forKey: stream)?.finish(reset: false)
            closeIfRetiredAndIdle()
        case .reset:
            streams.removeValue(forKey: stream)?.finish(reset: true)
            closeIfRetiredAndIdle()
        case nil:
            break
        }
    }

    /// Шифрование и постановка в очередь сокета — в одном шаге актора, поэтому записи уходят
    /// строго в порядке счётчика.
    private func sendRecord(_ kind: E2E.RecordKind, stream: UInt32, payload: Data = Data()) async throws {
        guard !closed else { throw LinkError.closed }
        let sealed = try sendCipher.seal(E2E.record(kind, stream: stream, payload: payload))
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            task.send(.data(sealed)) { error in
                if let error {
                    cont.resume(throwing: error)
                } else {
                    cont.resume()
                }
            }
        }
    }

    func sendEvent(_ json: Data) async throws {
        try await sendRecord(.event, stream: 0, payload: json)
    }

    /// Обычный HTTP-запрос в новом потоке.
    func request(head: Data, body: RequestBody, toFile: URL?, timeout: TimeInterval) async throws -> StreamResult {
        guard !closed else { throw LinkError.closed }
        let id = nextStream
        nextStream += 1
        let sink = StreamSink(file: toFile)
        streams[id] = sink

        let timer = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(timeout * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await self?.failStream(id, LinkError.timeout)
        }
        defer { timer.cancel() }

        return try await withTaskCancellationHandler {
            do {
                try await sendBody(id: id, head: head, body: body)
            } catch {
                failStream(id, error)
            }
            return try await withCheckedThrowingContinuation { cont in
                sink.attach(cont)
            }
        } onCancel: {
            Task { await self.failStream(id, CancellationError()) }
        }
    }

    private func sendBody(id: UInt32, head: Data, body: RequestBody) async throws {
        switch body {
        case .none:
            try await sendRecord(.data, stream: id, payload: head)
        case let .data(data):
            if head.count + data.count <= Self.chunk {
                try await sendRecord(.data, stream: id, payload: head + data)
            } else {
                try await sendRecord(.data, stream: id, payload: head)
                var offset = 0
                while offset < data.count {
                    let end = min(offset + Self.chunk, data.count)
                    try await sendRecord(.data, stream: id, payload: data.subdata(in: offset..<end))
                    offset = end
                }
            }
        case let .file(url):
            try await sendRecord(.data, stream: id, payload: head)
            let handle = try FileHandle(forReadingFrom: url)
            defer { try? handle.close() }
            while let chunk = try handle.read(upToCount: Self.chunk), !chunk.isEmpty {
                // ПК уже ответил (например, ошибкой) — дальше слать незачем.
                guard streams[id] != nil else { return }
                try await sendRecord(.data, stream: id, payload: chunk)
            }
        }
        try await sendRecord(.end, stream: id)
    }

    private func failStream(_ id: UInt32, _ error: Error) {
        guard let sink = streams.removeValue(forKey: id) else { return }
        sink.complete(.failure(error))
        if !closed {
            Task { try? await self.sendRecord(.reset, stream: id) }
        }
        closeIfRetiredAndIdle()
    }

    /// Проверка, что сокет жив (после возврата приложения из фона).
    func ping() async -> Bool {
        guard !closed else { return false }
        return await withCheckedContinuation { cont in
            task.sendPing { error in cont.resume(returning: error == nil) }
        }
    }

    /// Закрывает, когда допишутся текущие запросы: так переход с туннеля на Wi-Fi не обрывает загрузки.
    func retire() {
        retiring = true
        closeIfRetiredAndIdle()
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 120_000_000_000)
            await self?.close()
        }
    }

    private func closeIfRetiredAndIdle() {
        if retiring && streams.isEmpty {
            close()
        }
    }

    func close() {
        guard !closed else { return }
        closed = true
        task.cancel(with: .goingAway, reason: nil)
        urlSession.invalidateAndCancel()
        let pending = streams
        streams.removeAll()
        for sink in pending.values {
            sink.complete(.failure(LinkError.closed))
        }
        onClose?()
    }
}

/// Связь с ПК: выбирает дорогу (Wi-Fi напрямую или туннель), держит одно зашифрованное
/// соединение и переподключается. Через неё идут и события, и все запросы `APIClient`.
@MainActor
final class SecureLink {
    var onStateChange: ((WSConnectionState) -> Void)?
    var onMessage: ((WsIncoming) -> Void)?
    var onConnectionLost: (() -> Void)?
    var onReconnect: (() -> Void)?
    /// ПК сообщил свежие адреса (или их нашли через канал обнаружения): их стоит сохранить.
    var onEndpoints: ((LinkEndpoints) -> Void)?
    var onRouteChange: ((LinkRoute?) -> Void)?

    private(set) var endpoints = LinkEndpoints(lanHosts: [], tunnelURL: nil)
    private(set) var route: LinkRoute?

    private var keys: LinkKeys?
    private var discovery: (topic: String, key: String)?
    private var session: SecureSession?
    private var isActive = false
    private var connectTask: Task<Void, Never>?
    private var reconnectTask: Task<Void, Never>?
    private var pingTask: Task<Void, Never>?
    private var lanProbeTask: Task<Void, Never>?
    private var reconnectAttempt = 0
    private var everConnected = false
    private var subscribedChat: (id: String, folder: String)?
    private var waiters: [UUID: CheckedContinuation<SecureSession, Error>] = [:]

    private let pathMonitor = NWPathMonitor()
    private var onLocalNetwork = false
    private var pathKnown = false

    private let encoder = JSONEncoder()

    init() {
        pathMonitor.pathUpdateHandler = { [weak self] path in
            let local = path.status == .satisfied && (path.usesInterfaceType(.wifi) || path.usesInterfaceType(.wiredEthernet))
            let satisfied = path.status == .satisfied
            Task { @MainActor in self?.pathChanged(local: local, satisfied: satisfied) }
        }
        pathMonitor.start(queue: DispatchQueue(label: "myagents.path"))
    }

    func configure(keys: LinkKeys, endpoints: LinkEndpoints, discovery: (topic: String, key: String)?) {
        self.keys = keys
        self.endpoints = endpoints
        self.discovery = discovery
    }

    func updateDiscovery(_ discovery: (topic: String, key: String)?) {
        self.discovery = discovery
    }

    var isConnected: Bool { session != nil }

    /// Начать держать связь. Если соединение уже есть, ничего не делает.
    func connect() {
        isActive = true
        if session == nil && connectTask == nil {
            startConnecting(isReconnect: everConnected)
        }
    }

    func disconnect() {
        isActive = false
        everConnected = false
        reconnectAttempt = 0
        subscribedChat = nil
        connectTask?.cancel()
        connectTask = nil
        reconnectTask?.cancel()
        reconnectTask = nil
        pingTask?.cancel()
        pingTask = nil
        lanProbeTask?.cancel()
        lanProbeTask = nil
        if let s = session {
            session = nil
            Task { await s.close() }
        }
        setRoute(nil)
        failWaiters(LinkError.unreachable)
        onStateChange?(.disconnected)
    }

    func subscribe(chatId: String, folder: String) {
        subscribedChat = (chatId, folder)
        send(.subscribe(chatId: chatId, folder: folder))
    }

    func clearSubscription() {
        subscribedChat = nil
    }

    func reconnectNow() {
        guard isActive else { return }
        reconnectAttempt = 0
        reconnectTask?.cancel()
        reconnectTask = nil
        if connectTask == nil {
            if let s = session {
                session = nil
                Task { await s.close() }
            }
            startConnecting(isReconnect: true)
        }
    }

    /// После возврата из фона сокет может быть «молча» разорван iOS: проверяем и сразу
    /// переподключаемся, не дожидаясь таймеров.
    func verifyConnection() {
        guard isActive else { return }
        guard let s = session else {
            reconnectNow()
            return
        }
        Task { @MainActor in
            if await s.ping() {
                if let sub = self.subscribedChat {
                    self.send(.subscribe(chatId: sub.id, folder: sub.folder))
                }
                self.probeLANIfUseful()
            } else if self.session?.id == s.id {
                self.reconnectNow()
            }
        }
    }

    // MARK: - Запросы

    /// Текущее соединение; если его нет, ждём, пока поднимется.
    func currentSession(timeout: TimeInterval = 15) async throws -> SecureSession {
        if let session { return session }
        guard isActive else { throw LinkError.unreachable }
        if connectTask == nil {
            // Запрос не ждёт паузы между попытками: пробуем сразу.
            reconnectTask?.cancel()
            reconnectTask = nil
            startConnecting(isReconnect: everConnected)
        }
        let id = UUID()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<SecureSession, Error>) in
                waiters[id] = cont
                Task { @MainActor [weak self] in
                    try? await Task.sleep(nanoseconds: UInt64(timeout * 1_000_000_000))
                    self?.failWaiter(id, LinkError.unreachable)
                }
            }
        } onCancel: {
            Task { @MainActor [weak self] in self?.failWaiter(id, CancellationError()) }
        }
    }

    func perform(head: Data, body: RequestBody, toFile: URL?, timeout: TimeInterval) async throws -> StreamResult {
        let s = try await currentSession()
        do {
            return try await s.request(head: head, body: body, toFile: toFile, timeout: timeout)
        } catch LinkError.closed where head.starts(with: Data("GET ".utf8)) {
            // Соединение сменилось посреди чтения (ушли с Wi-Fi) — повторяем по новой дороге.
            // Изменяющие запросы не повторяем: ПК мог успеть их выполнить.
            let next = try await currentSession()
            return try await next.request(head: head, body: body, toFile: toFile, timeout: timeout)
        }
    }

    private func failWaiter(_ id: UUID, _ error: Error) {
        waiters.removeValue(forKey: id)?.resume(throwing: error)
    }

    private func failWaiters(_ error: Error) {
        let pending = waiters
        waiters.removeAll()
        for cont in pending.values {
            cont.resume(throwing: error)
        }
    }

    // MARK: - Подключение

    private func startConnecting(isReconnect: Bool) {
        onStateChange?(isReconnect ? .reconnecting : .connecting)
        connectTask = Task { @MainActor [weak self] in
            guard let self else { return }
            let s = await self.establish()
            self.connectTask = nil
            guard !Task.isCancelled, self.isActive else {
                if let s { await s.close() }
                return
            }
            if let s {
                self.install(s, isReconnect: isReconnect)
            } else {
                self.failWaiters(LinkError.unreachable)
                self.scheduleReconnect()
            }
        }
    }

    private func establish() async -> SecureSession? {
        guard let keys else { return nil }
        if let s = await race(lan: endpoints.lanHosts, tunnel: endpoints.tunnelURL, keys: keys) {
            return s
        }
        // Туннель после перезапуска ПК получает новый адрес: узнаём его из зашифрованного канала.
        guard let discovery, let found = await TunnelDiscovery.resolve(topic: discovery.topic, keyHex: discovery.key) else {
            return nil
        }
        var fresh = endpoints
        fresh.tunnelURL = found.url
        let lan = found.lan.filter(PairingLink.isLANHost)
        if !lan.isEmpty {
            fresh.lanHosts = lan
        }
        guard fresh != endpoints else { return nil }
        setEndpoints(fresh)
        return await race(lan: fresh.lanHosts, tunnel: fresh.tunnelURL, keys: keys)
    }

    private enum Attempt {
        case session(SecureSession)
        case failed
        case graceOver
    }

    /// Пробует все дороги сразу. Wi-Fi важнее: если туннель ответил первым, ещё полсекунды ждём
    /// локальную сеть.
    private func race(lan: [String], tunnel: String?, keys: LinkKeys) async -> SecureSession? {
        let lanURLs = lan.compactMap { URL(string: "ws://\($0)/e2e") }
        let tunnelURL = tunnel.flatMap(Self.webSocketURL(fromHTTPS:))
        guard !lanURLs.isEmpty || tunnelURL != nil else { return nil }

        return await withTaskGroup(of: Attempt.self) { group in
            for url in lanURLs {
                group.addTask {
                    guard let s = try? await SecureSession.open(url: url, route: .lan, keys: keys, timeout: 3) else { return .failed }
                    return .session(s)
                }
            }
            if let tunnelURL {
                group.addTask {
                    guard let s = try? await SecureSession.open(url: tunnelURL, route: .tunnel, keys: keys, timeout: 15) else { return .failed }
                    return .session(s)
                }
            }
            var viaTunnel: SecureSession?
            var winner: SecureSession?
            while let attempt = await group.next() {
                switch attempt {
                case let .session(s) where s.route == .lan:
                    if winner == nil {
                        winner = s
                        group.cancelAll()
                    } else {
                        await s.close()
                    }
                case let .session(s):
                    if winner == nil && viaTunnel == nil && !lanURLs.isEmpty {
                        viaTunnel = s
                        group.addTask {
                            try? await Task.sleep(nanoseconds: 500_000_000)
                            return .graceOver
                        }
                    } else if winner == nil && viaTunnel == nil {
                        winner = s
                        group.cancelAll()
                    } else {
                        await s.close()
                    }
                case .graceOver:
                    if winner == nil {
                        winner = viaTunnel
                        viaTunnel = nil
                        group.cancelAll()
                    }
                case .failed:
                    break
                }
            }
            if let viaTunnel, winner?.id != viaTunnel.id {
                if winner == nil {
                    winner = viaTunnel
                } else {
                    await viaTunnel.close()
                }
            }
            return winner
        }
    }

    private func install(_ s: SecureSession, isReconnect: Bool) {
        let previous = session
        session = s
        reconnectAttempt = 0
        everConnected = true
        setRoute(s.route)
        Task { [weak self] in
            await s.start(
                onEvent: { [weak self] data in
                    Task { @MainActor in self?.handleEvent(data, from: s.id) }
                },
                onClose: { [weak self] in
                    Task { @MainActor in self?.sessionClosed(s.id) }
                }
            )
        }
        let pending = waiters
        waiters.removeAll()
        for cont in pending.values {
            cont.resume(returning: s)
        }
        onStateChange?(.connected)
        if let sub = subscribedChat {
            send(.subscribe(chatId: sub.id, folder: sub.folder))
        }
        startPing()
        if let previous {
            Task { await previous.retire() }
        }
        if isReconnect || previous != nil {
            onReconnect?()
        }
    }

    private func sessionClosed(_ id: UUID) {
        guard session?.id == id else { return }
        session = nil
        setRoute(nil)
        pingTask?.cancel()
        pingTask = nil
        guard isActive else {
            onStateChange?(.disconnected)
            return
        }
        onStateChange?(.reconnecting)
        onConnectionLost?()
        // Первая попытка сразу: обычно это смена сети, и другая дорога уже доступна.
        if reconnectAttempt == 0 {
            reconnectAttempt = 1
            startConnecting(isReconnect: true)
        } else {
            scheduleReconnect()
        }
    }

    private func scheduleReconnect() {
        guard isActive, reconnectTask == nil, connectTask == nil else { return }
        onStateChange?(.reconnecting)
        let delay = min(15.0, pow(2.0, Double(min(reconnectAttempt, 4))))
        reconnectAttempt += 1
        reconnectTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard let self, !Task.isCancelled, self.isActive else { return }
            self.reconnectTask = nil
            if self.session == nil && self.connectTask == nil {
                self.startConnecting(isReconnect: true)
            }
        }
    }

    private func startPing() {
        pingTask?.cancel()
        pingTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 20_000_000_000)
                guard !Task.isCancelled, let self else { return }
                self.send(.ping)
                self.probeLANIfUseful()
            }
        }
    }

    // MARK: - Смена сети

    private func pathChanged(local: Bool, satisfied: Bool) {
        let wasLocal = onLocalNetwork
        let firstUpdate = !pathKnown
        onLocalNetwork = local
        pathKnown = true
        guard isActive, !firstUpdate else { return }
        if route == .lan && !local {
            // Ушли с Wi-Fi: прямое соединение сейчас умрёт, переходим на туннель сразу.
            reconnectNow()
        } else if session == nil && satisfied {
            reconnectNow()
        } else if local && !wasLocal {
            probeLANIfUseful()
        }
    }

    /// На туннеле, но телефон в Wi-Fi: возможно, ПК рядом — пробуем перейти на прямую связь.
    private func probeLANIfUseful() {
        guard isActive, route == .tunnel, onLocalNetwork, !endpoints.lanHosts.isEmpty,
              lanProbeTask == nil, connectTask == nil, let keys else { return }
        let hosts = endpoints.lanHosts
        lanProbeTask = Task { @MainActor [weak self] in
            let s = await self?.race(lan: hosts, tunnel: nil, keys: keys)
            guard let self else {
                if let s { await s.close() }
                return
            }
            self.lanProbeTask = nil
            guard let s else { return }
            guard self.isActive, self.route == .tunnel else {
                await s.close()
                return
            }
            self.install(s, isReconnect: true)
        }
    }

    // MARK: - События

    private func handleEvent(_ data: Data, from id: UUID) {
        guard session?.id == id else { return }
        if let endpoints = Self.decodeEndpoints(data) {
            var fresh = self.endpoints
            if !endpoints.lan.isEmpty {
                fresh.lanHosts = endpoints.lan
            }
            if let tunnel = endpoints.tunnel {
                fresh.tunnelURL = tunnel
            }
            if fresh != self.endpoints {
                setEndpoints(fresh)
            }
            probeLANIfUseful()
            return
        }
        Task { @MainActor [weak self] in
            guard let message = await Self.decodeMessage(data) else { return }
            guard let self, self.session?.id == id else { return }
            self.onMessage?(message)
        }
    }

    private static func decodeEndpoints(_ data: Data) -> (lan: [String], tunnel: String?)? {
        guard data.count < 4096,
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              json["type"] as? String == "endpoints" else {
            return nil
        }
        let lan = (json["lan"] as? [String] ?? []).filter(PairingLink.isLANHost)
        let tunnel = (json["tunnel"] as? String).flatMap { url -> String? in
            url.hasPrefix("https://") && url.hasSuffix(".trycloudflare.com") ? url : nil
        }
        return (lan, tunnel)
    }

    /// JSON разбирается в фоне, чтобы большие кадры чата не фризили интерфейс во время ответа.
    private nonisolated static func decodeMessage(_ data: Data) async -> WsIncoming? {
        await Task.detached(priority: .userInitiated) {
            try? JSONDecoder().decode(WsIncoming.self, from: data)
        }.value
    }

    private func send(_ outgoing: WsOutgoing) {
        guard let s = session, let data = try? encoder.encode(outgoing) else { return }
        Task { try? await s.sendEvent(data) }
    }

    private func setEndpoints(_ fresh: LinkEndpoints) {
        endpoints = fresh
        onEndpoints?(fresh)
    }

    private func setRoute(_ next: LinkRoute?) {
        guard route != next else { return }
        route = next
        onRouteChange?(next)
    }

    nonisolated static func webSocketURL(fromHTTPS raw: String) -> URL? {
        guard var components = URLComponents(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              components.scheme == "https" else {
            return nil
        }
        components.scheme = "wss"
        components.path = "/e2e"
        components.query = nil
        return components.url
    }
}
