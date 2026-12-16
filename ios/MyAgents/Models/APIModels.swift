import Foundation

// MARK: - Core Enums

enum Provider: String, Codable, CaseIterable, Identifiable, Hashable {
    case claude
    case codex
    case gemini

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .claude: return "Claude"
        case .codex: return "GPT"
        case .gemini: return "Gemini"
        }
    }

    var cliName: String {
        switch self {
        case .claude: return "Claude Code"
        case .codex: return "Codex CLI"
        case .gemini: return "Antigravity CLI"
        }
    }
}

/// Родные режимы разрешений всех трёх CLI; имена совпадают с сервером.
enum Mode: String, Codable, CaseIterable, Identifiable, Hashable {
    case ask = "Ask"
    case edits = "Edits"
    case auto = "Auto"
    case plan = "Plan"
    case bypass = "Bypass"
    case codexWorkspace = "CodexWorkspace"
    case codexApproveForMe = "CodexApproveForMe"
    case codexFullAccess = "CodexFullAccess"
    case codexReadOnly = "CodexReadOnly"

    var id: String { rawValue }

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = Mode(rawValue: raw) ?? .ask
    }

    static func options(for provider: Provider) -> [Mode] {
        provider == .codex
            ? [.codexWorkspace, .codexApproveForMe, .codexFullAccess, .codexReadOnly]
            : [.ask, .edits, .auto, .plan, .bypass]
    }

    /// Ближайший родной режим провайдера (как `Mode::normalize_for` на ПК).
    func normalized(for provider: Provider) -> Mode {
        if provider == .codex {
            switch self {
            case .codexWorkspace, .codexApproveForMe, .codexFullAccess, .codexReadOnly: return self
            case .ask, .edits: return .codexWorkspace
            case .auto: return .codexApproveForMe
            case .bypass: return .codexFullAccess
            case .plan: return .codexReadOnly
            }
        }
        switch self {
        case .ask, .edits, .auto, .plan, .bypass: return self
        case .codexWorkspace: return .ask
        case .codexApproveForMe: return .auto
        case .codexFullAccess: return .bypass
        case .codexReadOnly: return .plan
        }
    }

    func label(for provider: Provider) -> String {
        let m = normalized(for: provider)
        switch provider {
        case .claude:
            switch m {
            case .edits: return L("Правки сам", "Accept edits")
            case .auto: return L("Авто", "Auto")
            case .plan: return L("План", "Plan mode")
            case .bypass: return L("Без вопросов", "Bypass permissions")
            default: return L("Спрашивать", "Ask permissions")
            }
        case .codex:
            switch m {
            case .codexApproveForMe: return L("Авто-проверка", "Approve for me")
            case .codexFullAccess: return L("Полный доступ", "Full access")
            case .codexReadOnly: return L("Только чтение", "Read only")
            default: return L("Рабочая папка", "Workspace")
            }
        case .gemini:
            switch m {
            case .edits: return L("Принимать правки", "Accept edits")
            case .auto: return L("Авто (песочница)", "Auto (sandbox)")
            case .plan: return L("Планирование", "Planning")
            case .bypass: return L("Всегда разрешать", "Always proceed")
            default: return L("Запрос проверки", "Request review")
            }
        }
    }

    func hint(for provider: Provider) -> String {
        let m = normalized(for: provider)
        switch provider {
        case .claude:
            switch m {
            case .edits: return L("Claude Code (acceptEdits): правки файлов без вопросов, команды по запросу", "Claude Code (acceptEdits): edit files without asking, ask before commands")
            case .auto: return L("Claude Code (auto): классификатор одобряет безопасное и спрашивает о рискованном", "Claude Code (auto): classifier approves safe actions and asks about risky ones")
            case .plan: return L("Claude Code (plan): только разобраться и составить план, ничего не меняя", "Claude Code (plan): only investigate and make a plan, change nothing")
            case .bypass: return L("Claude Code (bypassPermissions): выполнять все действия и MCP без подтверждений", "Claude Code (bypassPermissions): run all actions and MCP tools without prompting")
            default: return L("Claude Code (default): спрашивать перед правками файлов и командами", "Claude Code (default): ask before file edits and commands")
            }
        case .codex:
            switch m {
            case .codexApproveForMe: return L("Codex (--approve-for-me · auto_review): авто-ревьюер одобряет безопасные команды, сеть и MCP", "Codex (--approve-for-me · auto_review): auto-reviewer approves safe commands, network, and MCP")
            case .codexFullAccess: return L("Codex (danger-full-access): полный доступ без песочницы с авто-проверкой MCP", "Codex (danger-full-access): unrestricted system access with MCP auto-review")
            case .codexReadOnly: return L("Codex (read-only): только чтение и анализ, без изменений файлов", "Codex (read-only): read and analyze only, no file edits")
            default: return L("Codex (workspace-write · on-request): правки в папке, спрашивает про сеть, выход наружу и MCP", "Codex (workspace-write · on-request): workspace edits; asks for network, outside writes, and MCP")
            }
        case .gemini:
            switch m {
            case .edits: return L("Antigravity (accept-edits): правки файлов в папке без вопросов, команды и MCP по запросу", "Antigravity (accept-edits): auto-approve workspace edits; ask before commands and MCP")
            case .auto: return L("Antigravity (auto + --sandbox): безопасные правки и команды в песочнице; риск и внешние MCP по запросу", "Antigravity (auto + --sandbox): safe edits and sandboxed commands auto-approved; risky/external MCP ask")
            case .plan: return L("Antigravity (plan): только изучить проект и составить план без изменений", "Antigravity (plan): investigate and make a plan without changing files")
            case .bypass: return L("Antigravity (--dangerously-skip-permissions): выполнять правки, команды и все MCP без вопросов", "Antigravity (--dangerously-skip-permissions): auto-approve all edits, commands, and MCP tools")
            default: return L("Antigravity (default): спрашивать перед правками, командами и инструментами", "Antigravity (default): ask before edits, commands, and tools")
            }
        }
    }
}

