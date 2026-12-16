import Foundation

enum APIError: LocalizedError {
    case invalidURL
    case unauthorized
    case serverError(statusCode: Int, message: String)
    case decodingError(Error)
    case networkError(Error)

    var errorDescription: String? {
        switch self {
        case .invalidURL:
            return L("Некорректный адрес сервера", "Invalid server address")
        case .unauthorized:
            return L("Этот телефон отвязан на ПК: привяжите его заново по QR-коду", "This phone was unpaired on the computer: pair it again with the QR code")
        case let .serverError(statusCode, message):
            if message.isEmpty {
                return L("Ошибка сервера (HTTP \(statusCode))", "Server error (HTTP \(statusCode))")
            }
            return L("Ошибка сервера (\(statusCode)): \(message)", "Server error (\(statusCode)): \(message)")
        case let .decodingError(error):
            return L("Ошибка разбора ответа: ", "Could not read the reply: ") + error.localizedDescription
        case let .networkError(error):
            if let link = error as? LinkError {
                return link.errorDescription
            }
            return L("Ошибка сети: ", "Network error: ") + error.localizedDescription
        }
    }
}

/// Запросы к ПК. Это обычный HTTP, но идёт он только внутри зашифрованного соединения
/// (`SecureLink`): по дороге не видно ни адресов, ни содержимого.
final class APIClient {
    /// Через неё уходят все запросы; задаётся `AppStore` при запуске.
    var link: SecureLink?

    private static let requestTimeout: TimeInterval = 20
    /// Передача файлов: большие видео идут долго.
    private static let transferTimeout: TimeInterval = 6 * 60 * 60
    /// Адрес только для сборки пути и параметров запроса; наружу он не уходит.
    private static let localBase = "http://my-agents"

    private let decoder = JSONDecoder()
    private let encoder = JSONEncoder()
    private let imageCache = NSCache<NSString, NSData>()

    init() {
        self.imageCache.totalCostLimit = 64 * 1024 * 1024
    }

    func resetCache() {
        imageCache.removeAllObjects()
    }

    static func normalizeBaseURL(_ raw: String) -> String {
        var trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        while trimmed.hasSuffix("/") {
            trimmed.removeLast()
        }
        return trimmed
    }

    // MARK: - Pairing & Health

    /// Проверка связи по текущей дороге.
    func checkHealth() async throws -> HealthResponse {
        var request = try makeRequest(path: "/api/health", method: "GET")
        request.timeoutInterval = 10
        return try await perform(request, decodeAs: HealthResponse.self)
    }

    /// Привязка идёт уже внутри шифра: код по дороге не виден.
    func pair(code: String, deviceName: String) async throws -> PairResponse {
        let body = PairRequest(code: code, deviceName: deviceName, platform: "ios")
        let request = try makeJSONRequest(path: "/api/pair", body: body)
        return try await perform(request, decodeAs: PairResponse.self)
    }

    // MARK: - Snapshot & Chats

    func fetchState() async throws -> RemoteSnapshot {
        let request = try makeRequest(path: "/api/state", method: "GET")
        return try await perform(request, decodeAs: RemoteSnapshot.self)
    }

    func fetchChat(id: String, folder: String) async throws -> RemoteChatDetail {
        let request = try makeRequest(
            path: "/api/chats/\(escapePathSegment(id))",
            queryItems: [URLQueryItem(name: "folder", value: folder)],
            method: "GET"
        )
        return try await perform(request, decodeAs: RemoteChatDetail.self)
    }

    func createChat(folderNode: String?, text: String, files: [String]) async throws -> CreateChatResponse {
        let body = CreateChatRequest(folderNode: folderNode, text: text, files: files)
        let request = try makeJSONRequest(path: "/api/chats", body: body)
        return try await perform(request, decodeAs: CreateChatResponse.self)
    }

    func sendMessage(chatId: String, folder: String, text: String, files: [String]) async throws {
        let body = SendMessageRequest(folder: folder, text: text, files: files)
        try await post(chatId, "messages", body: body)
    }

