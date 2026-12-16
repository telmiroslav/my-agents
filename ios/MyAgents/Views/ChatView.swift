import SwiftUI
import UIKit

struct ChatView: View {
    @EnvironmentObject private var store: AppStore

    let showSidebarButton: Bool
    let onToggleSidebar: () -> Void

    @State private var isNearBottom = true
    @State private var scrollTrigger = 0
    @State private var visibleCount = Self.pageSize
    @State private var lastStreamScroll: Date = .distantPast

    private static let pageSize = 40

    private var chat: RemoteChatDetail? {
        store.activeChat
    }

    var body: some View {
        ZStack(alignment: .bottom) {
            Theme.bg.ignoresSafeArea()

            VStack(spacing: 0) {
                topBar

                ZStack(alignment: .bottomTrailing) {
                    if let chat {
                        chatFeed(chat)
                    } else if store.selectedChatRef != nil && store.isLoadingChat {
                        VStack(spacing: 12) {
                            Spacer()
                            ProgressView()
                                .tint(Theme.text2)
                            Text(L("Загрузка чата…", "Loading the chat…"))
                                .font(.system(size: 14))
                                .foregroundStyle(Theme.text3)
                            Spacer()
                        }
                        .frame(maxWidth: .infinity)
                    } else {
                        NewChatView()
                    }

                    if let chat, !isNearBottom {
                        scrollDownButton(running: chat.running)
                    }
                }
                .animation(.easeOut(duration: 0.18), value: isNearBottom)

                ComposerView(
                    isRunning: chat?.running ?? false,
                    canSteer: chat?.canSteer ?? false
                )
            }
        }
    }

    private func scrollDownButton(running: Bool) -> some View {
        Button {
            scrollTrigger += 1
        } label: {
            Group {
                if running {
                    RunningDots()
                } else {
                    Image(systemName: "arrow.down")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(Theme.text)
                }
            }
            .frame(width: 38, height: 38)
            .background(Theme.surface2, in: Circle())
            .overlay(
                Circle()
                    .stroke(Theme.line2, lineWidth: 0.5)
            )
            .shadow(color: Color.black.opacity(0.35), radius: 12, y: 4)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L("Вниз", "Scroll down"))
        .padding(.trailing, 16)
        .padding(.bottom, 12)
        .transition(.scale(scale: 0.75).combined(with: .opacity))
    }

    // MARK: - Glassy Top Bar

    private var meta: RemoteChatMeta? {
        guard let chat, let snap = store.snapshot else { return nil }
        return store.findChatMeta(byId: chat.id, in: snap)
    }

    private var topBar: some View {
        HStack(spacing: 4) {
            if showSidebarButton {
                Button(action: {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    onToggleSidebar()
                }) {
                    ZStack(alignment: .topTrailing) {
                        HamburgerIcon(color: Theme.text, size: 22)
                            .frame(width: 42, height: 42)
                            .contentShape(Circle())

                        if store.hasOtherPendingChats {
                            Circle()
                                .fill(Theme.warn)
                                .frame(width: 9, height: 9)
                                .overlay(
                                    Circle()
                                        .stroke(Theme.bg, lineWidth: 2)
                                )
                                .offset(x: -7, y: 8)
                        }
                    }
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L("Список чатов", "Chat list"))
            } else {
                Spacer().frame(width: 42)
            }

            Button {
                if let chat {
                    let target = meta ?? makeFallbackMeta(from: chat)
                    withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                        store.activeSheet = .chatMenu(target)
                    }
                } else {
                    store.showToast(L("Новый чат — ещё не сохранён", "New chat — not saved yet"), systemImage: "info.circle")
                }
            } label: {
                VStack(spacing: 2) {
                    title

                    HStack(spacing: 5) {
                        Text(subtitleFolderText)
                            .font(.system(size: 11.5))
                            .foregroundStyle(Theme.text3)
                            .lineLimit(1)

                        if let chat, let ctx = contextPercent(chat.context) {
                            Text("·")
                                .font(.system(size: 11.5))
                                .foregroundStyle(Theme.text3)

                            ContextRingView(percent: ctx)

                            Text("\(ctx)%")
                                .font(.system(size: 11.5))
                                .foregroundStyle(ctx >= 80 ? Theme.warn : Theme.text3)
                                .monospacedDigit()
                        }

                        if store.wsState == .reconnecting || store.wsState == .connecting {
                            Text(L("· Сеть…", "· Connecting…"))
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(Theme.warn)
                        }
                    }
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 4)
                .padding(.horizontal, 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                store.startNewChat()
            } label: {
                Image(systemName: "square.and.pencil")
                    .font(.system(size: 18, weight: .medium))
                    .foregroundStyle(Theme.text)
                    .frame(width: 42, height: 42)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L("Новый чат", "New chat"))
        }
        .padding(.horizontal, 8)
        .padding(.top, 6)
        .padding(.bottom, 8)
        .frame(minHeight: 54)
        .background(Theme.bg.opacity(0.96))
        .overlay(alignment: .bottom) {
            Rectangle()
                .fill(Theme.line)
                .frame(height: 0.5)
        }
    }

