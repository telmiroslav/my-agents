import SwiftUI
import UIKit

// MARK: - User Message

struct UserMessageView: View {
    @EnvironmentObject private var store: AppStore

    let message: UserMsg
    let index: Int
    let chat: RemoteChatDetail

    private var chatKey: String { "\(chat.folder)::\(chat.id)" }

    private var isEditing: Bool {
        store.editingMessage?.chatKey == chatKey && store.editingMessage?.index == index
    }

    var body: some View {
        if isEditing {
            EditMessageBox(files: message.files, canRollback: message.uuid != nil && chat.provider == .claude)
        } else {
            bubble
        }
    }

    private var bubble: some View {
        HStack {
            Spacer(minLength: 56)

            VStack(alignment: .trailing, spacing: 6) {
                if message.steered {
                    HStack(spacing: 4) {
                        Image(systemName: "bolt.fill")
                            .font(.system(size: 10))
                        Text(L("На лету", "Steered"))
                            .font(.system(size: 11, weight: .semibold))
                    }
                    .foregroundStyle(Theme.warn)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 3)
                    .background(Theme.warn.opacity(0.16), in: Capsule())
                }

                if !message.files.isEmpty {
                    MediaGridView(files: message.files.map { MediaRef(path: $0, caption: "") }, alignment: .trailing)
                }

                if !message.text.isEmpty {
                    Text(message.text)
                        .font(.system(size: store.textSize.bodySize))
                        .lineSpacing(3)
                        .foregroundStyle(Theme.text)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                        .background(
                            Theme.surface2,
                            in: UnevenRoundedRectangle(
                                topLeadingRadius: 20,
                                bottomLeadingRadius: 20,
                                bottomTrailingRadius: 6,
                                topTrailingRadius: 20,
                                style: .continuous
                            )
                        )
                }

                HStack(spacing: 2) {
                    MessageTimeLabel(at: message.at)
                        .padding(.trailing, 6)
                    MessageActionButton(icon: "doc.on.doc", label: L("Копировать", "Copy")) {
                        store.copyText(message.text)
                    }
                    if !chat.running {
                        MessageActionButton(icon: "pencil", label: L("Изменить сообщение", "Edit message")) {
                            store.editingMessage = EditingMessage(chatKey: chatKey, index: index, uuid: message.uuid, text: message.text, rollback: false)
                        }
                    }
                }
            }
        }
    }
}

/// Своё сообщение в режиме правки: поле на месте пузыря, «Отмена» и «Отправить».
private struct EditMessageBox: View {
    @EnvironmentObject private var store: AppStore

    let files: [String]
    let canRollback: Bool

    @FocusState private var focused: Bool

    private var text: Binding<String> {
        Binding(
            get: { store.editingMessage?.text ?? "" },
            set: { store.editingMessage?.text = $0 }
        )
    }

    private var rollback: Binding<Bool> {
        Binding(
            get: { store.editingMessage?.rollback ?? false },
            set: { store.editingMessage?.rollback = $0 }
        )
    }

    private var canSend: Bool {
        !text.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !files.isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if !files.isEmpty {
                MediaGridView(files: files.map { MediaRef(path: $0, caption: "") })
            }

            TextField(L("Сообщение", "Message"), text: text, axis: .vertical)
                .lineLimit(1...12)
                .font(.system(size: store.textSize.bodySize))
                .foregroundStyle(Theme.text)
                .focused($focused)
                .accessibilityIdentifier("editMessageField")

            if canRollback {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(L("Откатить и файлы", "Also revert files"))
                            .font(.system(size: 13.5, weight: .medium))
                            .foregroundStyle(Theme.text)
                        Text(L("Файлы проекта вернутся к состоянию до этого сообщения", "Project files go back to their state before this message"))
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.text3)
                    }
                    Spacer()
                    CustomToggle(isOn: rollback)
                }
            }

            HStack(spacing: 8) {
                Spacer()
                Button(L("Отмена", "Cancel")) {
                    store.editingMessage = nil
                }
                .buttonStyle(SoftButtonStyle())

                Button(L("Отправить", "Send")) {
                    guard let edit = store.editingMessage else { return }
                    Task {
                        await store.resend(index: edit.index, uuid: edit.uuid, text: edit.text, rollback: edit.rollback && canRollback)
                    }
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(!canSend)
            }
        }
        .padding(14)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
        .onAppear { focused = true }
    }
}