enum ToolStatus: String, Codable, Hashable {
    case running = "Running"
    case ok = "Ok"
    case failed = "Failed"
}

enum PlanStatus: String, Codable, Hashable {
    case pending = "Pending"
    case inProgress = "InProgress"
    case done = "Done"
}

// MARK: - Auth & Health

struct HealthResponse: Codable {
    let ok: Bool
    let name: String
    let version: String
}

struct PairRequest: Codable {
    let code: String
    let deviceName: String
    let platform: String

    enum CodingKeys: String, CodingKey {
        case code
        case deviceName = "device_name"
        case platform
    }
}

struct PairResponse: Codable {
    let deviceId: String
    let token: String
    let serverName: String
    let discoveryTopic: String?
    let discoveryKey: String?

    enum CodingKeys: String, CodingKey {
        case deviceId = "device_id"
        case token
        case serverName = "server_name"
        case discoveryTopic = "discovery_topic"
        case discoveryKey = "discovery_key"
    }
}

struct PushRegisterRequest: Codable {
    let apnsToken: String
    let sandbox: Bool
    /// Виды, выключенные в настройках телефона: ПК их не шлёт.
    let mutedKinds: [String]

    enum CodingKeys: String, CodingKey {
        case apnsToken = "apns_token"
        case sandbox
        case mutedKinds = "muted_kinds"
    }
}

// MARK: - Snapshot & Sidebar Tree

struct Pick: Codable, Equatable, Hashable {
    var provider: Provider
    var model: String?
    var effort: String?
    var mode: Mode
    var ultra: Bool
    var fast: Bool

    init(
        provider: Provider = .claude,
        model: String? = nil,
        effort: String? = nil,
        mode: Mode = .ask,
        ultra: Bool = false,
        fast: Bool = false
    ) {
        self.provider = provider
        self.model = model
        self.effort = effort
        self.mode = mode
        self.ultra = ultra
        self.fast = fast
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        provider = try c.decodeIfPresent(Provider.self, forKey: .provider) ?? .claude
        model = try c.decodeIfPresent(String.self, forKey: .model)
        effort = try c.decodeIfPresent(String.self, forKey: .effort)
        mode = try c.decodeIfPresent(Mode.self, forKey: .mode) ?? .ask
        ultra = try c.decodeIfPresent(Bool.self, forKey: .ultra) ?? false
        fast = try c.decodeIfPresent(Bool.self, forKey: .fast) ?? false
    }
}

struct ModelInfo: Decodable, Identifiable, Hashable {
    let id: String
    let name: String
    let description: String
    let efforts: [String]
    let defaultEffort: String?
    let fast: Bool

    enum CodingKeys: String, CodingKey {
        case id, name, description, efforts
        case defaultEffort = "default_effort"
        case fast
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
        description = try c.decodeIfPresent(String.self, forKey: .description) ?? ""
        efforts = try c.decodeIfPresent([String].self, forKey: .efforts) ?? []
        defaultEffort = try c.decodeIfPresent(String.self, forKey: .defaultEffort)
        fast = try c.decodeIfPresent(Bool.self, forKey: .fast) ?? false
    }
}

struct RemoteChatMeta: Decodable, Identifiable, Hashable {
    let id: String
    let folder: String
    let title: String
    let updatedAt: String
    let provider: Provider?
    let running: Bool
    let pendingApprovals: Int
    let pendingAsks: Int
    let titling: Bool