    func stopChat(chatId: String) async throws {
        let request = try makeRequest(path: "/api/chats/\(escapePathSegment(chatId))/stop", method: "POST")
        try await performVoid(request)
    }

    func sendQueuedNow(chatId: String, index: Int, messageId: String) async throws {
        try await post(chatId, "queue/\(index)/send", body: QueueActionRequest(id: messageId))
    }

    func cancelQueued(chatId: String, index: Int, messageId: String) async throws {
        try await post(chatId, "queue/\(index)/cancel", body: QueueActionRequest(id: messageId))
    }

    /// Убирает сообщение из очереди и возвращает его текст и файлы для поля ввода.
    func takeQueued(chatId: String, index: Int, messageId: String) async throws -> TakenQueuedMessage {
        let request = try makeJSONRequest(
            path: "/api/chats/\(escapePathSegment(chatId))/queue/\(index)/take",
            body: QueueActionRequest(id: messageId)
        )
        return try await perform(request, decodeAs: TakenQueuedMessage.self)
    }

    func replyApproval(chatId: String, index: Int, optionId: String, note: String?) async throws {
        try await post(chatId, "approvals/\(index)", body: ApprovalReplyRequest(optionId: optionId, note: note))
    }

    func replyAsk(chatId: String, index: Int, answers: [[String]]?) async throws {
        try await post(chatId, "asks/\(index)", body: AskReplyRequest(answers: answers))
    }

    func renameChat(chatId: String, folder: String, title: String) async throws {
        try await post(chatId, "rename", body: RenameChatRequest(folder: folder, title: title))
    }

    func deleteChat(chatId: String, folder: String) async throws {
        let request = try makeRequest(
            path: "/api/chats/\(escapePathSegment(chatId))",
            queryItems: [URLQueryItem(name: "folder", value: folder)],
            method: "DELETE"
        )
        try await performVoid(request)
    }

    func setPinned(chatId: String, folder: String, pinned: Bool) async throws {
        try await post(chatId, "pin", body: PinRequest(pinned: pinned, folder: folder))
    }

    /// Повторить ответ (`text == nil`) или заменить своё сообщение.
    func resend(chatId: String, folder: String, index: Int, uuid: String?, text: String?, rollback: Bool) async throws {
        let body = ResendRequest(folder: folder, index: index, uuid: uuid, text: text, rollback: rollback)
        try await post(chatId, "resend", body: body)
    }

    func updatePick(_ pick: Pick, chatId: String, folder: String) async throws {
        let request = try makeJSONRequest(path: "/api/pick", body: PickRequest(pick, chatId: chatId, folder: folder))
        try await performVoid(request)
    }

    // MARK: - Commands, Folders, Settings

    func fetchCommands(provider: Provider) async throws -> [SlashCommand] {
        let request = try makeRequest(
            path: "/api/commands",
            queryItems: [URLQueryItem(name: "provider", value: provider.rawValue)],
            method: "GET"
        )
        return try await perform(request, decodeAs: CommandsResponse.self).commands
    }

    func listDirs(path: String?) async throws -> DirListing {
        let request = try makeRequest(
            path: "/api/fs",
            queryItems: path.map { [URLQueryItem(name: "path", value: $0)] } ?? [],
            method: "GET"
        )
        return try await perform(request, decodeAs: DirListing.self)
    }

    func makeDir(path: String, name: String) async throws -> String {
        let request = try makeJSONRequest(path: "/api/fs/mkdir", body: MkdirRequest(path: path, name: name))
        return try await perform(request, decodeAs: MkdirResponse.self).path
    }

    func addFolder(path: String) async throws -> String {
        let request = try makeJSONRequest(path: "/api/folders", body: AddFolderRequest(path: path))
        return try await perform(request, decodeAs: AddFolderResponse.self).nodeId
    }

    func setPromptSuggestions(_ on: Bool) async throws {
        let request = try makeJSONRequest(path: "/api/settings", body: SettingsRequest(promptSuggestions: on))
        try await performVoid(request)
    }

