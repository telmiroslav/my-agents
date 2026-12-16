import AVFoundation
import Foundation
import ImageIO
import LocalAuthentication
import SwiftUI
import UIKit
import UserNotifications

struct SelectedChatRef: Equatable, Hashable {
    let id: String
    let folder: String

    var compositeKey: String { "\(folder)::\(id)" }
}

struct PendingAttachment: Identifiable, Equatable {
    let id = UUID()
    let filename: String
    let remotePath: String
    let size: UInt64
    /// Нет — превью берётся с ПК (файл вернулся из очереди).
    let thumbnail: Data?
}

@MainActor
final class AppStore: ObservableObject {
    static let shared = AppStore()

    @Published private(set) var credentials: StoredCredentials?
    @Published private(set) var snapshot: RemoteSnapshot?
    @Published private(set) var activeChat: RemoteChatDetail?
    @Published var selectedChatRef: SelectedChatRef?
    @Published var newChatFolderNodeId: String?
    /// Раскрытые папки сайдбара; при запуске всё свёрнуто.
    @Published var expandedFolders: Set<String> = []

    @Published private(set) var wsState: WSConnectionState = .disconnected
    @Published private(set) var isLoadingState = false
    @Published private(set) var isLoadingChat = false
    @Published private(set) var isSending = false
    @Published private(set) var uploadingCount = 0
    var isUploadingAttachment: Bool { uploadingCount > 0 }

    @Published var errorMessage: String? {
        didSet {
            if let msg = errorMessage, !msg.isEmpty {
                let message = msg
                errorMessage = nil
                activeDialog = CustomDialogRequest(
                    title: L("Ошибка", "Error"),
                    message: message,
                    cancelTitle: nil,
                    confirmTitle: "OK",
                    isDanger: false
                ) { _ in }
            }
        }
    }

    /// Черновики переживают перезапуск приложения.
    @Published var drafts: [String: String] {
        didSet {
            UserDefaults.standard.set(drafts.filter { !$0.value.isEmpty }, forKey: Self.draftsKey)
        }
    }
    @Published var attachments: [String: [PendingAttachment]] = [:]
    @Published private(set) var commands: [Provider: [SlashCommand]] = [:]
    /// Пины, о которых ПК ещё не сообщил в новом состоянии.
    @Published private var pendingPins: [String: Bool] = [:]

    // Appearance & Preferences
    @Published var themeMode: AppThemeMode {
        didSet {
            UserDefaults.standard.set(themeMode.rawValue, forKey: Self.themeDefaultsKey)
        }
    }
    @Published var textSize: AppTextSize {
        didSet {
            UserDefaults.standard.set(textSize.rawValue, forKey: Self.textSizeDefaultsKey)
        }
    }
    @Published var language: AppLanguage {
        willSet {
            AppLanguage.current = newValue
        }
        didSet {
            UserDefaults.standard.set(language.rawValue, forKey: AppLanguage.defaultsKey)
        }
    }
    @Published var notifyApprovals: Bool {
        didSet {
            UserDefaults.standard.set(notifyApprovals, forKey: Self.notifyApprovalsKey)
            Task { await syncPushTokenIfPossible() }
        }
    }
    @Published var notifyDone: Bool {
        didSet {
            UserDefaults.standard.set(notifyDone, forKey: Self.notifyDoneKey)
            Task { await syncPushTokenIfPossible() }
        }
    }
    @Published var notifyAsks: Bool {
        didSet {
            UserDefaults.standard.set(notifyAsks, forKey: Self.notifyAsksKey)
            Task { await syncPushTokenIfPossible() }
        }
    }
    @Published var notifyErrors: Bool {
        didSet {
            UserDefaults.standard.set(notifyErrors, forKey: Self.notifyErrorsKey)
            Task { await syncPushTokenIfPossible() }
        }
    }

    // Custom UI Overlay State
    @Published var activeSheet: ActiveSheet?
    @Published var activeDialog: CustomDialogRequest?
    @Published var toast: CustomToastItem?
    @Published var lightboxImage: LightboxImageItem?
    @Published var videoItem: VideoItem?
    @Published var shareItem: ShareItem?
    @Published var editingMessage: EditingMessage?
    @Published var showSettingsPage = false
    @Published var showCameraPicker = false
    @Published var showPhotoPicker = false
    @Published var showFilePicker = false
    /// Просьба поставить курсор в поле ввода (после «Вернуть в поле ввода», «Другое…»).
    @Published var composerFocusRequest = 0

    @Published var faceIDEnabled: Bool {
        didSet {
            UserDefaults.standard.set(faceIDEnabled, forKey: Self.faceIDDefaultsKey)
        }
    }
    @Published var isLocked: Bool = false
    @Published private(set) var apnsToken: String?
    @Published var pushStatus: String = ""