struct PrimaryButtonStyle: ButtonStyle {
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 14, weight: .semibold))
            .foregroundStyle(isEnabled ? Theme.onAccent : Theme.text3)
            .padding(.horizontal, 16)
            .frame(minHeight: 36)
            .background(isEnabled ? Theme.accent : Theme.surface3, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .scaleEffect(configuration.isPressed ? 0.96 : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

struct SoftButtonStyle: ButtonStyle {
    var foreground: Color = Theme.text

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 14, weight: .medium))
            .foregroundStyle(foreground)
            .padding(.horizontal, 14)
            .frame(minHeight: 36)
            .background(Theme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .scaleEffect(configuration.isPressed ? 0.96 : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

struct MessageActionButton: View {
    let icon: String
    let label: String
    let action: () -> Void

    var body: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            Image(systemName: icon)
                .font(.system(size: 13))
                .foregroundStyle(Theme.text3)
                .frame(width: 32, height: 28)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// Время сообщения; долгое нажатие показывает полную дату.
struct MessageTimeLabel: View {
    @Environment(\.appLanguage) private var _lang
    let at: String

    var body: some View {
        let _ = _lang
        Text(DateFormatting.clock(at))
            .font(.system(size: 11.5))
            .foregroundStyle(Theme.text3)
            .monospacedDigit()
            .contextMenu {
                Text(DateFormatting.full(at))
            }
    }
}

// MARK: - Assistant Message

private struct SelectTextRequest: Identifiable {
    let id = UUID()
    let markdown: String
}

private struct IndexedPart: Identifiable {
    let id: Int
    let part: Part
}

struct AssistantMessageView: View {
    @EnvironmentObject private var store: AppStore

    let message: AssistantMsg
    let index: Int
    let chat: RemoteChatDetail
    /// Последнее сообщение переписки: у него живой ход, чипы и карточка вариантов.
    let isLast: Bool

    @State private var workExpanded = false

    private var isLive: Bool { !message.done && chat.running && isLast }

    /// Карточка вариантов показывается, пока пользователь ничего не набрал.
    private var replyCard: RemoteReplyOptions? {
        guard isLast, !chat.running, let card = chat.replyOptions else { return nil }
        let key = "\(chat.folder)::\(chat.id)"
        let draft = store.drafts[key] ?? ""
        let files = store.attachments[key] ?? []
        return draft.isEmpty && files.isEmpty ? card : nil
    }

    private var plan: [PlanItem]? {
        for part in message.parts.reversed() {
            if case let .plan(items) = part, !items.isEmpty { return items }
        }
        return nil
    }

    /// Без планов и пустых размышлений; если показана карточка вариантов, из последнего текста убран её список.
    private var parts: [IndexedPart] {
        var result = message.parts.enumerated().compactMap { offset, part -> IndexedPart? in
            switch part {
            case .plan, .unknown: return nil
            case let .thinking(text) where text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty: return nil
            default: return IndexedPart(id: offset, part: part)
            }
        }
        if let card = replyCard,
           let position = result.lastIndex(where: { item in
               if case let .text(text) = item.part { return !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
               return false
           }),
           case let .text(text) = result[position].part {
            let cut = text.trimmingCharacters(in: .whitespacesAndNewlines)
                .components(separatedBy: "\n")
                .prefix(card.keepLines)
                .joined(separator: "\n")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if cut.isEmpty {
                result.remove(at: position)
            } else {
                result[position] = IndexedPart(id: result[position].id, part: .text(cut))
            }
        }
        return result
    }

    var body: some View {
        let all = parts
        // После ответа ход работы сворачивается, виден итоговый текст.
        let split: Int = {
            if isLive { return 0 }
            let last = all.lastIndex { item in
                switch item.part {
                case .text, .asked: return false
                default: return true
                }
            }
            return last.map { $0 + 1 } ?? 0
        }()
        let before = Array(all[..<split])
        let work = before.filter { if case .asked = $0.part { return false } else { return true } }
        let askedInWork = before.filter { if case .asked = $0.part { return true } else { return false } }
        let final = Array(all[split...])

        VStack(alignment: .leading, spacing: 10) {
            header

            if !work.isEmpty {
                workLog(work)
            }
            partsView(askedInWork)
            partsView(final)

            if !isLive {
                let sent = sentFiles(work)
                if !sent.isEmpty {
                    MediaGridView(files: sent)
                }
            }

            if isLive {
                HStack(spacing: 8) {
                    SpinningRing(color: Theme.accent, size: 14, lineWidth: 2)
                    ShimmerText(
                        text: message.parts.isEmpty ? L("Думает…", "Thinking…") : L("Работает…", "Working…"),
                        font: .system(size: 13.5, weight: .medium)
                    )
                }
                if let plan {
                    PlanCard(items: plan)
                }
            }

            if let error = message.error, !error.isEmpty {
                NoticeBubbleView(text: error)
            }

            if let card = replyCard {
                ReplyOptionsCard(card: card)
            }

            if !isLive {
                if isLast, !chat.replyChips.isEmpty, replyCard == nil {
                    ReplyChipsRow(chips: chat.replyChips)
                }
                actions
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var accountLabel: String {
        let block = store.snapshot?.limits.first { $0.provider == message.provider }
        return block?.accounts.first { $0.id == message.account }?.label ?? message.account
    }

    private var header: some View {
        HStack(spacing: 7) {
            ProviderIconView(provider: message.provider, size: 20, cornerRadius: 6)
            Text(headline)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(Theme.text2)
                .lineLimit(1)
        }
        .accessibilityElement(children: .combine)
        .contextMenu {
            if !accountLabel.isEmpty {
                Text("\(L("Аккаунт", "Account")): \(accountLabel)")
            }
        }
    }

    private var headline: String {
        var text = "\(message.provider.displayName) · \(message.model)"
        if let effort = message.effort, !effort.isEmpty {
            text += " · \(effort)"
        }
        return text
    }

    private func workLog(_ work: [IndexedPart]) -> some View {
        let tools = work.filter { if case .tool = $0.part { return true } else { return false } }.count
        let notes = work.filter(\.part.isText).count
        var label = L("Ход работы", "Work log")
        if tools > 0 {
            label += " · " + plural(tools, "действие", "действия", "действий", en: ("action", "actions"))
        }
        if notes > 0 {
            label += " · " + plural(notes, "заметка", "заметки", "заметок", en: ("note", "notes"))
        }
        return VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(.easeInOut(duration: 0.2)) { workExpanded.toggle() }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "list.bullet")
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.text3)
                    Text(label)
                        .font(.system(size: 13.5))
                        .foregroundStyle(Theme.text2)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Theme.text3)
                        .rotationEffect(.degrees(workExpanded ? 90 : 0))
                    Spacer(minLength: 0)
                }
                .padding(.vertical, 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("workLog")

            if workExpanded {
                partsView(work)
                    .padding(.leading, 12)
                    .overlay(alignment: .leading) {
                        Rectangle()
                            .fill(Theme.line2)
                            .frame(width: 1.5)
                    }
            }
        }
    }

    @ViewBuilder
    private func partsView(_ list: [IndexedPart]) -> some View {
        ForEach(list) { item in
            switch item.part {
            case let .text(text):
                AssistantTextView(text: text)
            case let .thinking(text):
                ThinkingFoldView(text: text)
            case let .tool(tool):
                ToolRowView(tool: tool)
            case let .asked(question, answer):
                AskedCard(question: question, answer: answer)
            case .plan, .unknown:
                EmptyView()
            }
        }
    }

    /// Картинки и файлы, которые агент прислал пользователю, видны всегда.
    private func sentFiles(_ work: [IndexedPart]) -> [MediaRef] {
        work.flatMap { item -> [MediaRef] in
            if case let .tool(tool) = item.part, tool.isSendTool {
                return tool.files.map { MediaRef(path: $0, caption: "") }
            }
            return []
        }
    }

    /// Итоговый текст ответа (после последнего действия), а если его нет — весь текст.
    private var answerText: String {
        func texts(_ list: ArraySlice<Part>) -> String {
            list.compactMap { part -> String? in
                if case let .text(text) = part {
                    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
                    return trimmed.isEmpty ? nil : trimmed
                }
                return nil
            }.joined(separator: "\n\n")
        }
        let start = message.parts.lastIndex { !$0.isText }.map { $0 + 1 } ?? 0
        let final = texts(message.parts[start...])
        return final.isEmpty ? texts(message.parts[...]) : final
    }

    private var actions: some View {
        HStack(spacing: 2) {
            MessageActionButton(icon: "doc.on.doc", label: L("Копировать", "Copy")) {
                store.copyText(answerText)
            }
            if isLast && !chat.running {
                MessageActionButton(icon: "arrow.uturn.backward", label: L("Повторить", "Retry")) {
                    Task { await store.retry(assistantIndex: index) }
                }
            }
            MessageTimeLabel(at: message.at)
                .padding(.leading, 6)
        }
    }
}

private struct AssistantTextView: View {
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(MediaSplit.split(text).enumerated()), id: \.offset) { _, segment in
                switch segment {
                case let .markdown(markdown):
                    MarkdownContentView(markdown: markdown)
                case let .files(files):
                    MediaGridView(files: files)
                }
            }
        }
    }
}

// MARK: - Thinking

private struct ThinkingFoldView: View {
    @Environment(\.appLanguage) private var _lang
    let text: String

    @State private var isExpanded = false

    var body: some View {
        let _ = _lang
        VStack(alignment: .leading, spacing: 4) {
            Button {
                withAnimation(.easeInOut(duration: 0.2)) { isExpanded.toggle() }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "lightbulb")
                        .font(.system(size: 13))
                    Text(L("Размышления", "Thinking"))
                        .font(.system(size: 13.5))
                    Image(systemName: "chevron.right")
                        .font(.system(size: 11, weight: .semibold))
                        .rotationEffect(.degrees(isExpanded ? 90 : 0))
                    Spacer(minLength: 0)
                }
                .foregroundStyle(Theme.text3)
                .padding(.vertical, 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                Text(text.trimmingCharacters(in: .whitespacesAndNewlines))
                    .font(.system(size: 13.5))
                    .lineSpacing(3.5)
                    .foregroundStyle(Theme.text3)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 12)
                    .overlay(alignment: .leading) {
                        Rectangle()
                            .fill(Theme.line2)
                            .frame(width: 1.5)
                    }
            }
        }
    }
}