    func refreshLimits() async throws {
        let request = try makeRequest(path: "/api/limits/refresh", method: "POST")
        try await performVoid(request)
    }

    func fetchAbout() async throws -> AboutInfo {
        let request = try makeRequest(path: "/api/about", method: "GET")
        return try await perform(request, decodeAs: AboutInfo.self)
    }

    /// ПК опрашивает CLI каждого аккаунта, это долго.
    func fetchPlugins() async throws -> [AccountPlugins] {
        var request = try makeRequest(path: "/api/plugins", method: "GET")
        request.timeoutInterval = 80
        return try await perform(request, decodeAs: PluginsResponse.self).accounts
    }

    // MARK: - Files

    /// Файл уходит потоком с диска кусками по 64 КБ: размер не ограничен памятью телефона.
    func uploadFile(at url: URL, filename: String) async throws -> UploadFileResponse {
        var request = try makeRequest(
            path: "/api/upload/raw",
            queryItems: [URLQueryItem(name: "filename", value: filename)],
            method: "POST"
        )
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        guard let size = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.int64Value else {
            throw APIError.networkError(CocoaError(.fileReadNoSuchFile))
        }
        let (data, response) = try await send(request, body: .file(url), contentLength: size, toFile: nil, timeout: Self.transferTimeout)
        try check(data: data, response: response)
        do {
            return try decoder.decode(UploadFileResponse.self, from: data)
        } catch {
            throw APIError.decodingError(error)
        }
    }

    /// Файл целиком в память — для картинок.
    func fetchFileData(path: String) async throws -> Data {
        if let cached = imageCache.object(forKey: path as NSString) {
            return cached as Data
        }
        let request = try fileRequest(path: path)
        let (data, response) = try await performRaw(request)
        try check(data: data, response: response)
        imageCache.setObject(data as NSData, forKey: path as NSString, cost: data.count)
        return data
    }

    /// Скачивает файл во временную папку под его настоящим именем — для видео и «Поделиться».
    func downloadFile(path: String) async throws -> URL {
        let request = try fileRequest(path: path)
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("downloads", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let name = (path as NSString).lastPathComponent
        let target = folder.appendingPathComponent(name.isEmpty ? "file" : name)
        let (_, response) = try await send(request, body: .none, contentLength: 0, toFile: target, timeout: Self.transferTimeout)
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode) else {
            try? FileManager.default.removeItem(at: folder)
            let code = (response as? HTTPURLResponse)?.statusCode ?? 0
            if code == 401 { throw APIError.unauthorized }
            throw APIError.serverError(statusCode: code, message: "")
        }
        return target
    }

    func registerPushToken(_ apnsToken: String, sandbox: Bool, mutedKinds: [String]) async throws {
        let body = PushRegisterRequest(apnsToken: apnsToken, sandbox: sandbox, mutedKinds: mutedKinds)
        let request = try makeJSONRequest(path: "/api/push/register", body: body)
        try await performVoid(request)
    }

    // MARK: - Helpers

    private func fileRequest(path: String) throws -> URLRequest {
        try makeRequest(path: "/api/files", queryItems: [URLQueryItem(name: "path", value: path)], method: "GET")
    }