    var compositeKey: String { "\(folder)::\(id)" }
    var totalPending: Int { pendingApprovals + pendingAsks }

    init(
        id: String,
        folder: String,
        title: String,
        updatedAt: String,
        provider: Provider?,
        running: Bool,
        pendingApprovals: Int,
        pendingAsks: Int,
        titling: Bool = false
    ) {
        self.id = id
        self.folder = folder
        self.title = title
        self.updatedAt = updatedAt
        self.provider = provider
        self.running = running
        self.pendingApprovals = pendingApprovals
        self.pendingAsks = pendingAsks
        self.titling = titling
    }

    enum CodingKeys: String, CodingKey {
        case id, folder, title
        case updatedAt = "updated_at"
        case provider, running
        case pendingApprovals = "pending_approvals"
        case pendingAsks = "pending_asks"
        case titling
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        folder = try c.decodeIfPresent(String.self, forKey: .folder) ?? ""
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        updatedAt = try c.decodeIfPresent(String.self, forKey: .updatedAt) ?? ""
        provider = try c.decodeIfPresent(Provider.self, forKey: .provider)
        running = try c.decodeIfPresent(Bool.self, forKey: .running) ?? false
        pendingApprovals = try c.decodeIfPresent(Int.self, forKey: .pendingApprovals) ?? 0
        pendingAsks = try c.decodeIfPresent(Int.self, forKey: .pendingAsks) ?? 0
        titling = try c.decodeIfPresent(Bool.self, forKey: .titling) ?? false
    }
}

struct RemoteNode: Decodable, Identifiable, Hashable {
    let id: String
    let name: String
    let path: String?
    let chats: [RemoteChatMeta]
    let children: [RemoteNode]

    enum CodingKeys: String, CodingKey {
        case id, name, path, chats, children
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decodeIfPresent(String.self, forKey: .name) ?? ""
        path = try c.decodeIfPresent(String.self, forKey: .path)
        chats = try c.decodeIfPresent([RemoteChatMeta].self, forKey: .chats) ?? []
        children = try c.decodeIfPresent([RemoteNode].self, forKey: .children) ?? []
    }
}

struct RemoteLimit: Decodable, Identifiable, Hashable {
    var id: String { label }
    let label: String
    let usedPct: Double
    let resetsAt: String?

    enum CodingKeys: String, CodingKey {
        case label
        case usedPct = "used_pct"
        case resetsAt = "resets_at"
    }

    init(label: String, usedPct: Double, resetsAt: String?) {
        self.label = label
        self.usedPct = usedPct
        self.resetsAt = resetsAt
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        usedPct = try c.decodeIfPresent(Double.self, forKey: .usedPct) ?? 0
        resetsAt = try c.decodeIfPresent(String.self, forKey: .resetsAt)
    }
}

struct RemoteAccountLimit: Decodable, Identifiable, Hashable {
    let id: String
    let label: String
    let loggedIn: Bool?
    let who: String?
    let plan: String?
    let exhausted: Bool
    let exhaustedThirdParty: Bool
    let limits: [RemoteLimit]

    enum CodingKeys: String, CodingKey {
        case id, label
        case loggedIn = "logged_in"
        case who, plan, exhausted, limits
        case exhaustedThirdParty = "exhausted_third_party"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? UUID().uuidString
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        loggedIn = try c.decodeIfPresent(Bool.self, forKey: .loggedIn)
        who = try c.decodeIfPresent(String.self, forKey: .who)
        plan = try c.decodeIfPresent(String.self, forKey: .plan)
        exhausted = try c.decodeIfPresent(Bool.self, forKey: .exhausted) ?? false
        exhaustedThirdParty = try c.decodeIfPresent(Bool.self, forKey: .exhaustedThirdParty) ?? false
        limits = try c.decodeIfPresent([RemoteLimit].self, forKey: .limits) ?? []
    }
}

struct RemoteProviderLimits: Decodable, Identifiable, Hashable {
    var id: Provider { provider }
    let provider: Provider
    let accounts: [RemoteAccountLimit]

    enum CodingKeys: String, CodingKey {
        case provider, accounts
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        provider = try c.decode(Provider.self, forKey: .provider)
        accounts = try c.decodeIfPresent([RemoteAccountLimit].self, forKey: .accounts) ?? []
    }
}

struct RemoteMode: Decodable, Hashable {
    let id: Mode
}

struct RemoteModes: Decodable, Hashable {
    /// Режим, который встаёт при переходе на этого провайдера.
    let defaultMode: Mode?
    let options: [RemoteMode]