    @ViewBuilder
    private var title: some View {
        if meta?.titling == true {
            ShimmerText(text: L("Придумываю название…", "Naming the chat…"), font: .system(size: 16, weight: .semibold))
        } else {
            let text = chat?.title ?? ""
            Text(text.isEmpty ? L("Новый чат", "New chat") : text)
                .font(.system(size: 16, weight: .semibold))
                .tracking(-0.2)
                .foregroundStyle(Theme.text)
                .lineLimit(1)
                .accessibilityIdentifier("chatTitle")
        }
    }

    private var subtitleFolderText: String {
        if let chat {
            return store.folderDisplayName(for: chat.folder)
        }
        if let nodeId = store.newChatFolderNodeId, let node = store.node(id: nodeId) {
            return node.name
        }
        return L("без папки", "no folder")
    }

    private func makeFallbackMeta(from chat: RemoteChatDetail) -> RemoteChatMeta {
        RemoteChatMeta(
            id: chat.id,
            folder: chat.folder,
            title: chat.title,
            updatedAt: "",
            provider: chat.provider,
            running: chat.running,
            pendingApprovals: chat.approvals.count,
            pendingAsks: chat.asks.count
        )
    }

    // MARK: - Feed

    /// Индексы сообщений, перед которыми начинается новый день.
    private func dayStarts(_ messages: [Msg], from: Int) -> [Int: String] {
        var result: [Int: String] = [:]
        var previous: DateComponents?
        for index in from..<messages.count {
            guard let date = DateFormatting.parse(messages[index].at) else { continue }
            let day = Calendar.current.dateComponents([.year, .month, .day], from: date)
            if day != previous {
                result[index] = DateFormatting.dayLabel(date)
                previous = day
            }
        }
        return result
    }