// MARK: - Tool Row

private struct ToolRowView: View {
    @Environment(\.appLanguage) private var _lang
    let tool: ToolPart

    @State private var isExpanded = false

    private var expandable: Bool {
        !tool.output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !tool.files.isEmpty
    }

    private var icon: String {
        let t = tool.title.lowercased()
        func has(_ words: [String]) -> Bool { words.contains { t.contains($0) } }
        if has(["bash", "команд", "shell", "run"]) { return "terminal" }
        if has(["edit", "write", "правк", "patch"]) { return "pencil" }
        if has(["read", "view"]) { return "doc.text" }
        if has(["grep", "glob", "search", "поиск"]) { return "magnifyingglass" }
        if has(["web", "fetch"]) { return "globe" }
        return "wrench.and.screwdriver"
    }

    private func oneLine(_ text: String) -> String {
        text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    var body: some View {
        let _ = _lang
        let title = tool.title.isEmpty ? L("Действие", "Action") : oneLine(tool.title)
        let detail = oneLine(tool.detail)

        VStack(alignment: .leading, spacing: 8) {
            Button {
                if expandable {
                    withAnimation(.easeInOut(duration: 0.16)) { isExpanded.toggle() }
                }
            } label: {
                HStack(spacing: 9) {
                    Image(systemName: icon)
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.text2)
                        .frame(width: 16)

                    Text(title)
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                        .layoutPriority(1)

                    if !detail.isEmpty && detail != title {
                        Text(detail)
                            .font(.system(size: 12, design: .monospaced))
                            .foregroundStyle(Theme.text3)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }

                    Spacer(minLength: 4)

                    statusIcon
                        .frame(width: 16, height: 16)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                if !tool.files.isEmpty {
                    MediaGridView(files: tool.files.map { MediaRef(path: $0, caption: "") })
                }
                if !tool.output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Text(tool.output.components(separatedBy: "\n").prefix(30).joined(separator: "\n"))
                        .font(.system(size: 11.8, design: .monospaced))
                        .foregroundStyle(Theme.text2)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(9)
                        .background(Theme.code, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                }
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
    }

    @ViewBuilder
    private var statusIcon: some View {
        switch tool.status {
        case .running:
            SpinningRing(color: Theme.text2, size: 13, lineWidth: 1.8)
        case .ok:
            Image(systemName: "checkmark")
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(Theme.ok)
                .accessibilityLabel(L("Готово", "Done"))
        case .failed:
            Image(systemName: "xmark")
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(Theme.bad)
                .accessibilityLabel(L("Не удалось", "Failed"))
        }
    }
}

// MARK: - Asked (answered question)

struct AskedCard: View {
    @Environment(\.appLanguage) private var _lang
    let question: String
    let answer: String

    private var shownAnswer: String {
        // «2. Вариант» показываем без номера, как на ПК.
        guard let range = answer.range(of: "^\\s*\\d{1,2}[.)]\\s+", options: .regularExpression) else { return answer }
        return String(answer[range.upperBound...])
    }

    var body: some View {
        let _ = _lang
        VStack(alignment: .leading, spacing: 8) {
            Text(question)
                .font(.system(size: 14))
                .foregroundStyle(Theme.text2)
                .fixedSize(horizontal: false, vertical: true)

            if answer.isEmpty {
                Text(L("Ответ в чате", "Replied in chat"))
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.text3)
            } else {
                HStack(spacing: 10) {
                    Text(shownAnswer)
                        .font(.system(size: 15))
                        .foregroundStyle(Theme.text)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Image(systemName: "checkmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Theme.text2)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(Theme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.surface.opacity(0.6), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Theme.line, lineWidth: 0.5)
        )
    }
}

// MARK: - Plan Card (Matches Web Prototype .card.plan)

struct PlanCard: View {
    @Environment(\.appLanguage) private var _lang
    let items: [PlanItem]

    private var doneCount: Int {
        items.filter { $0.status == .done }.count
    }

    private var progress: CGFloat {
        guard !items.isEmpty else { return 0 }
        return CGFloat(doneCount) / CGFloat(items.count)
    }

    var body: some View {
        let _ = _lang
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 9) {
                Image(systemName: "list.bullet")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.info)
                    .frame(width: 26, height: 26)
                    .background(Theme.info.opacity(0.18), in: RoundedRectangle(cornerRadius: 9, style: .continuous))

                Text(L("План", "Plan"))
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundStyle(Theme.text)

                Spacer()

                Text("\(doneCount)/\(items.count)")
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Theme.text3)
                    .monospacedDigit()
            }

            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    Capsule()
                        .fill(Theme.surface3)
                    Capsule()
                        .fill(Theme.ok)
                        .frame(width: max(0, geo.size.width * progress))
                        .animation(.easeOut(duration: 0.45), value: progress)
                }
            }
            .frame(height: 4)

            VStack(alignment: .leading, spacing: 7) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(alignment: .top, spacing: 10) {
                        planIndicator(for: item.status)
                            .padding(.top, 2)

                        Text(item.text)
                            .font(.system(size: 14))
                            .foregroundStyle(item.status == .done ? Theme.text3 : Theme.text)
                            .strikethrough(item.status == .done, color: Theme.line2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
    }

    @ViewBuilder
    private func planIndicator(for status: PlanStatus) -> some View {
        switch status {
        case .pending:
            Circle()
                .stroke(Theme.text3, lineWidth: 1.7)
                .frame(width: 18, height: 18)
        case .inProgress:
            SpinningRing(color: Theme.warn, size: 18, lineWidth: 1.8)
        case .done:
            ZStack {
                Circle()
                    .fill(Theme.ok)
                    .frame(width: 18, height: 18)
                Image(systemName: "checkmark")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(Color(hex: 0x0D1F14))
            }
        }
    }
}

// MARK: - Dividers & Notices

struct DayDividerView: View {
    let title: String

    var body: some View {
        Text(title)
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.text3)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 2)
    }
}

