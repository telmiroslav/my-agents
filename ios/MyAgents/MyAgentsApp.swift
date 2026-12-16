import SwiftUI

@main
struct MyAgentsApp: App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
    @StateObject private var store = AppStore.shared
    @Environment(\.scenePhase) private var scenePhase

    @State private var incomingPairURL: URL?

    var body: some Scene {
        WindowGroup {
            RootView(incomingPairURL: $incomingPairURL)
                .environment(\.appLanguage, store.language)
                .environment(\.locale, store.language.locale)
                .environmentObject(store)
                .preferredColorScheme(store.themeMode.colorScheme)
                .tint(Theme.accent)
                .onChange(of: scenePhase) { _, newPhase in
                    store.handleScenePhase(newPhase)
                }
                .onOpenURL { url in
                    if url.scheme == "myagents" && url.host == "pair" {
                        incomingPairURL = url
                    }
                }
        }
    }
}

struct RootView: View {
    @EnvironmentObject private var store: AppStore
    @Binding var incomingPairURL: URL?
    @Environment(\.horizontalSizeClass) private var sizeClass

    @State private var isSidebarOpen = false
    @State private var settingsDragOffset: CGFloat = 0

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            if !store.isPaired {
                PairingView(incomingURL: $incomingPairURL)
            } else {
                mainInterface
            }

            // Full-screen slide-in Settings page (custom, no NavigationStack/sheet)
            if store.showSettingsPage {
                SettingsPageView(
                    onClose: {
                        withAnimation(.spring(response: 0.32, dampingFraction: 0.92)) {
                            settingsDragOffset = 0
                            store.showSettingsPage = false
                        }
                    }
                )
                .offset(x: settingsDragOffset)
                .simultaneousGesture(
                    DragGesture(minimumDistance: 16, coordinateSpace: .local)
                        .onChanged { value in
                            guard value.startLocation.x < 32,
                                  value.translation.width > 0,
                                  abs(value.translation.width) > abs(value.translation.height) * 1.2,
                                  store.activeSheet == nil, store.activeDialog == nil else { return }
                            settingsDragOffset = value.translation.width
                        }
                        .onEnded { value in
                            guard settingsDragOffset > 0 else { return }
                            if value.translation.width > 90 || value.predictedEndTranslation.width > 180 {
                                withAnimation(.spring(response: 0.30, dampingFraction: 0.92)) {
                                    settingsDragOffset = 0
                                    store.showSettingsPage = false
                                }
                            } else {
                                withAnimation(.spring(response: 0.28, dampingFraction: 0.9)) {
                                    settingsDragOffset = 0
                                }
                            }
                        }
                )
                .transition(.move(edge: .trailing))
                .zIndex(120)
            }

            // Custom Bottom Sheets (Model Picker, Limits, Attach, Folder Picker, Chat Menu)
            if let sheet = store.activeSheet {
                CustomBottomSheet(
                    title: sheetTitle(for: sheet),
                    onDismiss: { store.activeSheet = nil }
                ) {
                    sheetBody(for: sheet)
                }
                .zIndex(200)
            }

            // Custom Camera Overlay
            if store.showCameraPicker {
                CameraOverlayView {
                    withAnimation(.easeOut(duration: 0.2)) {
                        store.showCameraPicker = false
                    }
                }
                .zIndex(220)
            }

            // Custom Face ID Lock Screen
            if store.isPaired && store.isLocked {
                LockScreenView()
                    .transition(.opacity)
                    .zIndex(250)
            }

            // Просмотр видео из чата
            if let video = store.videoItem {
                VideoViewer(item: video) {
                    withAnimation(.easeOut(duration: 0.18)) {
                        store.videoItem = nil
                    }
                }
                .zIndex(275)
            }

            // Custom Fullscreen Image Lightbox
            if let lightbox = store.lightboxImage {
                CustomImageLightbox(item: lightbox) {
                    withAnimation(.easeOut(duration: 0.18)) {
                        store.lightboxImage = nil
                    }
                }
                .zIndex(280)
            }

            // Custom Centered Dialog (alerts, confirmations, rename inputs)
            if let dialog = store.activeDialog {
                CustomDialogOverlay(request: dialog) {
                    withAnimation(.easeOut(duration: 0.16)) {
                        store.activeDialog = nil
                    }
                }
                .zIndex(300)
            }