    private func chatFeed(_ chat: RemoteChatDetail) -> some View {
        let from = max(0, chat.messages.count - visibleCount)
        let days = dayStarts(chat.messages, from: from)

        return ScrollViewReader { proxy in
            ScrollView {
                // LazyVStack без defaultScrollAnchor(.bottom): рисует только видимые сообщения (120 FPS)
                // и не уводит ленту в пустоту при открытии клавиатуры.
                LazyVStack(alignment: .leading, spacing: 14) {
                    if from > 0 {
                        Button {
                            visibleCount += Self.pageSize
                        } label: {
                            Text(L("Показать более ранние (\(from))", "Show earlier (\(from))"))
                                .font(.system(size: 13, weight: .medium))
                                .foregroundStyle(Theme.text2)
                                .padding(.horizontal, 14)
                                .frame(height: 34)
                                .background(Theme.surface, in: Capsule())
                                .overlay(Capsule().stroke(Theme.line2, lineWidth: 0.5))
                        }
                        .buttonStyle(.plain)
                        .frame(maxWidth: .infinity)
                    }

                    ForEach(Array(from..<chat.messages.count), id: \.self) { index in
                        VStack(alignment: .leading, spacing: 14) {
                            if let day = days[index] {
                                DayDividerView(title: day)
                            }
                            messageRow(chat.messages[index], index: index, chat: chat)
                        }
                        .id("msg_\(chat.id)_\(index)")
                    }

                    if chat.running && !hasActiveAssistantTail(chat.messages) {
                        HStack(spacing: 8) {
                            SpinningRing(color: Theme.accent, size: 14, lineWidth: 2)
                            ShimmerText(text: L("Думает…", "Thinking…"), font: .system(size: 13.5, weight: .medium))
                        }
                        .padding(.vertical, 4)
                        .transition(.opacity)
                    }

                    ForEach(chat.approvals) { approval in
                        ApprovalCard(approval: approval, who: (chat.provider ?? .claude).displayName)
                            .id("approval_\(chat.id)_\(approval.index)_\(approval.title)_\(approval.detail)")
                            .transition(.opacity.combined(with: .move(edge: .bottom)))
                    }

                    ForEach(chat.asks) { ask in
                        AskCard(ask: ask) { answers in
                            Task { await store.replyAsk(index: ask.index, answers: answers) }
                        }
                        .id("ask_\(chat.id)_\(ask.index)_\(ask.questions.first?.id ?? ask.title)")
                        .transition(.opacity.combined(with: .move(edge: .bottom)))
                    }

                    ForEach(Array(chat.queue.enumerated()), id: \.element.id) { position, item in
                        QueuedMessageView(
                            item: item,
                            position: position,
                            count: chat.queue.count,
                            running: chat.running,
                            canSteer: chat.canSteer,
                            interrupting: chat.interruptForQueue
                        )
                        .transition(.opacity.combined(with: .move(edge: .bottom)))
                    }

                    Color.clear
                        .frame(height: 6)
                        .id("bottom_anchor")
                }
                .padding(.horizontal, 16)
                .padding(.top, 14)
                .padding(.bottom, 20)
                .animation(.easeOut(duration: 0.20), value: chat.queue.map(\.id))
                .animation(.easeOut(duration: 0.20), value: chat.interruptForQueue)
                .animation(.easeOut(duration: 0.20), value: chat.approvals.count)
                .animation(.easeOut(duration: 0.20), value: chat.asks.count)
                .animation(.easeOut(duration: 0.22), value: chat.running)
                .animation(.easeOut(duration: 0.20), value: chat.replyChips.isEmpty)
            }
            .trackNearBottom($isNearBottom)
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(
                TapGesture().onEnded {
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                }
            )
            .environment(\.mediaWillResize) {
                // Спрашиваем до перевёрстки: после неё «низ» уже уедет за край.
                guard isNearBottom else { return }
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                    proxy.scrollTo("bottom_anchor", anchor: .bottom)
                }
            }
            .onChange(of: chat.messages.last) { _, _ in
                if isNearBottom && chat.running {
                    let now = Date()
                    if now.timeIntervalSince(lastStreamScroll) >= 0.16 {
                        lastStreamScroll = now
                        withAnimation(.easeOut(duration: 0.16)) {
                            proxy.scrollTo("bottom_anchor", anchor: .bottom)
                        }
                    }
                }
            }
            .onChange(of: chat.running) { wasRunning, nowRunning in
                if wasRunning && !nowRunning && isNearBottom {
                    scrollToBottom(proxy, animated: true)
                }
            }
            .onChange(of: chat.replyChips.isEmpty) { wasEmpty, nowEmpty in
                if wasEmpty && !nowEmpty && isNearBottom {
                    scrollToBottom(proxy, animated: true)
                }
            }
            .onChange(of: chat.messages.count) { old, new in
                // Своё новое сообщение показываем, даже если читали выше.
                if new > old, case .user? = chat.messages.last {
                    scrollToBottom(proxy, animated: true)
                }
            }
            .onChange(of: chat.queue.count) { old, new in
                if new > old { scrollToBottom(proxy, animated: true) }
            }
            .onChange(of: chat.approvals.count) { old, new in
                if new > old { scrollToBottom(proxy, animated: true) }
            }
            .onChange(of: chat.asks.count) { old, new in
                if new > old { scrollToBottom(proxy, animated: true) }
            }
            .onChange(of: chat.id) { _, _ in
                visibleCount = Self.pageSize
                isNearBottom = true
                scrollToBottom(proxy, animated: false)
            }
            .onChange(of: scrollTrigger) { _, _ in
                isNearBottom = true
                scrollToBottom(proxy, animated: true)
            }
            .onAppear {
                visibleCount = Self.pageSize
                isNearBottom = true
                scrollToBottom(proxy, animated: false)
            }
        }
    }

    @ViewBuilder
    private func messageRow(_ message: Msg, index: Int, chat: RemoteChatDetail) -> some View {
        switch message {
        case let .user(user):
            UserMessageView(message: user, index: index, chat: chat)
        case let .assistant(assistant):
            AssistantMessageView(message: assistant, index: index, chat: chat, isLast: index == chat.messages.count - 1)
        case let .switch(from, to, handoff, at):
            SwitchDividerView(from: from, to: to, handoff: handoff, at: at)
        case let .notice(text, _):
            Text(text)
                .font(.system(size: 12))
                .foregroundStyle(Theme.text3)
                .multilineTextAlignment(.center)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity)
        case .unknown:
            EmptyView()
        }
    }

    private func hasActiveAssistantTail(_ messages: [Msg]) -> Bool {
        if case let .assistant(message)? = messages.last {
            return !message.done
        }
        return false
    }

    private func contextPercent(_ context: [UInt64]?) -> Int? {
        guard let context, context.count >= 2, context[1] > 0 else { return nil }
        let pct = Int((Double(context[0]) / Double(context[1]) * 100.0).rounded())
        return min(100, max(0, pct))
    }

    private func scrollToBottom(_ proxy: ScrollViewProxy, animated: Bool = true) {
        DispatchQueue.main.async {
            if animated {
                withAnimation(.easeOut(duration: 0.22)) {
                    proxy.scrollTo("bottom_anchor", anchor: .bottom)
                }
            } else {
                proxy.scrollTo("bottom_anchor", anchor: .bottom)
            }
        }
    }
}