/// «⇄ было → стало» при смене аккаунта, агента или модели.
struct SwitchDividerView: View {
    @Environment(\.appLanguage) private var _lang
    let from: String
    let to: String
    let handoff: Bool
    let at: String

    var body: some View {
        let _ = _lang
        VStack(spacing: 2) {
            HStack(spacing: 6) {
                Image(systemName: "arrow.left.arrow.right")
                    .font(.system(size: 11))
                Text("\(from)  →  \(to)")
                    .font(.system(size: 12.5))
                    .multilineTextAlignment(.center)
            }
            .foregroundStyle(Theme.text2)

            Text(handoff ? L("история передана", "history handed off") + " · " + DateFormatting.clock(at) : DateFormatting.clock(at))
                .font(.system(size: 11))
                .foregroundStyle(Theme.text3)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Theme.line, lineWidth: 0.5)
        )
        .frame(maxWidth: .infinity)
    }
}

struct NoticeBubbleView: View {
    let text: String

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: 14))
                .foregroundStyle(Theme.bad)
                .padding(.top, 1)

            Text(text)
                .font(.system(size: 13.5))
                .lineSpacing(2)
                .foregroundStyle(Theme.bad)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 13)
        .padding(.vertical, 11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.bad.opacity(0.11), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .stroke(Theme.bad.opacity(0.35), lineWidth: 0.5)
        )
    }
}

