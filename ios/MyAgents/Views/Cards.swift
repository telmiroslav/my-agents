import SwiftUI
import UIKit

// MARK: - Approval

/// Карточка разрешения, как на ПК: вопрос по-человечески, пояснение, команда и кнопки.
/// «Добавить заметку» — это отказ с пояснением агенту.
struct ApprovalCard: View {
    @EnvironmentObject private var store: AppStore

    let approval: RemoteApproval
    let who: String

    @State private var noteOpen = false
    @State private var note = ""
    @FocusState private var noteFocused: Bool

    private static let commandTools: Set<String> = ["Bash", "BashOutput", "PowerShell", "Команда", "Command", "Выполнить команду", "Run command"]

    private var allow: RemoteApprovalOption? { approval.options.first { $0.kind == .allow } }
    private var deny: RemoteApprovalOption? { approval.options.first { $0.kind == .deny } }
    private var others: [RemoteApprovalOption] {
        approval.options.filter { $0.id != allow?.id && $0.id != deny?.id }
    }

    /// Длинный или многострочный заголовок уезжает в тело карточки, как на ПК.
    private var display: (title: String, body: String) {
        let title = approval.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let detail = approval.detail.trimmingCharacters(in: .whitespacesAndNewlines)
        if title.contains("\n") || title.count > 80 {
            let first = title.components(separatedBy: "\n")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .first { !$0.isEmpty } ?? title
            let short = first.count > 72 ? String(first.prefix(72)) + "…" : first
            let longerTitle = !detail.contains("\n") && title.contains("\n") && title.count > detail.count
            return (short, detail.isEmpty || longerTitle ? title : detail)
        }
        return (title, detail == title ? "" : detail)
    }

    private func headline(_ tool: String) -> String {
        let what: String?
        switch tool {
        case "Bash", "BashOutput", "PowerShell", "Команда", "Command", "Выполнить команду", "Run command":
            what = L("выполнить эту команду", "run this command")
        case "Edit", "MultiEdit", "Write", "NotebookEdit":
            what = L("изменить этот файл", "edit this file")
        case "Правка файлов", "File changes", "Edit files":
            what = L("изменить файлы", "edit files")
        case "Дополнительные права", "Additional permissions":
            what = L("получить дополнительные права", "get extra permissions")
        case "Read", "NotebookRead":
            what = L("прочитать этот файл", "read this file")
        case "WebFetch":
            what = L("открыть этот адрес", "fetch this page")
        case "WebSearch":
            what = L("поискать в интернете", "search the web")
        default:
            what = nil
        }
        if let what {
            return "\(L("Разрешить", "Allow")) \(who) \(what)?"
        }
        return "\(who): \(tool)"
    }

    var body: some View {
        let shown = display
        let isCommand = Self.commandTools.contains(approval.title.trimmingCharacters(in: .whitespacesAndNewlines))

        VStack(alignment: .leading, spacing: 0) {
            Text(headline(shown.title))
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.vertical, 12)

            Rectangle().fill(Theme.line).frame(height: 0.5)

            VStack(alignment: .leading, spacing: 10) {
                if !approval.description.isEmpty {
                    Text(approval.description)
                        .font(.system(size: 13.5))
                        .foregroundStyle(Theme.text2)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if !shown.body.isEmpty {
                    let text = isCommand ? "$ \(shown.body)" : shown.body
                    let box = Text(text)
                        .font(.system(size: 12.5, design: .monospaced))
                        .foregroundStyle(Color.adaptive(dark: 0xA8D89C, light: 0x2F6B23))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(10)
                    ViewThatFits(in: .vertical) {
                        box
                        ScrollView { box }
                    }
                    .frame(maxHeight: 160)
                    .background(Theme.code, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .stroke(Theme.line, lineWidth: 0.5)
                    )
                }

                if noteOpen {
                    noteEditor
                } else {
                    buttons
                }
            }
            .padding(14)
        }
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
    }