    enum CodingKeys: String, CodingKey {
        case defaultMode = "default"
        case options
    }
}

struct RemoteSnapshot: Decodable, Equatable {
    let serverName: String
    let tree: [RemoteNode]
    let noFolderChats: [RemoteChatMeta]
    let pinned: [RemoteChatMeta]
    let openChat: String?
    let pick: Pick
    let newChatPick: Pick?
    let catalogs: [String: [ModelInfo]]
    let catalogMain: [String: [String]]
    let modes: [String: RemoteModes]
    let limits: [RemoteProviderLimits]
    let promptSuggestions: Bool

    enum CodingKeys: String, CodingKey {
        case serverName = "server_name"
        case tree
        case noFolderChats = "no_folder_chats"
        case pinned
        case openChat = "open_chat"
        case pick
        case newChatPick = "new_chat_pick"
        case catalogs
        case catalogMain = "catalog_main"
        case modes
        case limits
        case promptSuggestions = "prompt_suggestions"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        serverName = try c.decodeIfPresent(String.self, forKey: .serverName) ?? "My Agents"
        tree = try c.decodeIfPresent([RemoteNode].self, forKey: .tree) ?? []
        noFolderChats = try c.decodeIfPresent([RemoteChatMeta].self, forKey: .noFolderChats) ?? []
        pinned = try c.decodeIfPresent([RemoteChatMeta].self, forKey: .pinned) ?? []
        openChat = try c.decodeIfPresent(String.self, forKey: .openChat)
        pick = try c.decodeIfPresent(Pick.self, forKey: .pick) ?? Pick()
        newChatPick = try c.decodeIfPresent(Pick.self, forKey: .newChatPick)
        catalogs = try c.decodeIfPresent([String: [ModelInfo]].self, forKey: .catalogs) ?? [:]
        catalogMain = try c.decodeIfPresent([String: [String]].self, forKey: .catalogMain) ?? [:]
        modes = try c.decodeIfPresent([String: RemoteModes].self, forKey: .modes) ?? [:]
        limits = try c.decodeIfPresent([RemoteProviderLimits].self, forKey: .limits) ?? []
        promptSuggestions = try c.decodeIfPresent(Bool.self, forKey: .promptSuggestions) ?? true
    }

    func models(_ provider: Provider) -> [ModelInfo] {
        catalogs[provider.rawValue] ?? []
    }

    func modeOptions(_ provider: Provider) -> [Mode] {
        let fromServer = modes[provider.rawValue]?.options.map(\.id) ?? []
        return fromServer.isEmpty ? Mode.options(for: provider) : fromServer
    }

    func modelName(_ provider: Provider, _ id: String?) -> String {
        guard let id, !id.isEmpty else { return provider.displayName }
        return models(provider).first(where: { $0.id == id })?.name ?? id
    }
}

// MARK: - Chat Detail, Messages & Parts

struct PlanItem: Decodable, Equatable, Hashable {
    let text: String
    let status: PlanStatus

    enum CodingKeys: String, CodingKey {
        case text, status
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        status = try c.decodeIfPresent(PlanStatus.self, forKey: .status) ?? .pending
    }
}

struct ToolPart: Equatable, Identifiable {
    let id: String
    let title: String
    let detail: String
    let status: ToolStatus
    let output: String
    let files: [String]

    /// Инструмент, которым агент прислал файлы пользователю: они видны и вне свёрнутого хода работы.
    var isSendTool: Bool {
        let t = title.lowercased()
        return t.contains("senduserfile") || t.contains("send_file") || t.contains("sendfile") || t.contains("картинка")
    }
}

enum Part: Decodable, Equatable {
    case text(String)
    case thinking(String)
    case plan([PlanItem])
    case asked(question: String, answer: String)
    case tool(ToolPart)
    case unknown

    enum CodingKeys: String, CodingKey {
        case t
        case text
        case items
        case question, answer
        case id, title, detail, status, output, files
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let tag = try c.decodeIfPresent(String.self, forKey: .t) ?? ""
        switch tag {
        case "Text":
            self = .text(try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "Thinking":
            self = .thinking(try c.decodeIfPresent(String.self, forKey: .text) ?? "")
        case "Plan":
            self = .plan(try c.decodeIfPresent([PlanItem].self, forKey: .items) ?? [])
        case "Asked":
            self = .asked(
                question: try c.decodeIfPresent(String.self, forKey: .question) ?? "",
                answer: try c.decodeIfPresent(String.self, forKey: .answer) ?? ""
            )
        case "Tool":
            self = .tool(ToolPart(
                id: try c.decodeIfPresent(String.self, forKey: .id) ?? UUID().uuidString,
                title: try c.decodeIfPresent(String.self, forKey: .title) ?? "",
                detail: try c.decodeIfPresent(String.self, forKey: .detail) ?? "",
                status: try c.decodeIfPresent(ToolStatus.self, forKey: .status) ?? .running,
                output: try c.decodeIfPresent(String.self, forKey: .output) ?? "",
                files: try c.decodeIfPresent([String].self, forKey: .files) ?? []
            ))
        default:
            self = .unknown
        }
    }