            // Custom Top Floating Toast
            VStack {
                if let toast = store.toast {
                    CustomToastBanner(toast: toast)
                        .padding(.top, 60)
                        .transition(.move(edge: .top).combined(with: .opacity))
                }
                Spacer()
            }
            .zIndex(350)
            .allowsHitTesting(false)
        }
        .animation(.spring(response: 0.30, dampingFraction: 0.90), value: store.activeSheet?.id)
        .animation(.spring(response: 0.32, dampingFraction: 0.92), value: store.showSettingsPage)
        .animation(.easeOut(duration: 0.18), value: store.activeDialog?.id)
        .animation(.easeOut(duration: 0.20), value: store.toast?.id)
        .sheet(item: $store.shareItem) { item in
            ShareSheet(url: item.url)
        }
        .onChange(of: store.newChatFolderNodeId) { _, _ in
            // Папку выбрали из сайдбара — открываем под ним новый чат.
            withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                isSidebarOpen = false
            }
        }
    }

    // MARK: - Main Interface (iPad split / iPhone swipeable sidebar)

    @ViewBuilder
    private var mainInterface: some View {
        if sizeClass == .regular {
            HStack(spacing: 0) {
                SidebarView(
                    onSelectChat: { chat in
                        Task { await store.selectChat(id: chat.id, folder: chat.folder) }
                    },
                    onNewChat: { folderId in
                        store.startNewChat(folderNodeId: folderId)
                    },
                    onOpenLimits: {
                        withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                            store.activeSheet = .limits
                        }
                    },
                    onOpenSettings: {
                        withAnimation(.spring(response: 0.34, dampingFraction: 0.9)) {
                            store.showSettingsPage = true
                        }
                    }
                )
                .frame(width: 310)

                ChatView(
                    showSidebarButton: false,
                    onToggleSidebar: {}
                )
            }
        } else {
            PhoneSidebarShell(isSidebarOpen: $isSidebarOpen)
        }
    }

    // MARK: - Sheet Routing

    private func sheetTitle(for sheet: ActiveSheet) -> String {
        switch sheet {
        case .modelPicker: return L("Агент и режим", "Agent and mode")
        case .limits: return L("Лимиты", "Limits")
        case .attach: return L("Добавить", "Add")
        case .folderPicker: return L("Рабочая папка", "Working folder")
        case .folderBrowser: return L("Выбрать папку", "Choose folder")
        case let .chatMenu(chat):
            let t = chat.title.isEmpty ? L("Чат", "Chat") : chat.title
            return t.count > 36 ? String(t.prefix(36)) + "…" : t
        }
    }

    @ViewBuilder
    private func sheetBody(for sheet: ActiveSheet) -> some View {
        switch sheet {
        case .modelPicker:
            ModelPickerSheetContent(initialPick: store.currentPick)
        case .limits:
            LimitsSheetContent()
        case .attach:
            AttachSheetContent()
        case .folderPicker:
            FolderPickerSheetContent()
        case .folderBrowser:
            FolderBrowserSheetContent()
        case let .chatMenu(chat):
            ChatMenuSheetContent(chat: chat)
        }
    }
}

private struct PhoneSidebarShell: View {
    @EnvironmentObject private var store: AppStore
    @Binding var isSidebarOpen: Bool

    var body: some View {
        ZStack(alignment: .leading) {
            ChatView(
                showSidebarButton: true,
                onToggleSidebar: {
                    UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                        isSidebarOpen.toggle()
                    }
                }
            )

            SidebarDrawerOverlay(isSidebarOpen: $isSidebarOpen)
        }
    }
}

/// Вынесено отдельно от ChatView: свайп боковой шторки не пересчитывает ленту сообщений
/// на каждом пикселе движения пальца и работает на полных 120 FPS.
private struct SidebarDrawerOverlay: View {
    @EnvironmentObject private var store: AppStore
    @Binding var isSidebarOpen: Bool

    @State private var dragDelta: CGFloat = 0

    private var sidebarWidth: CGFloat {
        min(UIScreen.main.bounds.width * 0.86, 340)
    }

    private var progress: CGFloat {
        let base: CGFloat = isSidebarOpen ? 1.0 : 0.0
        return min(1.0, max(0.0, base + (dragDelta / sidebarWidth)))
    }

