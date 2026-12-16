import SwiftUI
import UIKit

struct SettingsPageView: View {
    @EnvironmentObject private var store: AppStore
    let onClose: () -> Void

    @State private var about: AboutInfo?

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            VStack(spacing: 0) {
                topBar

                ScrollView(showsIndicators: false) {
                    VStack(spacing: 0) {
                        serverHeroCard
                        connectionSection
                        securitySection
                        notificationSection
                        chatSection
                        appearanceSection
                        limitsSection
                        PluginsSection()
                        aboutSection
                        deviceSection
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .padding(.bottom, 30)
                }
            }
        }
        .task {
            await store.refreshPushAuthorizationStatus()
            let info = try? await store.apiClient.fetchAbout()
            withAnimation(.easeInOut(duration: 0.2)) {
                about = info
            }
        }
    }

    // MARK: - Sections

    private var connectionSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Подключение", "Connection"))
            VStack(spacing: 0) {
                actionRow(
                    title: L("Проверить соединение", "Check the connection"),
                    icon: "arrow.clockwise",
                    background: Theme.info,
                    foreground: .white
                ) {
                    Task { await store.checkServerConnection() }
                }

                SheetGroupDivider()
                infoRow(title: L("Это устройство", "This device"), icon: "iphone", value: UIDevice.current.name)
            }
            .settingsCard()
        }
    }

    private var securitySection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Безопасность", "Security"))
            VStack(spacing: 0) {
                toggleRow(
                    title: L("Блокировка Face ID", "Face ID lock"),
                    subtitle: L("Спрашивать при открытии приложения", "Ask when the app is opened"),
                    icon: "faceid",
                    background: Theme.purple,
                    isOn: Binding(
                        get: { store.faceIDEnabled },
                        set: { newValue in Task { _ = await store.setFaceIDEnabled(newValue) } }
                    )
                )

                if store.faceIDEnabled {
                    SheetGroupDivider()
                    actionRow(title: L("Заблокировать сейчас", "Lock now"), icon: "lock") {
                        onClose()
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) {
                            withAnimation(.easeInOut(duration: 0.2)) {
                                store.isLocked = true
                            }
                        }
                    }
                }
            }
            .settingsCard()
        }
    }

    /// Те же четыре повода, что и у уведомлений на ПК.
    private var notificationSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Уведомления", "Notifications"))
            VStack(spacing: 0) {
                toggleRow(
                    title: L("Ответ готов", "Reply ready"),
                    subtitle: L("Агент закончил ответ", "The agent finished its reply"),
                    icon: "checkmark",
                    background: Theme.ok,
                    isOn: $store.notifyDone
                )
                SheetGroupDivider()
                toggleRow(
                    title: L("Просит разрешение", "Asks permission"),
                    subtitle: L("Нужно разрешить или отклонить действие", "An action needs your approval"),
                    icon: "shield",
                    background: Theme.warn,
                    isOn: $store.notifyApprovals
                )
                SheetGroupDivider()
                toggleRow(
                    title: L("Задал вопрос", "Has a question"),
                    subtitle: L("Агент ждёт вашего ответа", "The agent is waiting for your answer"),
                    icon: "questionmark",
                    background: Theme.info,
                    isOn: $store.notifyAsks
                )
                SheetGroupDivider()
                toggleRow(
                    title: L("Ошибка", "Error"),
                    subtitle: L("Ответ оборвался с ошибкой", "A reply failed"),
                    icon: "exclamationmark",
                    background: Theme.bad,
                    isOn: $store.notifyErrors
                )
                SheetGroupDivider()
                Button {
                    store.requestPushPermissions()
                } label: {
                    HStack(spacing: 12) {
                        SheetLeadingBadge(systemImage: "paperplane")
                        VStack(alignment: .leading, spacing: 2) {
                            Text(L("Push-уведомления (APNs)", "Push notifications (APNs)"))
                                .font(.system(size: 15, weight: .medium))
                                .foregroundStyle(Theme.text)
                            Text(store.pushStatus)
                                .font(.system(size: 12.5))
                                .foregroundStyle(Theme.text3)
                        }
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Theme.text3)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .frame(minHeight: 52)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .settingsCard()
        }
    }

    private var chatSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Чат", "Chat"))
            VStack(spacing: 0) {
                toggleRow(
                    title: L("Подсказки следующего сообщения", "Next message suggestions"),
                    subtitle: L("Кнопки с быстрыми ответами под ответом агента. Настройка общая с ПК; для каждой подсказки делается короткий запрос к быстрой модели.", "Quick reply buttons under the agent's reply. Shared with the computer; each suggestion costs one short request to a fast model."),
                    icon: "text.bubble",
                    background: Theme.claude,
                    isOn: Binding(
                        get: { store.snapshot?.promptSuggestions ?? true },
                        set: { on in Task { await store.setPromptSuggestions(on) } }
                    )
                )
            }
            .settingsCard()
        }
    }

    private var appearanceSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Язык и внешний вид", "Language and appearance"))
            VStack(alignment: .leading, spacing: 14) {
                labeled(L("Язык интерфейса", "Interface language")) {
                    CustomSegmentedControl(
                        options: AppLanguage.allCases.map { SegmentedOption(value: $0, title: $0.title) },
                        selection: $store.language
                    )
                }
                labeled(L("Тема", "Theme")) {
                    CustomSegmentedControl(
                        options: AppThemeMode.allCases.map { SegmentedOption(value: $0, title: $0.title) },
                        selection: $store.themeMode
                    )
                }
                labeled(L("Размер текста", "Text size")) {
                    CustomSegmentedControl(
                        options: AppTextSize.allCases.map { SegmentedOption(value: $0, title: $0.title) },
                        selection: $store.textSize
                    )
                }
            }
            .padding(14)
            .settingsCard()
        }
    }

    private var limitsSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Аккаунты", "Accounts"))
            VStack(spacing: 0) {
                actionRow(
                    title: L("Аккаунты и лимиты", "Accounts and limits"),
                    icon: "gauge.medium",
                    background: Theme.claude,
                    foreground: .white
                ) {
                    withAnimation(.spring(response: 0.34, dampingFraction: 0.88)) {
                        store.activeSheet = .limits
                    }
                }
            }
            .settingsCard()
        }
    }

    private var aboutSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("О программе", "About"))
            VStack(spacing: 0) {
                infoRow(title: L("Приложение на телефоне", "Phone app"), icon: "iphone", value: appVersion)
                if let about {
                    SheetGroupDivider()
                    infoRow(title: L("Версия на ПК", "Version on the computer"), icon: "desktopcomputer", value: about.version)
                    SheetGroupDivider()
                    pathRow(L("Файл настроек", "Settings file"), about.configFile)
                    SheetGroupDivider()
                    pathRow(L("Папка данных (профили аккаунтов, кэши)", "Data folder (account profiles, caches)"), about.dataDir)
                    SheetGroupDivider()
                    pathRow(L("Папка чатов «Без папки»", "“No folder” chats"), about.scratchDir)
                    ForEach(about.clis) { cli in
                        SheetGroupDivider()
                        HStack(spacing: 12) {
                            ProviderIconView(provider: cli.provider, size: 30, cornerRadius: 9)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(cli.name)
                                    .font(.system(size: 15, weight: .medium))
                                    .foregroundStyle(Theme.text)
                                Text(cli.path ?? L("не установлен", "not installed"))
                                    .font(.system(size: 12, design: .monospaced))
                                    .foregroundStyle(cli.path == nil ? Theme.bad : Theme.text3)
                                    .lineLimit(2)
                                    .truncationMode(.middle)
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 10)
                    }
                }
            }
            .settingsCard()
        }
    }

    private var deviceSection: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Устройство", "Device"))
            VStack(spacing: 0) {
                Button {
                    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
                    store.activeDialog = CustomDialogRequest(
                        title: L("Отвязать устройство?", "Unpair this device?"),
                        message: L("Ключи связи с ПК будут удалены с iPhone. Чтобы снова подключиться, придётся отсканировать QR с ПК.", "The keys for the computer are removed from the iPhone. To reconnect you will need to scan the QR code on the computer."),
                        confirmTitle: L("Отвязать", "Unpair"),
                        isDanger: true
                    ) { _ in
                        store.unpair()
                        onClose()
                    }
                } label: {
                    HStack(spacing: 12) {
                        SheetLeadingBadge(systemImage: "link.badge.plus", background: Theme.bad, foreground: .white)
                        Text(L("Отвязать устройство", "Unpair device"))
                            .font(.system(size: 15, weight: .medium))
                            .foregroundStyle(Theme.bad)
                        Spacer()
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .frame(minHeight: 52)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .settingsCard()
        }
    }

    // MARK: - Pieces

    private var topBar: some View {
        HStack {
            Button(action: onClose) {
                Image(systemName: "chevron.left")
                    .font(.system(size: 18, weight: .semibold))
                    .foregroundStyle(Theme.text)
                    .frame(width: 42, height: 42)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L("Назад", "Back"))
            .accessibilityIdentifier("settingsBack")

            Spacer()

            Text(L("Настройки", "Settings"))
                .font(.system(size: 17, weight: .semibold))
                .foregroundStyle(Theme.text)

            Spacer()

            Spacer().frame(width: 42)
        }
        .padding(.horizontal, 8)
        .padding(.top, 6)
        .padding(.bottom, 8)
        .frame(minHeight: 54)
        .background(Theme.bg.opacity(0.96))
        .overlay(alignment: .bottom) {
            Rectangle().fill(Theme.line).frame(height: 0.5)
        }
    }

    private var serverHeroCard: some View {
        HStack(spacing: 14) {
            AppLogoView(size: 54, cornerRadius: 16)

            VStack(alignment: .leading, spacing: 3) {
                Text(store.snapshot?.serverName ?? store.credentials?.serverName ?? "My Agents")
                    .font(.system(size: 17, weight: .semibold))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)

                HStack(spacing: 6) {
                    Circle()
                        .fill(wsStatusColor)
                        .frame(width: 8, height: 8)
                        .shadow(color: wsStatusColor.opacity(0.45), radius: 3)

                    Text(serverHeroStatusText)
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.text3)
                }
            }

            Spacer()
        }
        .padding(16)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .padding(.top, 10)
    }

    private func labeled<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title)
                .font(.system(size: 13))
                .foregroundStyle(Theme.text3)
            content()
        }
    }

    private func toggleRow(
        title: String,
        subtitle: String,
        icon: String,
        background: Color,
        isOn: Binding<Bool>
    ) -> some View {
        HStack(spacing: 12) {
            SheetLeadingBadge(systemImage: icon, background: background, foreground: .white)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Theme.text)
                Text(subtitle)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text3)
            }
            Spacer(minLength: 8)
            CustomToggle(isOn: isOn)
                .accessibilityLabel(title)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
    }

    private func actionRow(
        title: String,
        icon: String,
        background: Color = Theme.surface3,
        foreground: Color = Theme.text2,
        action: @escaping () -> Void
    ) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            HStack(spacing: 12) {
                SheetLeadingBadge(systemImage: icon, background: background, foreground: foreground)
                Text(title)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Theme.text)
                Spacer()
                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Theme.text3)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func infoRow(title: String, icon: String, value: String) -> some View {
        HStack(spacing: 12) {
            SheetLeadingBadge(systemImage: icon)
            Text(title)
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(Theme.text)
            Spacer(minLength: 8)
            Text(value)
                .font(.system(size: 14))
                .foregroundStyle(Theme.text3)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(minHeight: 52)
    }

    private func pathRow(_ title: String, _ path: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(Theme.text)
            Text(path)
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(Theme.text3)
                .textSelection(.enabled)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }

    private var appVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—"
    }

    private var wsStatusColor: Color {
        switch store.wsState {
        case .connected: return Theme.ok
        case .connecting, .reconnecting: return Theme.warn
        case .disconnected: return Theme.bad
        }
    }

    private var serverHeroStatusText: String {
        switch store.wsState {
        case .connected:
            switch store.route {
            case .lan:
                return L("Подключено напрямую по Wi-Fi", "Connected directly over Wi-Fi")
            case .tunnel:
                return L("Подключено через туннель", "Connected through the tunnel")
            case nil:
                return L("Подключено", "Connected")
            }
        case .connecting:
            return L("Подключение…", "Connecting…")
        case .reconnecting:
            return L("Переподключение…", "Reconnecting…")
        case .disconnected:
            return L("Нет соединения", "No connection")
        }
    }
}