    var isText: Bool {
        if case .text = self { return true }
        return false
    }
}

struct UserMsg: Equatable {
    let text: String
    let files: [String]
    let at: String
    let uuid: String?
    let steered: Bool
}

struct AssistantMsg: Equatable {
    let account: String
    let provider: Provider
    let model: String
    let effort: String?
    let parts: [Part]
    let at: String
    let done: Bool
    let error: String?
}

enum Msg: Decodable, Equatable {
    case user(UserMsg)
    case assistant(AssistantMsg)
    case `switch`(from: String, to: String, handoff: Bool, at: String)
    case notice(text: String, at: String)
    case unknown

    enum CodingKeys: String, CodingKey {
        case kind
        case text, files, at, uuid, steered
        case account, provider, model, effort, parts, done, error
        case from, to, handoff
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        let at = try c.decodeIfPresent(String.self, forKey: .at) ?? ""
        switch kind {
        case "User":
            self = .user(UserMsg(
                text: try c.decodeIfPresent(String.self, forKey: .text) ?? "",
                files: try c.decodeIfPresent([String].self, forKey: .files) ?? [],
                at: at,
                uuid: try c.decodeIfPresent(String.self, forKey: .uuid),
                steered: try c.decodeIfPresent(Bool.self, forKey: .steered) ?? false
            ))
        case "Assistant":
            self = .assistant(AssistantMsg(
                account: try c.decodeIfPresent(String.self, forKey: .account) ?? "",
                provider: try c.decodeIfPresent(Provider.self, forKey: .provider) ?? .claude,
                model: try c.decodeIfPresent(String.self, forKey: .model) ?? "",
                effort: try c.decodeIfPresent(String.self, forKey: .effort),
                parts: try c.decodeIfPresent([Part].self, forKey: .parts) ?? [],
                at: at,
                done: try c.decodeIfPresent(Bool.self, forKey: .done) ?? false,
                error: try c.decodeIfPresent(String.self, forKey: .error)
            ))
        case "Switch":
            self = .switch(
                from: try c.decodeIfPresent(String.self, forKey: .from) ?? "",
                to: try c.decodeIfPresent(String.self, forKey: .to) ?? "",
                handoff: try c.decodeIfPresent(Bool.self, forKey: .handoff) ?? false,
                at: at
            )
        case "Notice":
            self = .notice(text: try c.decodeIfPresent(String.self, forKey: .text) ?? "", at: at)
        default:
            self = .unknown
        }
    }

    var at: String {
        switch self {
        case let .user(m): return m.at
        case let .assistant(m): return m.at
        case let .switch(_, _, _, at): return at
        case let .notice(_, at): return at
        case .unknown: return ""
        }
    }
}

struct RemoteQueuedMsg: Decodable, Identifiable, Equatable {
    let id: String
    let text: String
    let files: [String]
    let at: String

    enum CodingKeys: String, CodingKey {
        case id, text, files, at
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? UUID().uuidString
        text = try c.decodeIfPresent(String.self, forKey: .text) ?? ""
        files = try c.decodeIfPresent([String].self, forKey: .files) ?? []
        at = try c.decodeIfPresent(String.self, forKey: .at) ?? ""
    }
}

enum ApprovalOptionKind: String, Decodable {
    case allow
    case allowAlways = "allow_always"
    case deny
}

struct RemoteApprovalOption: Decodable, Identifiable, Equatable {
    let id: String
    let label: String
    let kind: ApprovalOptionKind

    enum CodingKeys: String, CodingKey {
        case id, label, kind
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? id
        kind = try c.decodeIfPresent(ApprovalOptionKind.self, forKey: .kind) ?? .allow
    }
}

struct RemoteApproval: Decodable, Identifiable, Equatable {
    var id: Int { index }
    let index: Int
    let title: String
    let detail: String
    /// Пояснение агента, зачем это действие.
    let description: String
    let options: [RemoteApprovalOption]