    private var buttons: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                if let deny {
                    optionButton(deny, primary: false)
                }
                if let allow {
                    optionButton(allow, primary: true)
                }
            }
            ForEach(others) { option in
                optionButton(option, primary: false)
            }
            if deny != nil {
                Button {
                    noteOpen = true
                    noteFocused = true
                } label: {
                    Text(L("Добавить заметку", "Add note"))
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SoftButtonStyle(foreground: Theme.text2))
            }
        }
    }

    private func optionButton(_ option: RemoteApprovalOption, primary: Bool) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            Task { await store.replyApproval(index: approval.index, optionId: option.id) }
        } label: {
            Text(option.label)
                .font(.system(size: 14.5, weight: .semibold))
                .multilineTextAlignment(.center)
                .foregroundStyle(primary ? Theme.onAccent : Theme.text)
                .frame(maxWidth: .infinity)
                .padding(.horizontal, 8)
                .frame(minHeight: 44)
                .background(primary ? Theme.accent : Theme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
    }

    private var noteEditor: some View {
        VStack(alignment: .trailing, spacing: 8) {
            TextField(L("Что сделать иначе?", "What should it do instead?"), text: $note, axis: .vertical)
                .lineLimit(2...6)
                .font(.system(size: 14.5))
                .foregroundStyle(Theme.text)
                .padding(10)
                .background(Theme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .focused($noteFocused)
                .accessibilityIdentifier("approvalNote")

            HStack(spacing: 8) {
                Button(L("Назад", "Back")) {
                    noteOpen = false
                }
                .buttonStyle(SoftButtonStyle())

                Button(L("Отклонить с заметкой", "Deny with note")) {
                    guard let deny else { return }
                    let text = note.trimmingCharacters(in: .whitespacesAndNewlines)
                    Task { await store.replyApproval(index: approval.index, optionId: deny.id, note: text) }
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(note.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
    }
}

// MARK: - Ask

/// Вопрос агента: варианты, мультивыбор, свой ответ, секретные поля, «Отклонить».
struct AskCard: View {
    @Environment(\.appLanguage) private var _lang
    let ask: RemoteAsk
    let onSubmit: ([[String]]?) -> Void

    @State private var selectedOptions: [Int: Set<String>] = [:]
    @State private var customText: [Int: String] = [:]

    private var isSingleQuickQuestion: Bool {
        ask.questions.count == 1 && !(ask.questions.first?.multi ?? false)
    }

    var body: some View {
        let _ = _lang
        VStack(alignment: .leading, spacing: 11) {
            Text(ask.title.isEmpty ? L("Вопрос агента", "The agent asks") : ask.title)
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)

            if !ask.detail.isEmpty {
                Text(ask.detail)
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.text2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            ForEach(Array(ask.questions.enumerated()), id: \.offset) { index, question in
                questionBlock(index: index, question: question)
            }

            footer
        }
        .padding(14)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
    }

    private var footer: some View {
        HStack(spacing: 8) {
            Spacer()
            Button(L("Отклонить", "Decline")) {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onSubmit(nil)
            }
            .buttonStyle(SoftButtonStyle())

            if ask.questions.isEmpty {
                Button(L("Разрешить", "Allow")) {
                    onSubmit([])
                }
                .buttonStyle(PrimaryButtonStyle())
            } else if !isSingleQuickQuestion {
                Button(L("Отправить ответ", "Send answer")) {
                    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                    onSubmit(buildAnswers())
                }
                .buttonStyle(PrimaryButtonStyle())
                .disabled(buildAnswers().allSatisfy(\.isEmpty))
            }
        }
    }

    @ViewBuilder
    private func questionBlock(index: Int, question: RemoteAskQuestion) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if !question.header.isEmpty {
                Text(question.header.uppercased())
                    .font(.system(size: 11.5, weight: .semibold))
                    .tracking(0.5)
                    .foregroundStyle(Theme.text3)
            }

            Text(question.question)
                .font(.system(size: 15))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)

            ForEach(Array(question.options.enumerated()), id: \.offset) { position, option in
                let selected = selectedOptions[index]?.contains(option.label) ?? false
                ChoiceRow(badge: "\(position + 1)", title: option.label, note: option.description, selected: selected) {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    if isSingleQuickQuestion {
                        onSubmit([[option.label]])
                    } else {
                        toggle(index: index, label: option.label, multi: question.multi)
                    }
                }
            }

            if question.other || question.options.isEmpty {
                customField(index: index, question: question)
            }
        }
    }

    private func customField(index: Int, question: RemoteAskQuestion) -> some View {
        let binding = Binding<String>(
            get: { customText[index] ?? "" },
            set: { customText[index] = $0 }
        )
        let value = (customText[index] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let prompt = question.options.isEmpty ? L("Ответ…", "Answer…") : L("Другое…", "Other…")

        return HStack(spacing: 8) {
            Group {
                if question.secret {
                    SecureField(prompt, text: binding)
                } else {
                    TextField(prompt, text: binding)
                }
            }
            .font(.system(size: 14))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 13)
            .frame(height: 42)
            .background(Theme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .submitLabel(.send)
            .onSubmit {
                if isSingleQuickQuestion && !value.isEmpty { onSubmit([[value]]) }
            }

            if isSingleQuickQuestion {
                Button {
                    if !value.isEmpty { onSubmit([[value]]) }
                } label: {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 15, weight: .bold))
                        .foregroundStyle(value.isEmpty ? Theme.text3 : Theme.onAccent)
                        .frame(width: 42, height: 42)
                        .background(value.isEmpty ? Theme.surface3 : Theme.accent, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(value.isEmpty)
                .accessibilityLabel(L("Отправить ответ", "Send answer"))
            }
        }
    }

    private func toggle(index: Int, label: String, multi: Bool) {
        var set = selectedOptions[index] ?? []
        if multi {
            if set.contains(label) { set.remove(label) } else { set.insert(label) }
        } else {
            set = set.contains(label) ? [] : [label]
        }
        selectedOptions[index] = set
    }

    private func buildAnswers() -> [[String]] {
        ask.questions.enumerated().map { index, question in
            let chosen = selectedOptions[index] ?? []
            var answer = question.options.map(\.label).filter { chosen.contains($0) }
            let extra = (customText[index] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !extra.isEmpty { answer.append(extra) }
            return answer
        }
    }
}

/// Строка варианта: значок, заголовок, пояснение, шеврон или галочка.
struct ChoiceRow: View {
    let badge: String
    let title: String
    let note: String
    var selected = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Text(badge)
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(selected ? Theme.onAccent : Theme.text2)
                    .frame(width: 22, height: 22)
                    .background(selected ? Theme.accent : Theme.surface3, in: RoundedRectangle(cornerRadius: 6, style: .continuous))

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.system(size: 14.5, weight: .medium))
                        .foregroundStyle(Theme.text)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    if !note.isEmpty {
                        Text(note)
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.text3)
                            .multilineTextAlignment(.leading)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                Spacer(minLength: 4)

                Image(systemName: selected ? "checkmark" : "chevron.right")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(selected ? Theme.text : Theme.text3)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(Theme.surface2, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Quick replies

/// Чипы быстрых ответов под последним сообщением — как на ПК: прозрачная рамка,
/// первый вариант светлой акцентной кнопкой, второй серой, справа крестик «Скрыть».
/// Короткие варианты встают в одну строку; если не помещаются — ровным стеком на всю ширину.
struct ReplyChipsRow: View {
    @EnvironmentObject private var store: AppStore
    let chips: [String]
    @State private var dismissed = false

    var body: some View {
        if !dismissed {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .center, spacing: 8) {
                    ForEach(Array(chips.enumerated()), id: \.offset) { index, chip in
                        chipButton(chip, primary: index == 0, fullWidth: false)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    Spacer(minLength: 4)
                    dismissButton(height: 36)
                }

                HStack(alignment: .top, spacing: 6) {
                    VStack(spacing: 8) {
                        ForEach(Array(chips.enumerated()), id: \.offset) { index, chip in
                            chipButton(chip, primary: index == 0, fullWidth: true)
                        }
                    }
                    .frame(maxWidth: .infinity)

                    dismissButton(height: 40)
                }
            }
            .padding(.leading, 8)
            .padding(.trailing, 6)
            .padding(.vertical, 8)
            .overlay(
                RoundedRectangle(cornerRadius: 16, style: .continuous)
                    .stroke(Theme.line2.opacity(0.85), lineWidth: 1)
            )
            .onChange(of: chips) { _, _ in
                dismissed = false
            }
        }
    }

    private func chipButton(_ chip: String, primary: Bool, fullWidth: Bool) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            Task { await store.sendMessage(text: chip, keepingDraft: true) }
        } label: {
            Text(chip)
                .font(.system(size: 14, weight: primary ? .semibold : .medium))
                .foregroundStyle(primary ? Theme.onAccent : Theme.text)
                .multilineTextAlignment(.center)
                .lineSpacing(2)
                .fixedSize(horizontal: !fullWidth, vertical: true)
                .padding(.horizontal, 14)
                .padding(.vertical, fullWidth ? 10 : 8)
                .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: fullWidth ? 40 : 36)
                .background(
                    primary ? Theme.accent : Theme.surface3,
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
                .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(ReplyChipButtonStyle())
    }

    private func dismissButton(height: CGFloat) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            withAnimation(.easeOut(duration: 0.16)) {
                dismissed = true
            }
        } label: {
            Image(systemName: "xmark")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.text3)
                .frame(width: 28, height: height)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L("Скрыть", "Dismiss"))
    }
}