// MARK: - Visual Helpers (Shimmer, Spinning Ring)

struct ShimmerText: View {
    let text: String
    let font: Font

    @State private var phase: CGFloat = -0.8

    var body: some View {
        Text(text)
            .font(font)
            .foregroundStyle(Theme.text2)
            .overlay {
                LinearGradient(
                    colors: [Theme.text3.opacity(0.2), Theme.text, Theme.text3.opacity(0.2)],
                    startPoint: UnitPoint(x: phase, y: 0.5),
                    endPoint: UnitPoint(x: phase + 0.8, y: 0.5)
                )
                .mask(Text(text).font(font))
            }
            .onAppear {
                withAnimation(.linear(duration: 1.5).repeatForever(autoreverses: false)) {
                    phase = 1.2
                }
            }
    }
}

struct SpinningRing: View {
    let color: Color
    var size: CGFloat = 14
    var lineWidth: CGFloat = 2

    @State private var angle: Double = 0

    var body: some View {
        ZStack {
            Circle()
                .stroke(Theme.surface3, lineWidth: lineWidth)
            Circle()
                .trim(from: 0, to: 0.28)
                .stroke(color, style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(angle))
        }
        .frame(width: size, height: size)
        .onAppear {
            withAnimation(.linear(duration: 0.8).repeatForever(autoreverses: false)) {
                angle = 360
            }
        }
    }
}