    enum CodingKeys: String, CodingKey {
        case index, title, detail, description, options
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        index = try c.decodeIfPresent(Int.self, forKey: .index) ?? 0
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        detail = try c.decodeIfPresent(String.self, forKey: .detail) ?? ""
        description = try c.decodeIfPresent(String.self, forKey: .description) ?? ""
        options = try c.decodeIfPresent([RemoteApprovalOption].self, forKey: .options) ?? []
    }
}

struct RemoteAskOption: Decodable, Identifiable, Equatable, Hashable {
    var id: String { label }
    let label: String
    let description: String

    enum CodingKeys: String, CodingKey {
        case label, description
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        label = try c.decodeIfPresent(String.self, forKey: .label) ?? ""
        description = try c.decodeIfPresent(String.self, forKey: .description) ?? ""
    }
}

struct RemoteAskQuestion: Decodable, Identifiable, Equatable {
    let id: String
    let header: String
    let question: String
    let options: [RemoteAskOption]
    let multi: Bool
    let other: Bool
    let secret: Bool

    enum CodingKeys: String, CodingKey {
        case id, header, question, options, multi, other, secret
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decodeIfPresent(String.self, forKey: .id) ?? UUID().uuidString
        header = try c.decodeIfPresent(String.self, forKey: .header) ?? ""
        question = try c.decodeIfPresent(String.self, forKey: .question) ?? ""
        options = try c.decodeIfPresent([RemoteAskOption].self, forKey: .options) ?? []
        multi = try c.decodeIfPresent(Bool.self, forKey: .multi) ?? false
        other = try c.decodeIfPresent(Bool.self, forKey: .other) ?? false
        secret = try c.decodeIfPresent(Bool.self, forKey: .secret) ?? false
    }
}

struct RemoteAsk: Decodable, Identifiable, Equatable {
    var id: Int { index }
    let index: Int
    let title: String
    let detail: String
    let questions: [RemoteAskQuestion]

    enum CodingKeys: String, CodingKey {
        case index, title, detail, questions
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        index = try c.decodeIfPresent(Int.self, forKey: .index) ?? 0
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        detail = try c.decodeIfPresent(String.self, forKey: .detail) ?? ""
        questions = try c.decodeIfPresent([RemoteAskQuestion].self, forKey: .questions) ?? []
    }
}

struct RemoteReplyOption: Decodable, Equatable {
    let value: String
    let note: String
}

struct RemoteReplyOptions: Decodable, Equatable {
    let question: String
    let options: [RemoteReplyOption]
    /// Сколько первых строк ответа остаётся, когда вопрос и список показаны карточкой.
    let keepLines: Int

    enum CodingKeys: String, CodingKey {
        case question, options
        case keepLines = "keep_lines"
    }
}

struct RemoteChatDetail: Decodable, Identifiable, Equatable {
    let id: String
    let folder: String
    let title: String
    let provider: Provider?
    let model: String?
    let effort: String?
    let mode: Mode
    let ultra: Bool
    let fast: Bool
    var running: Bool
    let canSteer: Bool
    var interruptForQueue: Bool
    let context: [UInt64]?
    let messages: [Msg]
    var queue: [RemoteQueuedMsg]
    var approvals: [RemoteApproval]
    var asks: [RemoteAsk]
    let replyChips: [String]
    let replyOptions: RemoteReplyOptions?

    enum CodingKeys: String, CodingKey {
        case id, folder, title, provider, model, effort, mode, ultra, fast, running
        case canSteer = "can_steer"
        case interruptForQueue = "interrupt_for_queue"
        case context, messages, queue, approvals, asks
        case nativeMode = "native_mode"
        case replyChips = "reply_chips"
        case replyOptions = "reply_options"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        folder = try c.decodeIfPresent(String.self, forKey: .folder) ?? ""
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        provider = try c.decodeIfPresent(Provider.self, forKey: .provider)
        model = try c.decodeIfPresent(String.self, forKey: .model)
        effort = try c.decodeIfPresent(String.self, forKey: .effort)
        let native = try c.decodeIfPresent(Mode.self, forKey: .nativeMode)
        let compat = try c.decodeIfPresent(Mode.self, forKey: .mode)
        mode = native ?? compat ?? .ask
        ultra = try c.decodeIfPresent(Bool.self, forKey: .ultra) ?? false
        fast = try c.decodeIfPresent(Bool.self, forKey: .fast) ?? false
        running = try c.decodeIfPresent(Bool.self, forKey: .running) ?? false
        canSteer = try c.decodeIfPresent(Bool.self, forKey: .canSteer) ?? false
        interruptForQueue = try c.decodeIfPresent(Bool.self, forKey: .interruptForQueue) ?? false
        context = try c.decodeIfPresent([UInt64].self, forKey: .context)
        messages = try c.decodeIfPresent([Msg].self, forKey: .messages) ?? []
        queue = try c.decodeIfPresent([RemoteQueuedMsg].self, forKey: .queue) ?? []
        approvals = try c.decodeIfPresent([RemoteApproval].self, forKey: .approvals) ?? []
        asks = try c.decodeIfPresent([RemoteAsk].self, forKey: .asks) ?? []
        replyChips = try c.decodeIfPresent([String].self, forKey: .replyChips) ?? []
        replyOptions = try c.decodeIfPresent(RemoteReplyOptions.self, forKey: .replyOptions)
    }
}

// MARK: - Requests & Responses

struct CreateChatRequest: Encodable {
    let folderNode: String?
    let text: String
    let files: [String]

