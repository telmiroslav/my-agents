import SwiftUI
import UIKit

struct SidebarView: View {
    @EnvironmentObject private var store: AppStore

    let onSelectChat: (RemoteChatMeta) -> Void
    let onNewChat: (String?) -> Void
    let onOpenLimits: () -> Void
    let onOpenSettings: () -> Void

    @State private var searchText = ""

    private static let noFolderKey = "__nofolder__"

    var body: some View {
        VStack(spacing: 0) {
            topSearchBar

            ScrollView(showsIndicators: false) {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if let snap = store.snapshot {
                        let query = searchText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                        if query.isEmpty {
                            tree(snap)
                        } else {
                            searchResults(snap, query: query)
                        }
                    } else if store.isLoadingState {
                        HStack {
                            Spacer()
                            SpinningRing(color: Theme.text2, size: 20, lineWidth: 2)
                                .padding(.top, 40)
                            Spacer()
                        }
                    } else {
                        emptyState
                    }
                }
                .padding(.horizontal, 8)
                .padding(.top, 4)
                .padding(.bottom, 12)
            }
            .refreshable {
                await store.refreshState()
            }

            dockFooter
        }
        .background(Theme.bg2.ignoresSafeArea())
        .overlay(alignment: .trailing) {
            Rectangle()
                .fill(Theme.line2)
                .frame(width: 0.5)
                .ignoresSafeArea()
        }
    }

    // MARK: - List

    /// Закреплённые, «Без папки» и сворачиваемое дерево групп/папок как на ПК; всё изначально свёрнуто.
    @ViewBuilder
    private func tree(_ snap: RemoteSnapshot) -> some View {
        let pinned = store.pinnedChats(in: snap)
        let pinnedKeys = Set(pinned.map(\.compositeKey))

        if !pinned.isEmpty {
            sectionHeader(L("Закреплённые", "Pinned"), systemImage: "pin")
            ForEach(pinned) { chat in
                chatRow(chat)
            }
        }

        folderBlock(
            key: Self.noFolderKey,
            name: L("Без папки", "No folder"),
            icon: "tray",
            chats: snap.noFolderChats.filter { !pinnedKeys.contains($0.compositeKey) },
            newChatNode: .some(nil),
            depth: 0
        )
        .padding(.top, 8)

        ForEach(snap.tree) { node in
            treeNodeBlock(node, depth: 0, pinnedKeys: pinnedKeys)
        }

        Button {
            withAnimation(.spring(response: 0.30, dampingFraction: 0.90)) {
                store.activeSheet = .folderBrowser
            }
        } label: {
            folderLabel(icon: "folder.badge.plus", name: L("Выбрать папку…", "Choose folder…"))
        }
        .buttonStyle(.plain)
        .padding(.top, 8)
    }

    private func allChats(under node: RemoteNode) -> [RemoteChatMeta] {
        node.chats + node.children.flatMap { allChats(under: $0) }
    }

    private func treeNodeBlock(_ node: RemoteNode, depth: Int, pinnedKeys: Set<String>) -> AnyView {
        if node.path != nil {
            let chats = node.chats.filter { !pinnedKeys.contains($0.compositeKey) }
            return AnyView(
                folderBlock(
                    key: node.id,
                    name: node.name,
                    icon: "folder",
                    chats: chats,
                    newChatNode: .some(node.id),
                    depth: depth
                )
            )
        }

        let open = store.expandedFolders.contains(node.id)
        let nested = allChats(under: node).filter { !pinnedKeys.contains($0.compositeKey) }
        let running = nested.contains(where: \.running)
        let pending = nested.reduce(0) { $0 + $1.totalPending }

        return AnyView(
            VStack(alignment: .leading, spacing: 2) {
                Button {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        if open {
                            store.expandedFolders.remove(node.id)
                        } else {
                            store.expandedFolders.insert(node.id)
                        }
                    }
                } label: {
                    HStack(spacing: 6) {
                        folderLabel(icon: "square.3.layers.3d", name: node.name, secondary: true)
                        if !open && running {
                            SpinningRing(color: Theme.text, size: 13, lineWidth: 1.8)
                        }
                        if !open && pending > 0 {
                            pendingBadge(pending)
                        }
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10.5, weight: .semibold))
                            .foregroundStyle(Theme.text3)
                            .rotationEffect(.degrees(open ? 90 : 0))
                            .padding(.trailing, 8)
                    }
                    .padding(.leading, CGFloat(depth) * 14)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("folder-\(node.id)")

                if open {
                    ForEach(node.children) { child in
                        treeNodeBlock(child, depth: depth + 1, pinnedKeys: pinnedKeys)
                    }
                }
            }
        )
    }

    private func folderLabel(icon: String, name: String, secondary: Bool = false) -> some View {
        HStack(spacing: 10) {
            Image(systemName: icon)
                .font(.system(size: 14))
                .foregroundStyle(Theme.text2)
                .frame(width: 22)
            Text(name)
                .font(.system(size: 15, weight: secondary ? .medium : .regular))
                .foregroundStyle(secondary ? Theme.text2 : Theme.text)
                .lineLimit(1)
            Spacer(minLength: 4)
        }
        .padding(.horizontal, 10)
        .frame(minHeight: 40)
        .contentShape(Rectangle())
    }

    private func folderBlock(key: String, name: String, icon: String, chats: [RemoteChatMeta], newChatNode: String??, depth: Int) -> some View {
        let open = store.expandedFolders.contains(key)
        let running = chats.contains(where: \.running)
        let pending = chats.reduce(0) { $0 + $1.totalPending }

        return VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 4) {
                Button {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        if open {
                            store.expandedFolders.remove(key)
                        } else {
                            store.expandedFolders.insert(key)
                        }
                    }
                } label: {
                    HStack(spacing: 6) {
                        folderLabel(icon: icon, name: name)
                        // Свёрнутая папка всё равно показывает, что внутри идёт ответ или ждут подтверждения.
                        if !open && running {
                            SpinningRing(color: Theme.text, size: 13, lineWidth: 1.8)
                        }
                        if !open && pending > 0 {
                            pendingBadge(pending)
                        }
                        Image(systemName: "chevron.right")
                            .font(.system(size: 10.5, weight: .semibold))
                            .foregroundStyle(Theme.text3)
                            .rotationEffect(.degrees(open ? 90 : 0))
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("folder-\(key)")

                if let newChatNode {
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        onNewChat(newChatNode)
                    } label: {
                        Image(systemName: "plus")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Theme.text3)
                            .frame(width: 32, height: 32)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(L("Новый чат в «\(name)»", "New chat in “\(name)”"))
                }
            }
            .padding(.leading, CGFloat(depth) * 14)

            if open {
                if chats.isEmpty {
                    Text(L("Пока нет чатов", "No chats yet"))
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.text3)
                        .padding(.leading, 42 + CGFloat(depth) * 14)
                        .padding(.vertical, 6)
                } else {
                    ForEach(chats) { chat in
                        chatRow(chat)
                            .padding(.leading, CGFloat(depth) * 10)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func searchResults(_ snap: RemoteSnapshot, query: String) -> some View {
        let matches = store.allChats(in: snap)
            .filter { ($0.title + " " + $0.folder).lowercased().contains(query) }
            .sorted { $0.updatedAt > $1.updatedAt }
        if matches.isEmpty {
            Text(L("Ничего не найдено", "Nothing found"))
                .font(.system(size: 14))
                .foregroundStyle(Theme.text3)
                .frame(maxWidth: .infinity)
                .padding(.top, 36)
        } else {
            sectionHeader(L("Результаты", "Results"), systemImage: nil)
            ForEach(matches) { chat in
                chatRow(chat)
            }
        }
    }

    private func chatRow(_ chat: RemoteChatMeta) -> some View {
        let isSelected = store.selectedChatRef?.id == chat.id && store.selectedChatRef?.folder == chat.folder
        return ChatMetaRow(
            chat: chat,
            folderLabel: store.folderDisplayName(for: chat.folder),
            isSelected: isSelected,
            isPinned: store.isChatPinned(chat),
            onTap: { onSelectChat(chat) },
            onLongPress: { openChatMenu(chat) }
        )
    }

    private func openChatMenu(_ chat: RemoteChatMeta) {
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
            store.activeSheet = .chatMenu(chat)
        }
    }

    // MARK: - Top Search + New Chat

    private var topSearchBar: some View {
        HStack(spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(Theme.text3)

                TextField(L("Поиск по чатам", "Search chats"), text: $searchText)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.text)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()

                if !searchText.isEmpty {
                    Button {
                        searchText = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 14))
                            .foregroundStyle(Theme.text3)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 12)
            .frame(height: 38)
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 12, style: .continuous))

            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onNewChat(nil)
            } label: {
                Image(systemName: "square.and.pencil")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(Theme.onAccent)
                    .frame(width: 38, height: 38)
                    .background(Theme.accent, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L("Новый чат без папки", "New chat without a folder"))
        }
        .padding(.horizontal, 14)
        .padding(.top, 8)
        .padding(.bottom, 8)
    }

    // MARK: - Bottom Dock (Limits + Settings Gear)

    private var dockFooter: some View {
        VStack(spacing: 0) {
            Rectangle()
                .fill(Theme.line)
                .frame(height: 0.5)

            HStack(spacing: 10) {
                Button {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    onOpenLimits()
                } label: {
                    VStack(spacing: 6) {
                        let rows = dockLimitRows
                        if rows.isEmpty {
                            HStack(spacing: 8) {
                                Image(systemName: "gauge.medium")
                                    .font(.system(size: 13))
                                    .foregroundStyle(Theme.text2)
                                Text(L("Лимиты", "Limits"))
                                    .font(.system(size: 12.5, weight: .medium))
                                    .foregroundStyle(Theme.text2)
                                Spacer()
                            }
                            .padding(.vertical, 4)
                        } else {
                            ForEach(rows) { row in
                                HStack(spacing: 8) {
                                    ProviderIconView(provider: row.provider, size: 14, cornerRadius: 4)
                                    LimitBar(pct: row.pct, height: 4)
                                    Text("\(Int(row.pct.rounded()))%")
                                        .font(.system(size: 11.5))
                                        .foregroundStyle(Theme.text3)
                                        .monospacedDigit()
                                        .frame(width: 34, alignment: .trailing)
                                }
                            }
                        }
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity)
                    .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L("Лимиты", "Limits"))

                Button {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    onOpenSettings()
                } label: {
                    ZStack(alignment: .topTrailing) {
                        GearIcon(color: Theme.text2, size: 22)
                            .frame(width: 46, height: 46)
                            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))

                        Circle()
                            .fill(statusColor)
                            .frame(width: 8, height: 8)
                            .overlay(
                                Circle()
                                    .stroke(Theme.surface, lineWidth: 2)
                            )
                            .offset(x: -7, y: 7)
                    }
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L("Настройки", "Settings"))
            }
            .padding(.horizontal, 12)
            .padding(.top, 10)
            .padding(.bottom, 10)
            .background(Theme.bg2)
        }
    }

    private struct DockLimitRow: Identifiable {
        var id: Provider { provider }
        let provider: Provider
        let pct: Double
    }

    private var dockLimitRows: [DockLimitRow] {
        guard let limits = store.snapshot?.limits else { return [] }
        return limits.compactMap { block in
            guard let first = ProviderPool(block).limits.first else { return nil }
            return DockLimitRow(provider: block.provider, pct: first.usedPct)
        }
    }

    private var statusColor: Color {
        switch store.wsState {
        case .connected: return Theme.ok
        case .connecting, .reconnecting: return Theme.warn
        case .disconnected: return Theme.bad
        }
    }

    // MARK: - Helpers

    private var emptyState: some View {
        VStack(spacing: 8) {
            Text(L("Пока нет чатов", "No chats yet"))
                .font(.system(size: 14.5, weight: .medium))
                .foregroundStyle(Theme.text2)
            Text(L("Нажмите кнопку сверху, чтобы начать", "Tap the button above to start"))
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.text3)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 40)
    }

    private func sectionHeader(_ title: String, systemImage: String?) -> some View {
        HStack(spacing: 6) {
            if let systemImage {
                Image(systemName: systemImage)
                    .font(.system(size: 11, weight: .semibold))
            }
            Text(title.uppercased())
                .font(.system(size: 12, weight: .semibold))
                .tracking(0.7)
        }
        .foregroundStyle(Theme.text3)
        .padding(.horizontal, 8)
        .padding(.top, 14)
        .padding(.bottom, 6)
    }
}