private extension View {
    func settingsCard() -> some View {
        background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }
}

// MARK: - Plugins & skills (view only)

/// Плагины и навыки по аккаунтам. Список спрашивается у CLI на ПК, это долго, поэтому по нажатию.
private struct PluginsSection: View {
    @EnvironmentObject private var store: AppStore

    @State private var accounts: [AccountPlugins]?
    @State private var loading = false
    @State private var errorText: String?
    @State private var openSkills: Set<String> = []

    var body: some View {
        VStack(spacing: 0) {
            SheetSectionLabel(title: L("Плагины и навыки", "Plugins and skills"))
            VStack(spacing: 0) {
                Button {
                    Task { await load() }
                } label: {
                    HStack(spacing: 12) {
                        SheetLeadingBadge(systemImage: "puzzlepiece.extension", background: Theme.purple, foreground: .white)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(accounts == nil ? L("Показать", "Show") : L("Обновить", "Refresh"))
                                .font(.system(size: 15, weight: .medium))
                                .foregroundStyle(Theme.text)
                            Text(L("Только просмотр. Навыки между аккаунтами ПК синхронизирует сам при запуске.", "View only. The computer syncs skills between accounts on startup."))
                                .font(.system(size: 12.5))
                                .foregroundStyle(Theme.text3)
                                .multilineTextAlignment(.leading)
                        }
                        Spacer(minLength: 8)
                        if loading {
                            SpinningRing(color: Theme.text2, size: 16, lineWidth: 2)
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .frame(minHeight: 52)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(loading)

                if let errorText {
                    SheetGroupDivider()
                    Text(errorText)
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.bad)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(14)
                }

                ForEach(accounts ?? []) { account in
                    SheetGroupDivider()
                    accountBlock(account)
                }
            }
            .settingsCard()
        }
    }

    private func accountBlock(_ account: AccountPlugins) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ProviderIconView(provider: account.provider, size: 20, cornerRadius: 6)
                Text(account.label.isEmpty ? account.provider.displayName : account.label)
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundStyle(Theme.text)
                Spacer()
            }