    enum CodingKeys: String, CodingKey {
        case folderNode = "folder_node"
        case text, files
    }
}

struct CreateChatResponse: Decodable {
    let ok: Bool
    let chatId: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case chatId = "chat_id"
    }
}

struct SendMessageRequest: Encodable {
    let folder: String
    let text: String
    let files: [String]
}

struct ApprovalReplyRequest: Encodable {
    let optionId: String
    let note: String?

    enum CodingKeys: String, CodingKey {
        case optionId = "option_id"
        case note
    }
}

struct AskReplyRequest: Encodable {
    let answers: [[String]]?

    enum CodingKeys: String, CodingKey {
        case answers
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        if let answers {
            try c.encode(answers, forKey: .answers)
        } else {
            try c.encodeNil(forKey: .answers)
        }
    }
}

struct RenameChatRequest: Encodable {
    let folder: String
    let title: String
}

struct PickRequest: Encodable {
    let provider: Provider
    let model: String?
    let effort: String?
    let mode: Mode
    let ultra: Bool
    let fast: Bool
    /// Пустая строка — выбор для новых чатов.
    let chatId: String
    let folder: String

    enum CodingKeys: String, CodingKey {
        case provider, model, effort, mode, ultra, fast
        case chatId = "chat_id"
        case folder
    }

    init(_ pick: Pick, chatId: String, folder: String) {
        provider = pick.provider
        model = pick.model
        effort = pick.effort
        mode = pick.mode
        ultra = pick.ultra
        fast = pick.fast
        self.chatId = chatId
        self.folder = folder
    }
}

struct PinRequest: Encodable {
    let pinned: Bool
    let folder: String
}

struct QueueActionRequest: Encodable {
    /// Идентификатор сообщения: очередь на ПК могла сдвинуться, пока телефон рисовал её.
    let id: String
}

struct TakenQueuedMessage: Decodable {
    let text: String
    let files: [String]
}

struct ResendRequest: Encodable {
    let folder: String
    let index: Int
    let uuid: String?
    let text: String?
    let rollback: Bool
}

struct SlashCommand: Decodable, Identifiable, Equatable {
    var id: String { name }
    let name: String
    let description: String
}

struct CommandsResponse: Decodable {
    let commands: [SlashCommand]
}

struct DirEntry: Decodable, Identifiable, Equatable {
    var id: String { path }
    let name: String
    let path: String
}

struct DirListing: Decodable, Equatable {
    let path: String
    let parent: String?
    let dirs: [DirEntry]
}

struct MkdirRequest: Encodable {
    let path: String
    let name: String
}

struct MkdirResponse: Decodable {
    let path: String
}

struct AddFolderRequest: Encodable {
    let path: String
}

struct AddFolderResponse: Decodable {
    let nodeId: String

    enum CodingKeys: String, CodingKey {
        case nodeId = "node_id"
    }
}

struct SettingsRequest: Encodable {
    let promptSuggestions: Bool

    enum CodingKeys: String, CodingKey {
        case promptSuggestions = "prompt_suggestions"
    }
}

struct AboutCli: Decodable, Identifiable {
    var id: Provider { provider }
    let provider: Provider
    let name: String
    let path: String?
}

struct AboutInfo: Decodable {
    let version: String
    let configFile: String
    let dataDir: String
    let scratchDir: String
    let clis: [AboutCli]

    enum CodingKeys: String, CodingKey {
        case version
        case configFile = "config_file"
        case dataDir = "data_dir"
        case scratchDir = "scratch_dir"
        case clis
    }
}

struct PluginRow: Decodable, Identifiable {
    let id: String
    let name: String
    let version: String
    let enabled: Bool
    let note: String
    let builtin: Bool
}

struct AccountPlugins: Decodable, Identifiable {
    let id: String
    let provider: Provider
    let label: String
    let plugins: [PluginRow]
    let skills: [String]?
    let error: String?
}

struct PluginsResponse: Decodable {
    let accounts: [AccountPlugins]
}

struct UploadFileResponse: Decodable {
    let path: String
    let name: String
    let size: UInt64
}