private func pendingBadge(_ count: Int) -> some View {
    Text("\(count)")
        .font(.system(size: 12, weight: .bold))
        .foregroundStyle(Color(hex: 0x20180A))
        .frame(minWidth: 20, minHeight: 20)
        .padding(.horizontal, 6)
        .background(Theme.warn, in: Capsule())
}

private struct ChatMetaRow: View {
    @Environment(\.appLanguage) private var _lang
    let chat: RemoteChatMeta
    let folderLabel: String
    let isSelected: Bool
    let isPinned: Bool
    let onTap: () -> Void
    let onLongPress: () -> Void

    var body: some View {
        let _ = _lang
        HStack(spacing: 10) {
            ProviderIconView(provider: chat.provider, size: 22, cornerRadius: 7)

            VStack(alignment: .leading, spacing: 2) {
                if chat.titling {
                    ShimmerText(text: L("Придумываю название…", "Naming the chat…"), font: .system(size: 15, weight: .medium))
                        .lineLimit(1)
                } else {
                    Text(chat.title.isEmpty ? L("Новый чат", "New chat") : chat.title)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Theme.text)
                        .lineLimit(1)
                }

                let ago = DateFormatting.relativeAgo(chat.updatedAt)
                Text(ago.isEmpty ? folderLabel : "\(folderLabel) · \(ago)")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.text3)
                    .lineLimit(1)
            }

            Spacer(minLength: 4)

            if chat.running {
                SpinningRing(color: Theme.text, size: 14, lineWidth: 2)
                    .accessibilityLabel(L("Идёт ответ", "Replying"))
            } else if chat.totalPending > 0 {
                pendingBadge(chat.totalPending)
            } else if isPinned {
                Image(systemName: "pin")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.text3)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 9)
        .background(
            isSelected ? Theme.surface : Color.clear,
            in: RoundedRectangle(cornerRadius: 13, style: .continuous)
        )
        .contentShape(Rectangle())
        .onTapGesture {
            onTap()
        }
        .onLongPressGesture(minimumDuration: 0.42) {
            onLongPress()
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("chat-\(chat.id)")
    }
}