    private func escapePathSegment(_ value: String) -> String {
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "/")
        return value.addingPercentEncoding(withAllowedCharacters: allowed) ?? value
    }

    private func makeRequest(
        path: String,
        queryItems: [URLQueryItem] = [],
        method: String
    ) throws -> URLRequest {
        guard var components = URLComponents(string: "\(Self.localBase)\(path)") else {
            throw APIError.invalidURL
        }
        if !queryItems.isEmpty {
            components.queryItems = queryItems
            // «+» в пути к файлу сервер прочитал бы как пробел.
            components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        }
        guard let url = components.url else {
            throw APIError.invalidURL
        }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.timeoutInterval = Self.requestTimeout
        return request
    }

    private func makeJSONRequest<Body: Encodable>(path: String, body: Body) throws -> URLRequest {
        var request = try makeRequest(path: path, method: "POST")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try encoder.encode(body)
        return request
    }

    private func post<Body: Encodable>(_ chatId: String, _ action: String, body: Body) async throws {
        let request = try makeJSONRequest(path: "/api/chats/\(escapePathSegment(chatId))/\(action)", body: body)
        try await performVoid(request)
    }

    private func performRaw(_ request: URLRequest) async throws -> (Data, URLResponse) {
        let body = request.httpBody ?? Data()
        return try await send(
            request,
            body: body.isEmpty ? .none : .data(body),
            contentLength: Int64(body.count),
            toFile: nil,
            timeout: request.timeoutInterval
        )
    }

    /// Запрос в виде HTTP/1.1 уходит потоком в зашифрованное соединение; ответ собирается обратно
    /// в `HTTPURLResponse`, поэтому разбор ответов не отличается от обычного HTTP.
    private func send(
        _ request: URLRequest,
        body: RequestBody,
        contentLength: Int64,
        toFile: URL?,
        timeout: TimeInterval
    ) async throws -> (Data, URLResponse) {
        guard let link, let url = request.url,
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            throw APIError.invalidURL
        }
        var target = components.percentEncodedPath.isEmpty ? "/" : components.percentEncodedPath
        if let query = components.percentEncodedQuery, !query.isEmpty {
            target += "?\(query)"
        }
        var head = "\(request.httpMethod ?? "GET") \(target) HTTP/1.1\r\nHost: my-agents\r\n"
        for (key, value) in request.allHTTPHeaderFields ?? [:] {
            let lower = key.lowercased()
            if lower == "content-length" || lower == "host" { continue }
            head += "\(key): \(value)\r\n"
        }
        head += "Content-Length: \(contentLength)\r\n\r\n"

        let result: StreamResult
        do {
            result = try await link.perform(head: Data(head.utf8), body: body, toFile: toFile, timeout: timeout)
        } catch {
            throw APIError.networkError(error)
        }
        guard let response = HTTPURLResponse(url: url, statusCode: result.status, httpVersion: "HTTP/1.1", headerFields: result.headers) else {
            throw APIError.serverError(statusCode: 0, message: L("Некорректный HTTP-ответ", "Invalid HTTP response"))
        }
        return (result.body, response)
    }

    private func check(data: Data, response: URLResponse) throws {
        guard let http = response as? HTTPURLResponse else {
            throw APIError.serverError(statusCode: 0, message: L("Некорректный HTTP-ответ", "Invalid HTTP response"))
        }
        guard (200...299).contains(http.statusCode) else {
            if http.statusCode == 401 {
                throw APIError.unauthorized
            }
            throw APIError.serverError(statusCode: http.statusCode, message: extractServerMessage(from: data, statusCode: http.statusCode))
        }
    }

    private func perform<T: Decodable>(_ request: URLRequest, decodeAs type: T.Type) async throws -> T {
        let (data, response) = try await performRaw(request)
        try check(data: data, response: response)
        do {
            return try decoder.decode(T.self, from: data)
        } catch {
            throw APIError.decodingError(error)
        }
    }

    private func performVoid(_ request: URLRequest) async throws {
        let (data, response) = try await performRaw(request)
        try check(data: data, response: response)
    }

    private func extractServerMessage(from data: Data, statusCode: Int) -> String {
        if let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let err = json["error"] as? String {
            return err
        }
        let raw = String(data: data, encoding: .utf8)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let lower = raw.lowercased()
        if lower.hasPrefix("<!doctype") || lower.hasPrefix("<html") || lower.contains("<html") {
            switch statusCode {
            case 413:
                return L("Файл слишком большой для передачи", "The file is too large to send")
            case 530:
                return L("Нет связи с ПК — проверьте, что My Agents запущен на компьютере", "Can't reach the computer — check that My Agents is running")
            case 502, 503, 504:
                return L("ПК-сервер временно недоступен", "The computer server is temporarily unavailable")
            default:
                return L("Сервер вернул HTML-страницу ошибки", "The server returned an HTML error page")
            }
        }
        if raw.count > 280 {
            return String(raw.prefix(280)) + "…"
        }
        return raw
    }
}
