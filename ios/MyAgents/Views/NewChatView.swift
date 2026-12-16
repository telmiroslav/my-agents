import SwiftUI
import UIKit

/// Строка плоского списка папок: заголовок группы или сама папка.
enum FolderListRow: Identifiable {
    case group(id: String, name: String)
    case folder(RemoteNode)

    var id: String {
        switch self {
        case let .group(id, _): return "group-\(id)"
        case let .folder(node): return node.id
        }
    }

    /// Как в пикере папки на ПК: группы подписаны, папки идут без отступов.
    static func flatten(_ tree: [RemoteNode]) -> [FolderListRow] {
        func hasFolder(_ node: RemoteNode) -> Bool {
            node.path != nil || node.children.contains(where: hasFolder)
        }
        var result: [FolderListRow] = []
        func walk(_ nodes: [RemoteNode]) {
            for node in nodes {
                if node.path != nil {
                    result.append(.folder(node))
                    walk(node.children)
                } else if hasFolder(node) {
                    result.append(.group(id: node.id, name: node.name))
                    walk(node.children)
                }
            }
        }
        walk(tree)
        return result
    }
}

// MARK: - New chat screen

struct NewChatView: View {
    @EnvironmentObject private var store: AppStore

    private var folder: RemoteNode? {
        store.newChatFolderNodeId.flatMap { store.node(id: $0) }
    }

    private var recentChats: [RemoteChatMeta] {
        guard let path = folder?.path, let snap = store.snapshot else { return [] }
        let chats = store.allChats(in: snap).filter { $0.folder == path }
        return Array(chats.sorted { $0.updatedAt > $1.updatedAt }.prefix(6))
    }

    var body: some View {
        GeometryReader { geo in
            ScrollView(showsIndicators: false) {
                VStack(spacing: 0) {
                    Spacer(minLength: 16)

                    Text(headline)
                        .font(.system(size: 26, weight: .semibold))
                        .tracking(-0.4)
                        .foregroundStyle(Theme.text)
                        .multilineTextAlignment(.center)

                    Text(folder?.path ?? L("Чат без папки: у него будет своя временная рабочая папка", "Chat without a folder: it gets its own temporary working folder"))
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.text3)
                        .multilineTextAlignment(.center)
                        .padding(.top, 8)
                        .padding(.bottom, 18)

                    folderPill

                    if !recentChats.isEmpty {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(L("Недавние чаты", "Recent chats"))
                                .font(.system(size: 13))
                                .foregroundStyle(Theme.text3)
                                .padding(.bottom, 2)

                            ForEach(recentChats) { chat in
                                recentRow(chat)
                            }
                        }
                        .frame(maxWidth: 520)
                        .padding(.top, 28)
                    }

                    Spacer(minLength: 16)
                }
                .padding(.horizontal, 18)
                .frame(maxWidth: .infinity)
                .frame(minHeight: geo.size.height)
            }
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(
                TapGesture().onEnded {
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                }
            )
        }
    }

    private var headline: String {
        if let folder {
            return L("Что делаем в «\(folder.name)»?", "What are we doing in “\(folder.name)”?")
        }
        return L("Чем могу помочь?", "How can I help?")
    }

    private var folderPill: some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                store.activeSheet = .folderPicker
            }
        } label: {
            HStack(spacing: 7) {
                Image(systemName: folder == nil ? "tray" : "folder")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(Theme.text2)
                Text(folder?.name ?? L("Без папки", "No folder"))
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Image(systemName: "chevron.down")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(Theme.text3)
            }
            .frame(height: 38)
            .padding(.horizontal, 14)
            .background(Theme.surface, in: Capsule())
            .overlay(Capsule().stroke(Theme.line2, lineWidth: 0.5))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("folderPill")
    }

    private func recentRow(_ chat: RemoteChatMeta) -> some View {
        Button {
            Task { await store.selectChat(id: chat.id, folder: chat.folder) }
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "bubble.left")
                    .font(.system(size: 13))
                    .foregroundStyle(chat.provider.map(Theme.providerColor) ?? Theme.text3)
                Text(chat.title.isEmpty ? L("Новый чат", "New chat") : chat.title)
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Spacer(minLength: 8)
                Text(DateFormatting.shortTimestamp(chat.updatedAt))
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.text3)
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 42)
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Folder picker sheet