    let apiClient = APIClient()
    private let keychain = KeychainStore()
    private let wsManager = WebSocketManager()

    private var pendingDeepLinkChatId: String?
    private var isRecoveringTunnel = false
    private var lastTunnelRecovery: Date = .distantPast
    private var toastDismissTask: Task<Void, Never>?

    private static let faceIDDefaultsKey = "myagents.faceid.enabled"
    private static let themeDefaultsKey = "myagents.appearance.theme"
    private static let textSizeDefaultsKey = "myagents.appearance.textSize"
    private static let notifyApprovalsKey = "myagents.notify.approvals"
    private static let notifyDoneKey = "myagents.notify.done"
    private static let notifyAsksKey = "myagents.notify.asks"
    private static let notifyErrorsKey = "myagents.notify.errors"
    private static let draftsKey = "myagents.drafts"

    var isPaired: Bool { credentials != nil }

    var currentDraftKey: String {
        selectedChatRef?.compositeKey ?? "__new__"
    }

    var currentPick: Pick {
        if selectedChatRef != nil, let chat = activeChat, let provider = chat.provider {
            return Pick(provider: provider, model: chat.model, effort: chat.effort, mode: chat.mode, ultra: chat.ultra, fast: chat.fast)
        }
        return snapshot?.newChatPick ?? snapshot?.pick ?? Pick()
    }

    var hasOtherPendingChats: Bool {
        guard let snap = snapshot else { return false }
        let currentKey = selectedChatRef?.compositeKey
        return allChats(in: snap).contains { $0.compositeKey != currentKey && $0.totalPending > 0 }
    }

    private init() {
        #if DEBUG
        UITestSupport.prepare()
        #endif
        let defaults = UserDefaults.standard
        func flag(_ key: String) -> Bool {
            defaults.object(forKey: key) == nil ? true : defaults.bool(forKey: key)
        }

        let savedFaceID = defaults.bool(forKey: Self.faceIDDefaultsKey)
        self.faceIDEnabled = savedFaceID

        let savedTheme = defaults.string(forKey: Self.themeDefaultsKey) ?? AppThemeMode.dark.rawValue
        self.themeMode = AppThemeMode(rawValue: savedTheme) ?? .dark

        let savedSize = defaults.string(forKey: Self.textSizeDefaultsKey) ?? AppTextSize.medium.rawValue
        self.textSize = AppTextSize(rawValue: savedSize) ?? .medium

        self.language = AppLanguage.current
        self.notifyApprovals = flag(Self.notifyApprovalsKey)
        self.notifyDone = flag(Self.notifyDoneKey)
        self.notifyAsks = flag(Self.notifyAsksKey)
        self.notifyErrors = flag(Self.notifyErrorsKey)
        self.drafts = defaults.dictionary(forKey: Self.draftsKey) as? [String: String] ?? [:]
        // К своим методам и свойствам можно обращаться только после заполнения всех полей выше.
        self.isLocked = savedFaceID && keychain.loadCredentials() != nil

        wsManager.onStateChange = { [weak self] state in
            self?.wsState = state
        }
        wsManager.onMessage = { [weak self] msg in
            self?.handleWSMessage(msg)
        }
        wsManager.onConnectionLost = { [weak self] in
            guard let self else { return }
            Task {
                if await self.recoverTunnelURLIfNeeded() {
                    await self.refreshState()
                    await self.reloadActiveChat()
                }
            }
        }
        wsManager.onReconnect = { [weak self] in
            guard let self else { return }
            Task {
                await self.refreshState()
                await self.reloadActiveChat()
            }
        }

        if let creds = keychain.loadCredentials() {
            self.credentials = creds
            self.apiClient.configure(baseURL: creds.serverURL, token: creds.token)
            Task {
                await startSession()
            }
        }
        Task {
            await refreshPushAuthorizationStatus()
        }
    }

    // MARK: - Custom UI Feedback Helpers