private struct ReplyChipButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}

/// Варианты A/B/… из списка в тексте ответа и «Другое…».
struct ReplyOptionsCard: View {
    @EnvironmentObject private var store: AppStore
    let card: RemoteReplyOptions

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !card.question.isEmpty {
                Text(card.question)
                    .font(.system(size: 14.5))
                    .foregroundStyle(Theme.text2)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 4)
            }

            ForEach(Array(card.options.enumerated()), id: \.offset) { index, option in
                ChoiceRow(badge: letter(index), title: option.value, note: option.note) {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    Task { await store.sendMessage(text: option.value, keepingDraft: true) }
                }
            }

            Button {
                store.composerFocusRequest += 1
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "pencil")
                        .font(.system(size: 12))
                        .frame(width: 22, height: 22)
                    Text(L("Другое…", "Other…"))
                        .font(.system(size: 14.5))
                    Spacer()
                }
                .foregroundStyle(Theme.text3)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .padding(8)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
    }

    private func letter(_ index: Int) -> String {
        let letters = Array("ABCDEFGH")
        return index < letters.count ? String(letters[index]) : "\(index + 1)"
    }
}

/// Расставляет элементы в строки с переносом.
struct FlowLayout: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        let frames = arrange(subviews, width: width)
        let height = frames.map(\.maxY).max() ?? 0
        let used = frames.map(\.maxX).max() ?? 0
        return CGSize(width: proposal.width ?? used, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (subview, frame) in zip(subviews, arrange(subviews, width: bounds.width)) {
            subview.place(
                at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                proposal: ProposedViewSize(frame.size)
            )
        }
    }

    private func arrange(_ subviews: Subviews, width: CGFloat) -> [CGRect] {
        var x: CGFloat = 0
        var y: CGFloat = 0
        var line: CGFloat = 0
        return subviews.map { subview in
            var size = subview.sizeThatFits(.unspecified)
            if size.width > width {
                size = subview.sizeThatFits(ProposedViewSize(width: width, height: nil))
            }
            if x > 0 && x + size.width > width {
                x = 0
                y += line + spacing
                line = 0
            }
            let frame = CGRect(x: x, y: y, width: size.width, height: size.height)
            x += size.width + spacing
            line = max(line, size.height)
            return frame
        }
    }
}