            if let error = account.error {
                Text(error)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.bad)
            } else if account.plugins.isEmpty {
                Text(L("Плагинов нет", "No plugins"))
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text3)
            }

            ForEach(account.plugins) { plugin in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(plugin.version.isEmpty ? plugin.name : "\(plugin.name) · \(plugin.version)")
                            .font(.system(size: 13.5))
                            .foregroundStyle(Theme.text)
                        if !plugin.note.isEmpty {
                            Text(plugin.note)
                                .font(.system(size: 12))
                                .foregroundStyle(Theme.text3)
                        }
                    }
                    Spacer(minLength: 8)
                    Text(plugin.builtin ? L("встроенный", "built-in") : (plugin.enabled ? L("включён", "on") : L("выключен", "off")))
                        .font(.system(size: 11.5))
                        .foregroundStyle(plugin.enabled ? Theme.ok : Theme.text3)
                }
            }

            if let skills = account.skills, !skills.isEmpty {
                let open = openSkills.contains(account.id)
                Button {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        if open {
                            openSkills.remove(account.id)
                        } else {
                            openSkills.insert(account.id)
                        }
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: open ? "chevron.down" : "chevron.right")
                            .font(.system(size: 10, weight: .semibold))
                        Text(L("Навыки: \(skills.count)", "Skills: \(skills.count)"))
                            .font(.system(size: 12.5))
                        Spacer()
                    }
                    .foregroundStyle(Theme.text2)
                    .frame(minHeight: 30)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)

                if open {
                    Text(skills.joined(separator: "\n"))
                        .font(.system(size: 12.5))
                        .foregroundStyle(Theme.text3)
                        .textSelection(.enabled)
                }
            }
        }
        .padding(14)
    }

    private func load() async {
        loading = true
        defer { loading = false }
        do {
            accounts = try await store.apiClient.fetchPlugins()
            errorText = nil
        } catch {
            errorText = error.localizedDescription
        }
    }
}