    var body: some View {
        let p = progress
        let w = sidebarWidth

        ZStack(alignment: .leading) {
            Color.black
                .opacity(0.48 * p)
                .ignoresSafeArea()
                .allowsHitTesting(p > 0.05)
                .onTapGesture {
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                        isSidebarOpen = false
                    }
                }

            SidebarView(
                onSelectChat: { chat in
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                        isSidebarOpen = false
                    }
                    Task { await store.selectChat(id: chat.id, folder: chat.folder) }
                },
                onNewChat: { folderId in
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                        isSidebarOpen = false
                    }
                    store.startNewChat(folderNodeId: folderId)
                },
                onOpenLimits: {
                    withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                        isSidebarOpen = false
                        store.activeSheet = .limits
                    }
                },
                onOpenSettings: {
                    withAnimation(.spring(response: 0.30, dampingFraction: 0.92)) {
                        isSidebarOpen = false
                        store.showSettingsPage = true
                    }
                }
            )
            .frame(width: w)
            .background {
                // Тень только на простой заливке, а не на всём дереве SidebarView (без offscreen render pass).
                Rectangle()
                    .fill(Theme.bg2)
                    .ignoresSafeArea()
                    .shadow(color: Color.black.opacity(0.35), radius: 14, x: 4)
                    .opacity(p > 0.01 ? 1 : 0)
            }
            .offset(x: (p - 1.0) * w)
            .allowsHitTesting(p > 0.05)
            .accessibilityHidden(p <= 0.05)
        }
        .overlay(alignment: .leading) {
            // Узкая зона у левого края для жеста открытия шторки, не перехватывающая скролл чата.
            if !isSidebarOpen && store.activeSheet == nil && !store.showSettingsPage && !store.isLocked && store.lightboxImage == nil && store.videoItem == nil {
                Color.clear
                    .frame(width: 24)
                    .contentShape(Rectangle())
                    .gesture(edgeDragGesture(width: w))
            }
        }
        .simultaneousGesture(
            isSidebarOpen ? closeDragGesture(width: w) : nil
        )
    }

    private func edgeDragGesture(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 10, coordinateSpace: .global)
            .onChanged { value in
                guard value.translation.width > 0 else { return }
                dragDelta = min(width, value.translation.width)
            }
            .onEnded { value in
                let shouldOpen = value.translation.width > width * 0.28 || value.predictedEndTranslation.width > width * 0.5
                withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                    dragDelta = 0
                    isSidebarOpen = shouldOpen
                }
            }
    }

    private func closeDragGesture(width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 14, coordinateSpace: .global)
            .onChanged { value in
                guard abs(value.translation.width) > abs(value.translation.height) * 1.2,
                      value.translation.width < 0 else { return }
                dragDelta = max(-width, value.translation.width)
            }
            .onEnded { value in
                guard dragDelta != 0 else { return }
                let shouldClose = value.translation.width < -width * 0.28 || value.predictedEndTranslation.width < -width * 0.5
                withAnimation(.spring(response: 0.28, dampingFraction: 0.92)) {
                    dragDelta = 0
                    if shouldClose { isSidebarOpen = false }
                }
            }
    }
}

private struct LockScreenView: View {
    @EnvironmentObject private var store: AppStore
    @State private var unlockedPulse = false

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            VStack(spacing: 0) {
                AppLogoView(size: 84, cornerRadius: 24)
                    .padding(.top, 36)
                    .padding(.bottom, 18)

                Text("My Agents")
                    .font(.system(size: 28, weight: .bold))
                    .tracking(-0.4)
                    .foregroundStyle(Theme.text)

                Text(L("Приложение заблокировано", "The app is locked"))
                    .font(.system(size: 15))
                    .foregroundStyle(Theme.text3)
                    .padding(.top, 10)

                Spacer()

                Image(systemName: "faceid")
                    .font(.system(size: 74, weight: .thin))
                    .foregroundStyle(unlockedPulse ? Theme.ok : Theme.text)
                    .scaleEffect(unlockedPulse ? 1.08 : 1.0)
                    .padding(.bottom, 22)

                Button {
                    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                    withAnimation(.spring(response: 0.35, dampingFraction: 0.7)) {
                        unlockedPulse = true
                    }
                    Task {
                        await store.unlockWithBiometrics()
                        unlockedPulse = false
                    }
                } label: {
                    Text(L("Разблокировать с Face ID", "Unlock with Face ID"))
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Theme.onAccent)
                        .frame(maxWidth: 300)
                        .frame(height: 48)
                        .background(Theme.accent, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
                .buttonStyle(.plain)
                .padding(.bottom, 30)
            }
            .padding(.horizontal, 24)
        }
        .task {
            await store.unlockWithBiometrics()
        }
    }
}