// MARK: - WebSocket Protocol

enum WsOutgoing: Encodable {
    case subscribe(chatId: String, folder: String)
    case ping

    enum CodingKeys: String, CodingKey {
        case type
        case chatId = "chat_id"
        case folder
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        switch self {
        case let .subscribe(chatId, folder):
            try c.encode("subscribe", forKey: .type)
            try c.encode(chatId, forKey: .chatId)
            try c.encode(folder, forKey: .folder)
        case .ping:
            try c.encode("ping", forKey: .type)
        }
    }
}

enum WsIncoming: Decodable {
    case state(RemoteSnapshot)
    case chat(RemoteChatDetail)
    case event(kind: String, chatId: String?, title: String?, body: String?)
    case pong
    case unknown(String)

    enum CodingKeys: String, CodingKey {
        case type
        case snapshot
        case chat
        case kind
        case chatId = "chat_id"
        case title
        case body
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let type = try c.decodeIfPresent(String.self, forKey: .type) ?? ""
        switch type {
        case "state":
            self = .state(try c.decode(RemoteSnapshot.self, forKey: .snapshot))
        case "chat":
            self = .chat(try c.decode(RemoteChatDetail.self, forKey: .chat))
        case "event":
            self = .event(
                kind: try c.decodeIfPresent(String.self, forKey: .kind) ?? "",
                chatId: try c.decodeIfPresent(String.self, forKey: .chatId),
                title: try c.decodeIfPresent(String.self, forKey: .title),
                body: try c.decodeIfPresent(String.self, forKey: .body)
            )
        case "pong":
            self = .pong
        default:
            self = .unknown(type)
        }
    }
}

// MARK: - Date Formatting Helpers

enum DateFormatting {
    private static let iso: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()

    private static let isoFraction: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    private static let formatterLock = NSLock()
    private static var formatters: [String: DateFormatter] = [:]

    private static func formatter(_ pattern: String) -> DateFormatter {
        let lang = AppLanguage.current
        let key = "\(lang.rawValue)::\(pattern)"
        formatterLock.lock()
        defer { formatterLock.unlock() }
        if let cached = formatters[key] {
            return cached
        }
        let f = DateFormatter()
        f.locale = lang.locale
        f.dateFormat = pattern
        formatters[key] = f
        return f
    }

    /// Сервер шлёт до девяти знаков после секунды, Foundation уверенно читает три.
    static func parse(_ raw: String) -> Date? {
        if raw.isEmpty { return nil }
        guard let dot = raw.firstIndex(of: ".") else { return iso.date(from: raw) }
        var end = raw.index(after: dot)
        while end < raw.endIndex, raw[end].isNumber {
            end = raw.index(after: end)
        }
        let digits = String(raw[raw.index(after: dot)..<end].prefix(3))
        let millis = digits.padding(toLength: 3, withPad: "0", startingAt: 0)
        return isoFraction.date(from: "\(raw[..<dot]).\(millis)\(raw[end...])")
    }

    static func clock(_ raw: String) -> String {
        guard let date = parse(raw) else { return "" }
        return formatter("HH:mm").string(from: date)
    }

    static func full(_ raw: String) -> String {
        guard let date = parse(raw) else { return "" }
        return formatter("d MMMM yyyy, HH:mm").string(from: date)
    }

    /// Заголовок разделителя дней: «Сегодня», «Вчера» или дата.
    static func dayLabel(_ date: Date) -> String {
        let calendar = Calendar.current
        if calendar.isDateInToday(date) { return L("Сегодня", "Today") }
        if calendar.isDateInYesterday(date) { return L("Вчера", "Yesterday") }
        let sameYear = calendar.component(.year, from: date) == calendar.component(.year, from: Date())
        return formatter(sameYear ? "d MMMM" : "d MMMM yyyy").string(from: date)
    }

    static func shortTimestamp(_ raw: String) -> String {
        guard let date = parse(raw) else { return "" }
        if Calendar.current.isDateInToday(date) {
            return formatter("HH:mm").string(from: date)
        }
        return formatter("dd.MM HH:mm").string(from: date)
    }

    static func relativeAgo(_ raw: String) -> String {
        guard let date = parse(raw) else { return "" }
        let s = max(0, Date().timeIntervalSince(date))
        if s < 60 { return L("сейчас", "now") }
        if s < 3600 { return "\(Int(s / 60)) " + L("мин", "min") }
        if s < 86400 { return "\(Int(s / 3600)) " + L("ч", "h") }
        if s < 172800 { return L("вчера", "yesterday") }
        return "\(Int(s / 86400)) " + L("дн", "d")
    }
}