struct FolderPickerSheetContent: View {
    @EnvironmentObject private var store: AppStore

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            row(title: L("Без папки", "No folder"), icon: "tray", checked: store.newChatFolderNodeId == nil) {
                choose(nil)
            }

            ForEach(FolderListRow.flatten(store.snapshot?.tree ?? [])) { item in
                switch item {
                case let .group(_, name):
                    SheetSectionLabel(title: name)
                        .padding(.horizontal, 10)
                case let .folder(node):
                    row(title: node.name, icon: "folder", checked: store.newChatFolderNodeId == node.id) {
                        choose(node.id)
                    }
                }
            }

            SheetGroupDivider()

            row(title: L("Выбрать папку…", "Choose folder…"), icon: "folder.badge.plus", checked: false) {
                withAnimation(.spring(response: 0.3, dampingFraction: 0.88)) {
                    store.activeSheet = .folderBrowser
                }
            }
        }
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    private func choose(_ nodeId: String?) {
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        store.newChatFolderNodeId = nodeId
        withAnimation(.spring(response: 0.3, dampingFraction: 0.88)) {
            store.activeSheet = nil
        }
    }

    private func row(title: String, icon: String, checked: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                SheetLeadingBadge(systemImage: icon)
                Text(title)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Spacer()
                if checked {
                    Image(systemName: "checkmark")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Theme.accent)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Folder browser (disk of the computer)

struct FolderBrowserSheetContent: View {
    @EnvironmentObject private var store: AppStore

    @State private var listing: DirListing?
    @State private var errorText: String?
    @State private var working = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let listing {
                Text(listing.path)
                    .font(.system(size: 12.5, design: .monospaced))
                    .foregroundStyle(Theme.text2)
                    .lineLimit(2)
                    .truncationMode(.head)

                HStack(spacing: 8) {
                    Button {
                        Task { await add(listing.path) }
                    } label: {
                        Text(L("Выбрать эту папку", "Choose this folder"))
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(PrimaryButtonStyle())
                    .disabled(working)

                    Button(L("Новая", "New")) {
                        askName(in: listing.path)
                    }
                    .buttonStyle(SoftButtonStyle())
                    .accessibilityLabel(L("Создать папку", "Create folder"))
                }

                VStack(spacing: 0) {
                    if let parent = listing.parent {
                        row(title: L("Вверх", "Up"), icon: "arrow.turn.left.up") {
                            Task { await load(parent) }
                        }
                        SheetGroupDivider()
                    }
                    ForEach(listing.dirs) { dir in
                        row(title: dir.name, icon: "folder") {
                            Task { await load(dir.path) }
                        }
                    }
                    if listing.dirs.isEmpty {
                        Text(L("Внутри нет папок", "No folders inside"))
                            .font(.system(size: 13))
                            .foregroundStyle(Theme.text3)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 18)
                    }
                }
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            } else if let errorText {
                Text(errorText)
                    .font(.system(size: 13.5))
                    .foregroundStyle(Theme.bad)
                Button(L("Повторить", "Retry")) {
                    Task { await load(nil) }
                }
                .buttonStyle(SoftButtonStyle())
            } else {
                ProgressView()
                    .tint(Theme.text2)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 40)
            }
        }
        .task { await load(nil) }
    }

    private func row(title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                SheetLeadingBadge(systemImage: icon)
                Text(title)
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Spacer()
                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Theme.text3)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .frame(minHeight: 46)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func load(_ path: String?) async {
        do {
            listing = try await store.apiClient.listDirs(path: path)
            errorText = nil
        } catch {
            listing = nil
            errorText = error.localizedDescription
        }
    }

    private func askName(in path: String) {
        store.activeDialog = CustomDialogRequest(
            title: L("Новая папка", "New folder"),
            inputInitial: "",
            inputPlaceholder: L("Название", "Name"),
            confirmTitle: L("Создать", "Create")
        ) { name in
            guard let name, !name.isEmpty else { return }
            Task {
                do {
                    let created = try await store.apiClient.makeDir(path: path, name: name)
                    await load(created)
                } catch {
                    store.errorMessage = error.localizedDescription
                }
            }
        }
    }

    private func add(_ path: String) async {
        working = true
        defer { working = false }
        if await store.addFolder(path: path) {
            store.startNewChat(folderNodeId: store.newChatFolderNodeId)
            withAnimation(.spring(response: 0.3, dampingFraction: 0.88)) {
                store.activeSheet = nil
            }
        }
    }
}