    func showToast(_ message: String, systemImage: String = "checkmark", isError: Bool = false) {
        toastDismissTask?.cancel()
        withAnimation(.spring(response: 0.32, dampingFraction: 0.85)) {
            toast = CustomToastItem(message: message, systemImage: systemImage, isError: isError)
        }
        toastDismissTask = Task {
            try? await Task.sleep(nanoseconds: 2_100_000_000)
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.25)) {
                toast = nil
            }
        }
    }

    func copyText(_ text: String) {
        UIPasteboard.general.string = text
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        showToast(L("Скопировано", "Copied"))
    }

    /// Выполняет запрос и показывает ошибку окном.
    @discardableResult
    private func attempt(_ work: () async throws -> Void) async -> Bool {
        do {
            try await work()
            return true
        } catch let error as APIError {
            errorMessage = error.errorDescription
        } catch {
            errorMessage = error.localizedDescription
        }
        return false
    }

    // MARK: - Pins

    func isChatPinned(_ chat: RemoteChatMeta) -> Bool {
        if let pending = pendingPins[chat.compositeKey] { return pending }
        return snapshot?.pinned.contains { $0.compositeKey == chat.compositeKey } ?? false
    }

    func togglePin(_ chat: RemoteChatMeta) async {
        let pinned = !isChatPinned(chat)
        pendingPins[chat.compositeKey] = pinned
        let ok = await attempt {
            try await apiClient.setPinned(chatId: chat.id, folder: chat.folder, pinned: pinned)
        }
        if ok {
            showToast(pinned ? L("Закреплено", "Pinned") : L("Откреплено", "Unpinned"), systemImage: pinned ? "pin.fill" : "pin.slash")
        } else {
            pendingPins[chat.compositeKey] = nil
        }
    }

    /// Закреплённые с учётом ещё не подтверждённых ПК нажатий.
    func pinnedChats(in snap: RemoteSnapshot) -> [RemoteChatMeta] {
        var result = snap.pinned.filter { pendingPins[$0.compositeKey] != false }
        let added = pendingPins.filter(\.value).map(\.key)
        if !added.isEmpty {
            let present = Set(result.map(\.compositeKey))
            result += allChats(in: snap).filter { added.contains($0.compositeKey) && !present.contains($0.compositeKey) }
        }
        return result
    }

    // MARK: - Transcript & Connection

    func copyChatTranscript(id: String, folder: String) async {
        await attempt {
            let detail: RemoteChatDetail
            if let active = activeChat, active.id == id && active.folder == folder {
                detail = active
            } else {
                detail = try await apiClient.fetchChat(id: id, folder: folder)
            }
            var lines: [String] = []
            for msg in detail.messages {
                switch msg {
                case let .user(m):
                    if !m.text.isEmpty { lines.append("> \(m.text)") }
                case let .assistant(m):
                    let body = m.parts.compactMap { part -> String? in
                        if case let .text(text) = part { return text }
                        return nil
                    }.joined(separator: "\n")
                    if !body.isEmpty { lines.append(body) }
                case let .notice(text, _):
                    lines.append("[\(text)]")
                default:
                    break
                }
            }
            copyText(lines.joined(separator: "\n\n"))
        }
    }

    func checkServerConnection() async {
        guard let url = credentials?.serverURL, !url.isEmpty else {
            showToast(L("Адрес сервера не задан", "No server address"), systemImage: "exclamationmark.triangle", isError: true)
            return
        }
        showToast(L("Проверяю…", "Checking…"), systemImage: "arrow.clockwise")
        let started = Date()
        do {
            let res = try await apiClient.checkHealth(baseURL: url)
            let ms = max(1, Int(Date().timeIntervalSince(started) * 1000))
            if res.ok {
                showToast(L("Соединение в порядке · \(ms) мс", "Connection is fine · \(ms) ms"))
            } else {
                showToast(L("Сервер ответил ошибкой", "The server replied with an error"), systemImage: "exclamationmark.triangle", isError: true)
            }
        } catch {
            if await recoverTunnelURLIfNeeded(force: true),
               let newUrl = credentials?.serverURL,
               let res = try? await apiClient.checkHealth(baseURL: newUrl),
               res.ok {
                showToast(L("Соединение восстановлено", "Connection restored"))
                await refreshState()
            } else {
                showToast(L("Нет связи с ПК", "Cannot reach the computer"), systemImage: "wifi.exclamationmark", isError: true)
            }
        }
    }

    // MARK: - Lifecycle & Biometrics

    func handleScenePhase(_ phase: ScenePhase) {
        switch phase {
        case .active:
            if isPaired {
                if wsState == .disconnected {
                    wsManager.reconnectNow()
                } else {
                    wsManager.verifyConnection()
                }
                Task {
                    await refreshState()
                    await reloadActiveChat()
                }
            }
        case .background:
            if faceIDEnabled && isPaired {
                isLocked = true
            }
        default:
            break
        }
    }

    func unlockWithBiometrics() async {
        let context = LAContext()
        var error: NSError?
        let reason = L("Разблокировать My Agents", "Unlock My Agents")

        if context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) {
            do {
                let ok = try await context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason)
                if ok { isLocked = false }
            } catch {
                await unlockWithPasscode()
            }
        } else {
            await unlockWithPasscode()
        }
    }

    private func unlockWithPasscode() async {
        let context = LAContext()
        var error: NSError?
        if context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) {
            if let ok = try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: L("Разблокировать My Agents", "Unlock My Agents")), ok {
                isLocked = false
            }
        } else {
            isLocked = false
        }
    }

    func setFaceIDEnabled(_ enabled: Bool) async -> Bool {
        if enabled {
            let context = LAContext()
            var error: NSError?
            guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
                errorMessage = L("Face ID / Touch ID недоступен на этом устройстве", "Face ID / Touch ID is not available on this device")
                return false
            }
            do {
                let ok = try await context.evaluatePolicy(
                    .deviceOwnerAuthenticationWithBiometrics,
                    localizedReason: L("Включить защиту входа по Face ID", "Turn on Face ID protection")
                )
                if ok {
                    faceIDEnabled = true
                    showToast(L("Face ID включён", "Face ID is on"), systemImage: "faceid")
                    return true
                }
                return false
            } catch {
                return false
            }
        } else {
            faceIDEnabled = false
            isLocked = false
            showToast(L("Face ID выключен", "Face ID is off"), systemImage: "faceid")
            return true
        }
    }

    // MARK: - Pairing & Session

    func pair(baseURL: String, code: String) async throws {
        let normalizedURL = APIClient.normalizeBaseURL(baseURL)
        let trimmedCode = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalizedURL.isEmpty, !trimmedCode.isEmpty else {
            throw APIError.invalidURL
        }

        let deviceName = UIDevice.current.name
        let response = try await apiClient.pair(
            baseURL: normalizedURL,
            code: trimmedCode,
            deviceName: deviceName
        )

        let creds = StoredCredentials(
            serverURL: normalizedURL,
            token: response.token,
            deviceId: response.deviceId,
            serverName: response.serverName,
            discoveryTopic: response.discoveryTopic,
            discoveryKey: response.discoveryKey
        )
        keychain.saveCredentials(creds)
        credentials = creds
        apiClient.configure(baseURL: creds.serverURL, token: creds.token)
        isLocked = false
        errorMessage = nil

        showToast(L("Подключено к \(response.serverName)", "Connected to \(response.serverName)"))
        await startSession()
    }

    func unpair() {
        wsManager.disconnect()
        keychain.clearCredentials()
        credentials = nil
        snapshot = nil
        activeChat = nil
        selectedChatRef = nil
        newChatFolderNodeId = nil
        errorMessage = nil
        isLocked = false
        faceIDEnabled = false
        showSettingsPage = false
        activeSheet = nil
        drafts = [:]
        attachments = [:]
        commands = [:]
        pendingPins = [:]
        editingMessage = nil
        expandedFolders = []
    }

    func startSession() async {
        guard let creds = credentials else { return }
        apiClient.configure(baseURL: creds.serverURL, token: creds.token)
        wsManager.connect(baseURL: creds.serverURL, token: creds.token)
        await refreshState()
        await syncPushTokenIfPossible()
    }

    func refreshState() async {
        guard isPaired else { return }
        isLoadingState = true
        defer { isLoadingState = false }

        await attempt {
            let snap = try await withTunnelRecovery {
                try await apiClient.fetchState()
            }
            applySnapshot(snap)
        }
    }

    private func withTunnelRecovery<T>(_ op: () async throws -> T) async throws -> T {
        do {
            return try await op()
        } catch let error as APIError where isTunnelRecoverable(error) {
            if await recoverTunnelURLIfNeeded(force: true) {
                return try await op()
            }
            throw error
        }
    }

    private func isTunnelRecoverable(_ error: APIError) -> Bool {
        switch error {
        case .networkError:
            return true
        case let .serverError(statusCode, _):
            return statusCode == 530 || statusCode == 502 || statusCode == 503 || statusCode == 404
        default:
            return false
        }
    }

    @discardableResult
    func recoverTunnelURLIfNeeded(force: Bool = false) async -> Bool {
        guard let creds = credentials,
              let topic = creds.discoveryTopic, !topic.isEmpty,
              let key = creds.discoveryKey, !key.isEmpty,
              !isRecoveringTunnel else {
            return false
        }
        if !force && Date().timeIntervalSince(lastTunnelRecovery) < 10 {
            return false
        }
        isRecoveringTunnel = true
        lastTunnelRecovery = Date()
        defer { isRecoveringTunnel = false }

        guard let discovered = await TunnelDiscovery.resolve(topic: topic, keyHex: key) else {
            return false
        }
        guard discovered.url != creds.serverURL else {
            return false
        }

        var updated = creds
        updated.serverURL = discovered.url
        credentials = updated
        keychain.saveCredentials(updated)
        apiClient.configure(baseURL: updated.serverURL, token: updated.token)
        wsManager.connect(baseURL: updated.serverURL, token: updated.token)
        return true
    }

    private func applySnapshot(_ snap: RemoteSnapshot) {
        if snapshot != snap {
            snapshot = snap
        }

        if !pendingPins.isEmpty {
            let confirmed = Set(snap.pinned.map(\.compositeKey))
            pendingPins = pendingPins.filter { confirmed.contains($0.key) != $0.value }
        }

        if let deepId = pendingDeepLinkChatId, let meta = findChatMeta(byId: deepId, in: snap) {
            pendingDeepLinkChatId = nil
            Task { await selectChat(id: meta.id, folder: meta.folder) }
            return
        }

        if selectedChatRef == nil,
           snapshotIsFirst,
           let openId = snap.openChat,
           !openId.isEmpty,
           let meta = findChatMeta(byId: openId, in: snap) {
            Task { await selectChat(id: meta.id, folder: meta.folder) }
        }
        snapshotIsFirst = false
    }

    /// Чат, открытый на ПК, показываем только при запуске: иначе он выскакивал бы поверх экрана нового чата.
    private var snapshotIsFirst = true

    // MARK: - Chat Selection & Actions

    func selectChat(id: String, folder: String) async {
        let ref = SelectedChatRef(id: id, folder: folder)
        if selectedChatRef != ref {
            editingMessage = nil
            activeChat = nil
        }
        selectedChatRef = ref
        newChatFolderNodeId = nil
        snapshotIsFirst = false
        wsManager.subscribe(chatId: id, folder: folder)

        isLoadingChat = true
        defer { isLoadingChat = false }

        await attempt {
            let detail = try await withTunnelRecovery {
                try await apiClient.fetchChat(id: id, folder: folder)
            }
            if selectedChatRef == ref {
                activeChat = detail
            }
        }
    }

    func startNewChat(folderNodeId: String? = nil) {
        selectedChatRef = nil
        activeChat = nil
        editingMessage = nil
        newChatFolderNodeId = folderNodeId
        snapshotIsFirst = false
        wsManager.clearSubscription()
    }

    func openChatFromNotification(chatId: String) {
        if let snap = snapshot, let meta = findChatMeta(byId: chatId, in: snap) {
            Task { await selectChat(id: meta.id, folder: meta.folder) }
        } else {
            pendingDeepLinkChatId = chatId
            Task { await refreshState() }
        }
    }

    private func reloadActiveChat() async {
        guard let ref = selectedChatRef else { return }
        if let detail = try? await apiClient.fetchChat(id: ref.id, folder: ref.folder), selectedChatRef == ref {
            if activeChat != detail {
                activeChat = detail
            }
        }
    }

    private func reloadActiveChatIfDisconnected() async {
        if wsState != .connected {
            await reloadActiveChat()
        }
    }

    /// Отправляет текст и вложения текущего чата. `keepingDraft` — готовый ответ (чип, вариант):
    /// набранное и приложенное остаётся на месте. Возвращает `true`, если отправлено.
    @discardableResult
    func sendMessage(text: String, keepingDraft: Bool = false) async -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let key = currentDraftKey
        let currentFiles = keepingDraft ? [] : attachments[key]?.map(\.remotePath) ?? []
        guard !trimmed.isEmpty || !currentFiles.isEmpty, !isSending else { return false }

        isSending = true
        defer { isSending = false }

        return await attempt {
            if let ref = selectedChatRef {
                let wasRunning = activeChat?.running ?? false
                try await apiClient.sendMessage(
                    chatId: ref.id,
                    folder: ref.folder,
                    text: trimmed,
                    files: currentFiles
                )
                if !keepingDraft {
                    drafts[key] = ""
                    attachments[key] = []
                }
                if wasRunning {
                    showToast(L("Добавлено в очередь", "Added to the queue"), systemImage: "arrow.triangle.2.circlepath")
                }
                await reloadActiveChatIfDisconnected()
            } else {
                let res = try await apiClient.createChat(
                    folderNode: newChatFolderNodeId,
                    text: trimmed,
                    files: currentFiles
                )
                if !keepingDraft {
                    drafts[key] = ""
                    attachments[key] = []
                }
                await refreshState()
                if let chatId = res.chatId {
                    if let snap = snapshot, let meta = findChatMeta(byId: chatId, in: snap) {
                        await selectChat(id: meta.id, folder: meta.folder)
                    } else {
                        // Состояние с новым чатом ещё не дошло: откроем, когда придёт.
                        pendingDeepLinkChatId = chatId
                    }
                }
            }
        }
    }

    func stopActiveChat() async {
        guard let chat = activeChat else { return }
        await attempt { try await apiClient.stopChat(chatId: chat.id) }
    }

    func sendQueuedNow(index: Int, messageId: String) async {
        guard var chat = activeChat else { return }
        // Оптимистично переводим статус сразу на первом кадре без рывка туда-сюда.
        if chat.running {
            chat.interruptForQueue = true
            activeChat = chat
        }
        await attempt { try await apiClient.sendQueuedNow(chatId: chat.id, index: index, messageId: messageId) }
        await reloadActiveChatIfDisconnected()
    }

    func cancelQueued(index: Int, messageId: String) async {
        guard var chat = activeChat else { return }
        chat.queue.removeAll { $0.id == messageId }
        if chat.queue.isEmpty { chat.interruptForQueue = false }
        activeChat = chat
        let ok = await attempt { try await apiClient.cancelQueued(chatId: chat.id, index: index, messageId: messageId) }
        if !ok || wsState != .connected {
            await reloadActiveChat()
        }
    }

    /// «Вернуть в поле ввода»: сообщение уходит из очереди, текст и файлы — в черновик.
    func editQueued(index: Int, messageId: String) async {
        guard var chat = activeChat else { return }
        let key = "\(chat.folder)::\(chat.id)"
        chat.queue.removeAll { $0.id == messageId }
        if chat.queue.isEmpty { chat.interruptForQueue = false }
        activeChat = chat
        let ok = await attempt {
            let taken = try await apiClient.takeQueued(chatId: chat.id, index: index, messageId: messageId)
            let draft = (drafts[key] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            drafts[key] = draft.isEmpty ? taken.text : "\(draft)\n\n\(taken.text)"
            var list = attachments[key] ?? []
            for path in taken.files where !list.contains(where: { $0.remotePath == path }) {
                list.append(PendingAttachment(filename: (path as NSString).lastPathComponent, remotePath: path, size: 0, thumbnail: nil))
            }
            attachments[key] = list
            composerFocusRequest += 1
        }
        if !ok || wsState != .connected {
            await reloadActiveChat()
        }
    }

    /// Повторить ответ: заново отправить сообщение пользователя, после которого он шёл.
    func retry(assistantIndex: Int) async {
        guard let chat = activeChat, assistantIndex < chat.messages.count else { return }
        var index = assistantIndex - 1
        while index >= 0 {
            if case let .user(m) = chat.messages[index] {
                await resend(index: index, uuid: m.uuid, text: nil, rollback: false)
                return
            }
            index -= 1
        }
    }

    func resend(index: Int, uuid: String?, text: String?, rollback: Bool) async {
        guard let chat = activeChat else { return }
        let ok = await attempt {
            try await apiClient.resend(chatId: chat.id, folder: chat.folder, index: index, uuid: uuid, text: text, rollback: rollback)
        }
        if ok {
            editingMessage = nil
            await reloadActiveChatIfDisconnected()
        }
    }

    func replyApproval(index: Int, optionId: String, note: String? = nil) async {
        guard var chat = activeChat else { return }
        chat.approvals.removeAll { $0.index == index }
        activeChat = chat
        let ok = await attempt {
            try await apiClient.replyApproval(chatId: chat.id, index: index, optionId: optionId, note: note)
        }
        if !ok || wsState != .connected {
            await reloadActiveChat()
        }
    }

    func replyAsk(index: Int, answers: [[String]]?) async {
        guard var chat = activeChat else { return }
        chat.asks.removeAll { $0.index == index }
        activeChat = chat
        let ok = await attempt {
            try await apiClient.replyAsk(chatId: chat.id, index: index, answers: answers)
        }
        if !ok || wsState != .connected {
            await reloadActiveChat()
        }
    }

    func renameChat(id: String, folder: String, title: String) async {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        await attempt {
            try await apiClient.renameChat(chatId: id, folder: folder, title: trimmed)
            await refreshState()
            if selectedChatRef?.id == id && selectedChatRef?.folder == folder {
                await reloadActiveChat()
            }
            showToast(L("Переименовано", "Renamed"))
        }
    }

    func deleteChat(id: String, folder: String) async {
        await attempt {
            try await apiClient.deleteChat(chatId: id, folder: folder)
            if selectedChatRef?.id == id && selectedChatRef?.folder == folder {
                startNewChat()
            }
            drafts["\(folder)::\(id)"] = nil
            attachments["\(folder)::\(id)"] = nil
            await refreshState()
            showToast(L("Чат удалён", "Chat deleted"), systemImage: "trash")
        }
    }

    /// Выбор модели относится к открытому чату, а на экране нового чата — к новым чатам.
    func updatePick(_ pick: Pick) async {
        let ref = selectedChatRef
        await attempt {
            try await apiClient.updatePick(pick, chatId: ref?.id ?? "", folder: ref?.folder ?? "")
        }
    }

    // MARK: - Commands, Folders, Settings

    func loadCommands(_ provider: Provider) async {
        // Подсказки команд не стоят окна с ошибкой: не вышло — попробуем при следующем «/».
        if let list = try? await apiClient.fetchCommands(provider: provider) {
            commands[provider] = list
        }
    }

    func addFolder(path: String) async -> Bool {
        await attempt {
            let nodeId = try await apiClient.addFolder(path: path)
            newChatFolderNodeId = nodeId
            await refreshState()
        }
    }

    func setPromptSuggestions(_ on: Bool) async {
        await attempt {
            try await apiClient.setPromptSuggestions(on)
            try? await Task.sleep(nanoseconds: 300_000_000)
            await refreshState()
        }
    }

    func refreshLimits() async {
        let ok = await attempt { try await apiClient.refreshLimits() }
        if ok {
            showToast(L("Обновляю лимиты на ПК…", "Refreshing limits on the computer…"), systemImage: "arrow.clockwise")
        }
    }

    // MARK: - Attachments & Files

    /// `url` — временная копия на телефоне; после отправки на ПК удаляется, если `removeAfter`.
    func uploadAttachment(url: URL, filename: String, removeAfter: Bool, draft: String? = nil) async {
        let key = draft ?? currentDraftKey
        uploadingCount += 1
        defer {
            uploadingCount -= 1
            if removeAfter { try? FileManager.default.removeItem(at: url) }
        }

        let thumbnail = await Self.thumbnail(for: url)
        await attempt {
            let uploaded = try await withTunnelRecovery {
                try await apiClient.uploadFile(at: url, filename: filename)
            }
            var list = attachments[key] ?? []
            list.append(PendingAttachment(
                filename: uploaded.name,
                remotePath: uploaded.path,
                size: uploaded.size,
                thumbnail: thumbnail
            ))
            attachments[key] = list
        }
    }

    func uploadAttachment(data: Data, filename: String, draft: String? = nil) async {
        let key = draft ?? currentDraftKey
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString)-\(filename)")
        do {
            try data.write(to: url)
        } catch {
            errorMessage = error.localizedDescription
            return
        }
        await uploadAttachment(url: url, filename: filename, removeAfter: true, draft: key)
    }

    func removeAttachment(_ attachment: PendingAttachment) {
        let key = currentDraftKey
        attachments[key]?.removeAll { $0.id == attachment.id }
    }

    private nonisolated static func thumbnail(for url: URL) async -> Data? {
        let ext = url.pathExtension.lowercased()
        if MediaKind.videoExtensions.contains(ext) {
            let generator = AVAssetImageGenerator(asset: AVURLAsset(url: url))
            generator.appliesPreferredTrackTransform = true
            generator.maximumSize = CGSize(width: 240, height: 240)
            guard let image = try? await generator.image(at: .zero).image else { return nil }
            return UIImage(cgImage: image).jpegData(compressionQuality: 0.7)
        }
        guard MediaKind.imageExtensions.contains(ext),
              let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: 240
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else { return nil }
        return UIImage(cgImage: image).jpegData(compressionQuality: 0.7)
    }

    /// Открывает файл с ПК: картинка — просмотрщик, видео и звук — плеер, остальное — «Поделиться».
    func openRemoteFile(_ path: String) async {
        let name = (path as NSString).lastPathComponent
        switch MediaKind.of(path) {
        case .image:
            await attempt {
                let data = try await apiClient.fetchFileData(path: path)
                guard let image = UIImage(data: data) else {
                    throw APIError.serverError(statusCode: 0, message: L("Картинку не удалось прочитать", "Could not read the image"))
                }
                lightboxImage = LightboxImageItem(image: image, title: name)
            }
        case .video:
            showToast(L("Загружаю видео…", "Loading video…"), systemImage: "arrow.down.circle")
            await attempt {
                let url = try await apiClient.downloadFile(path: path)
                videoItem = VideoItem(url: url, title: name)
            }
        case .file:
            showToast(L("Загружаю файл…", "Loading file…"), systemImage: "arrow.down.circle")
            await attempt {
                let url = try await apiClient.downloadFile(path: path)
                shareItem = ShareItem(url: url)
            }
        }
    }

    // MARK: - Push Notifications

    func requestPushPermissions() {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { [weak self] granted, _ in
            Task { @MainActor in
                if granted {
                    UIApplication.shared.registerForRemoteNotifications()
                }
                await self?.refreshPushAuthorizationStatus()
            }
        }
    }

    func registerPushToken(_ hexToken: String) {
        apnsToken = hexToken
        Task {
            await syncPushTokenIfPossible()
        }
    }

    func refreshPushAuthorizationStatus() async {
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        switch settings.authorizationStatus {
        case .authorized, .provisional, .ephemeral:
            if apnsToken != nil {
                pushStatus = L("Активны", "Active")
            } else {
                pushStatus = L("Разрешены (ожидание токена APNs)", "Allowed (waiting for the APNs token)")
            }
        case .denied:
            pushStatus = L("Запрещены в настройках iOS", "Turned off in iOS Settings")
        case .notDetermined:
            pushStatus = L("Не запрошены", "Not requested yet")
        @unknown default:
            pushStatus = L("Неизвестно", "Unknown")
        }
    }

    private func syncPushTokenIfPossible() async {
        guard isPaired, let token = apnsToken, !token.isEmpty else { return }
        #if DEBUG
        let isSandbox = true
        #else
        let isSandbox = false
        #endif
        do {
            let muted = ["reply", "approval", "ask", "error"].filter { !wantsNotification(kind: $0) }
            try await apiClient.registerPushToken(token, sandbox: isSandbox, mutedKinds: muted)
            pushStatus = L("Активны", "Active")
        } catch {
            pushStatus = L("Токен получен, сервер не принял", "Token received, the server rejected it")
        }
    }

    /// Нужно ли показывать уведомление этого вида (`reply`, `approval`, `ask`, `error`).
    func wantsNotification(kind: String) -> Bool {
        switch kind {
        case "approval": return notifyApprovals
        case "ask": return notifyAsks
        case "error": return notifyErrors
        case "reply", "done": return notifyDone
        default: return true
        }
    }

    // MARK: - WebSocket Incoming Handling

    private func handleWSMessage(_ message: WsIncoming) {
        switch message {
        case let .state(snap):
            applySnapshot(snap)
        case let .chat(detail):
            if selectedChatRef?.id == detail.id && selectedChatRef?.folder == detail.folder {
                if activeChat != detail {
                    activeChat = detail
                }
            }
        case let .event(kind, chatId, title, _):
            handleEvent(kind: kind, chatId: chatId, title: title ?? "")
        case .pong, .unknown:
            break
        }
    }

    private func handleEvent(kind: String, chatId: String?, title: String) {
        guard wantsNotification(kind: kind) else { return }
        let isOpen = chatId == selectedChatRef?.id
        let feedback = UINotificationFeedbackGenerator()
        switch kind {
        case "approval", "ask":
            feedback.notificationOccurred(.warning)
            if !isOpen {
                showToast(title.isEmpty ? L("Нужно подтверждение", "Approval needed") : title, systemImage: "bell.fill")
            }
        case "error":
            feedback.notificationOccurred(.error)
            if !isOpen {
                showToast(title.isEmpty ? L("Ошибка у агента", "Agent error") : title, systemImage: "exclamationmark.triangle", isError: true)
            }
        case "reply", "done":
            if isOpen {
                feedback.notificationOccurred(.success)
            } else if !title.isEmpty {
                showToast(L("Готово: \(title)", "Done: \(title)"))
            }
        default:
            break
        }
    }

    // MARK: - Tree Search Helpers

    /// Все чаты без повторов.
    func allChats(in snap: RemoteSnapshot) -> [RemoteChatMeta] {
        var result: [RemoteChatMeta] = []
        var seen = Set<String>()
        func add(_ chats: [RemoteChatMeta]) {
            for chat in chats where seen.insert(chat.compositeKey).inserted {
                result.append(chat)
            }
        }
        func walk(_ nodes: [RemoteNode]) {
            for node in nodes {
                add(node.chats)
                walk(node.children)
            }
        }
        add(snap.pinned)
        add(snap.noFolderChats)
        walk(snap.tree)
        return result
    }

    func findChatMeta(byId id: String, in snapshot: RemoteSnapshot) -> RemoteChatMeta? {
        allChats(in: snapshot).first { $0.id == id }
    }

    func node(id: String) -> RemoteNode? {
        func search(_ nodes: [RemoteNode]) -> RemoteNode? {
            for node in nodes {
                if node.id == id { return node }
                if let found = search(node.children) { return found }
            }
            return nil
        }
        return search(snapshot?.tree ?? [])
    }

    func folderDisplayName(for folderPath: String) -> String {
        if folderPath.isEmpty { return L("Без папки", "No folder") }
        func search(_ nodes: [RemoteNode]) -> String? {
            for node in nodes {
                if node.path == folderPath { return node.name }
                if let child = search(node.children) { return child }
            }
            return nil
        }
        if let name = search(snapshot?.tree ?? []) { return name }
        // Чаты «без папки» лежат в служебной папке на ПК.
        if snapshot?.noFolderChats.contains(where: { $0.folder == folderPath }) == true {
            return L("Без папки", "No folder")
        }
        return (folderPath as NSString).lastPathComponent
    }
}