/// Бегущие точки на кнопке «вниз», пока агент работает.
private struct RunningDots: View {
    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.3)) { context in
            let active = Int(context.date.timeIntervalSinceReferenceDate / 0.3) % 3
            HStack(spacing: 3) {
                ForEach(0..<3, id: \.self) { index in
                    Circle()
                        .fill(index == active ? Theme.text : Theme.text3)
                        .frame(width: 5, height: 5)
                }
            }
        }
    }
}

private struct ContextRingView: View {
    let percent: Int

    var body: some View {
        ZStack {
            Circle()
                .stroke(Theme.surface3, lineWidth: 2.2)
            Circle()
                .trim(from: 0, to: CGFloat(min(100, max(0, percent))) / 100.0)
                .stroke(
                    percent >= 80 ? Theme.warn : Theme.text2,
                    style: StrokeStyle(lineWidth: 2.2, lineCap: .round)
                )
                .rotationEffect(.degrees(-90))
        }
        .frame(width: 12, height: 12)
    }
}

private extension View {
    /// Определяет, находится ли лента внизу с запасом 120 pt, чтобы рост стримящегося текста не дёргал кнопку «вниз».
    @ViewBuilder
    func trackNearBottom(_ isNearBottom: Binding<Bool>) -> some View {
        if #available(iOS 18.0, *) {
            self.onScrollGeometryChange(for: Bool.self) { geo in
                let maxOffset = max(0, geo.contentSize.height - geo.containerSize.height + geo.contentInsets.bottom)
                return maxOffset - geo.contentOffset.y <= 120
            } action: { _, near in
                if isNearBottom.wrappedValue != near {
                    isNearBottom.wrappedValue = near
                }
            }
        } else {
            self
        }
    }
}
