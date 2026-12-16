import Foundation

enum WSConnectionState: Equatable {
    case disconnected
    case connecting
    case connected
    case reconnecting
}

@MainActor
final class WebSocketManager: NSObject {
    var onStateChange: ((WSConnectionState) -> Void)?
    var onMessage: ((WsIncoming) -> Void)?
    var onConnectionLost: (() -> Void)?
    var onReconnect: (() -> Void)?

    private var baseURL: String = ""
    private var token: String = ""
    private var isActive = false

    private var session: URLSession?
    private var task: URLSessionWebSocketTask?
    private var receiveTask: Task<Void, Never>?
    private var pingTask: Task<Void, Never>?
    private var reconnectTask: Task<Void, Never>?
    private var reconnectAttempt = 0

    private var subscribedChat: (id: String, folder: String)?

    private let decoder = JSONDecoder()
    private let encoder = JSONEncoder()

    func connect(baseURL: String, token: String) {
        self.baseURL = APIClient.normalizeBaseURL(baseURL)
        self.token = token
        self.isActive = true
        self.reconnectAttempt = 0
        openSocket(isReconnect: false)
    }

    func disconnect() {
        isActive = false
        reconnectAttempt = 0
        subscribedChat = nil
        tearDownSocket()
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
        openSocket(isReconnect: true)
    }

    /// После возврата из фона сокет может быть «молча» разорван iOS: проверяем ping-ом
    /// и сразу переподключаемся, не дожидаясь 20-секундного таймера.
    func verifyConnection() {
        guard isActive else { return }
        guard let task else {
            reconnectNow()
            return
        }
        task.sendPing { [weak self] error in
            Task { @MainActor [weak self] in
                guard let self, self.isActive, self.task === task else { return }
                if error != nil {
                    self.reconnectNow()
                } else if let sub = self.subscribedChat {
                    self.send(.subscribe(chatId: sub.id, folder: sub.folder))
                }
            }
        }
    }

    private func openSocket(isReconnect: Bool) {
        tearDownSocket()
        guard isActive, !baseURL.isEmpty, !token.isEmpty else {
            onStateChange?(.disconnected)
            return
        }
        guard let wsURL = makeWebSocketURL(from: baseURL) else {
            onStateChange?(.disconnected)
            return
        }

        onStateChange?(isReconnect ? .reconnecting : .connecting)

        var request = URLRequest(url: wsURL)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")

        let config = URLSessionConfiguration.default
        config.waitsForConnectivity = true
        let session = URLSession(configuration: config)
        self.session = session

        let task = session.webSocketTask(with: request)
        // По умолчанию у Apple лимит 1 МБ — длинные чаты обрывали WebSocket с EMSGSIZE.
        task.maximumMessageSize = 32 * 1024 * 1024
        self.task = task
        task.resume()

        onStateChange?(.connected)
        reconnectAttempt = 0

        if let sub = subscribedChat {
            send(.subscribe(chatId: sub.id, folder: sub.folder))
        }
        if isReconnect {
            onReconnect?()
        }

        startReceiveLoop(for: task)
        startPingLoop(for: task)
    }

    private func tearDownSocket() {
        reconnectTask?.cancel()
        reconnectTask = nil
        receiveTask?.cancel()
        receiveTask = nil
        pingTask?.cancel()
        pingTask = nil
        task?.cancel(with: .goingAway, reason: nil)
        task = nil
        session?.invalidateAndCancel()
        session = nil
    }

    private func startReceiveLoop(for socketTask: URLSessionWebSocketTask) {
        receiveTask?.cancel()
        receiveTask = Task { [weak self] in
            while !Task.isCancelled {
                do {
                    let message = try await socketTask.receive()
                    guard let self else { return }
                    if let incoming = await Self.decodeMessage(message) {
                        guard !Task.isCancelled, self.task === socketTask else { return }
                        self.onMessage?(incoming)
                    }
                } catch {
                    guard let self else { return }
                    if self.task === socketTask {
                        self.handleSocketFailure()
                    }
                    return
                }
            }
        }
    }

    private func startPingLoop(for socketTask: URLSessionWebSocketTask) {
        pingTask?.cancel()
        pingTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 20_000_000_000)
                guard !Task.isCancelled, let self, self.task === socketTask else { return }
                self.send(.ping)
            }
        }
    }

    /// Декодируем JSON в фоне, чтобы большие кадры чата не фризили UI-поток во время стрима.
    private nonisolated static func decodeMessage(_ message: URLSessionWebSocketTask.Message) async -> WsIncoming? {
        let data: Data?
        switch message {
        case let .string(text):
            data = text.data(using: .utf8)
        case let .data(raw):
            data = raw
        @unknown default:
            data = nil
        }
        guard let data else { return nil }
        return await Task.detached(priority: .userInitiated) {
            try? JSONDecoder().decode(WsIncoming.self, from: data)
        }.value
    }

    private func handleSocketFailure() {
        guard isActive else {
            onStateChange?(.disconnected)
            return
        }
        tearDownSocket()
        onStateChange?(.reconnecting)
        onConnectionLost?()

        let delaySeconds = min(15.0, pow(2.0, Double(min(reconnectAttempt, 4))))
        reconnectAttempt += 1

        reconnectTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delaySeconds * 1_000_000_000))
            guard !Task.isCancelled, let self, self.isActive else { return }
            self.openSocket(isReconnect: true)
        }
    }

    private func send(_ outgoing: WsOutgoing) {
        guard let task,
              let data = try? encoder.encode(outgoing),
              let text = String(data: data, encoding: .utf8) else {
            return
        }
        task.send(.string(text)) { _ in }
    }

    private func makeWebSocketURL(from base: String) -> URL? {
        guard var components = URLComponents(string: base) else { return nil }
        if components.scheme == "https" {
            components.scheme = "wss"
        } else if components.scheme == "http" {
            components.scheme = "ws"
        } else if components.scheme != "ws" && components.scheme != "wss" {
            return nil
        }
        let basePath = components.path.hasSuffix("/") ? String(components.path.dropLast()) : components.path
        components.path = "\(basePath)/ws"
        components.query = nil
        components.fragment = nil
        return components.url
    }
}