// MARK: - Queue

struct QueuedMessageView: View {
    @EnvironmentObject private var store: AppStore

    let item: RemoteQueuedMsg
    let position: Int
    let count: Int
    let running: Bool
    let canSteer: Bool
    let interrupting: Bool

    private var sendingNow: Bool { position == 0 && interrupting && running }

    var body: some View {
        HStack {
            Spacer(minLength: 40)

            VStack(alignment: .trailing, spacing: 4) {
                VStack(alignment: .leading, spacing: 6) {
                    status

                    if !item.files.isEmpty {
                        MediaGridView(files: item.files.map { MediaRef(path: $0, caption: "") })
                    }

                    if !item.text.isEmpty {
                        Text(item.text)
                            .font(.system(size: 14.5))
                            .foregroundStyle(Theme.text)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(.horizontal, 13)
                .padding(.vertical, 10)
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 16, style: .continuous)
                        .stroke(sendingNow ? Theme.accent.opacity(0.5) : Theme.line2, lineWidth: 0.5)
                )

                HStack(spacing: 6) {
                    if !sendingNow {
                        Button {
                            Task { await store.sendQueuedNow(index: position, messageId: item.id) }
                        } label: {
                            HStack(spacing: 4) {
                                Image(systemName: "bolt.fill")
                                    .font(.system(size: 10))
                                Text(sendLabel)
                                    .font(.system(size: 12, weight: .medium))
                            }
                            .foregroundStyle(Theme.text)
                            .padding(.horizontal, 10)
                            .frame(height: 28)
                            .background(Theme.surface2, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                        .buttonStyle(.plain)
                    }
                    MessageActionButton(icon: "pencil", label: L("Вернуть в поле ввода", "Move back to input")) {
                        Task { await store.editQueued(index: position, messageId: item.id) }
                    }
                    MessageActionButton(icon: "xmark", label: L("Убрать из очереди", "Remove from queue")) {
                        Task { await store.cancelQueued(index: position, messageId: item.id) }
                    }
                }
            }
        }
    }

    private var sendLabel: String {
        if !running { return L("Отправить", "Send") }
        return canSteer ? L("Дослать на лету", "Steer now") : L("Отправить сейчас", "Send now")
    }

    @ViewBuilder
    private var status: some View {
        HStack(spacing: 6) {
            if sendingNow {
                SpinningRing(color: Theme.accent, size: 11, lineWidth: 1.6)
                Text(L("Прерываю шаг и отправляю…", "Interrupting step to send…"))
                    .foregroundStyle(Theme.text2)
            } else if running {
                Image(systemName: "clock")
                    .foregroundStyle(Theme.text2)
                Text(L("В очереди", "Queued") + (count > 1 ? " · #\(position + 1)" : ""))
                    .foregroundStyle(Theme.text2)
            } else {
                Image(systemName: "exclamationmark.triangle")
                    .foregroundStyle(Theme.warn)
                Text(L("В очереди (приостановлено)", "Queued (paused)"))
                    .foregroundStyle(Theme.warn)
            }
        }
        .font(.system(size: 11.5, weight: .medium))
    }
}
