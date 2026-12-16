import SwiftUI
import UIKit

/// Выбор провайдера, модели, уровня рассуждения и режима — те же пункты и подписи, что на ПК.
struct ModelPickerSheetContent: View {
    @EnvironmentObject private var store: AppStore
    @State private var pick: Pick
    @State private var showMore = false

    init(initialPick: Pick) {
        self._pick = State(initialValue: initialPick)
    }

    /// Только провайдеры, у которых на ПК есть аккаунты.
    private var providers: [Provider] {
        let withAccounts = (store.snapshot?.limits ?? []).filter { !$0.accounts.isEmpty }.map(\.provider)
        let list = Provider.allCases.filter { withAccounts.contains($0) || $0 == pick.provider }
        return withAccounts.isEmpty ? Provider.allCases : list
    }

    private func models(_ provider: Provider) -> [ModelInfo] {
        store.snapshot?.models(provider) ?? []
    }

    /// Новейшие модели и остальные под «Ещё модели».
    private func split(_ provider: Provider) -> (main: [ModelInfo], more: [ModelInfo]) {
        let all = models(provider)
        let mainIds = Set(store.snapshot?.catalogMain[provider.rawValue] ?? [])
        let main = all.filter { mainIds.contains($0.id) }
        if main.isEmpty { return (all, []) }
        return (main, all.filter { !mainIds.contains($0.id) })
    }

    private var selectedModel: ModelInfo? {
        let list = models(pick.provider)
        return list.first { $0.id == pick.model } ?? (pick.model == nil ? list.first : nil)
    }

    private var accountsNote: (text: String, color: Color)? {
        guard let block = store.snapshot?.limits.first(where: { $0.provider == pick.provider }) else { return nil }
        let ready = block.accounts.filter { $0.loggedIn == true }.count
        let free = block.accounts.filter { $0.loggedIn != false && !$0.exhausted }.count
        if ready == 0 { return (L("вход не выполнен", "not signed in"), Theme.warn) }
        if free == 0 { return (L("лимиты исчерпаны", "limits reached"), Theme.bad) }
        return (L("\(free) из \(block.accounts.count) акк.", "\(free) of \(block.accounts.count) acc."), Theme.text3)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            CustomSegmentedControl(
                options: providers.map {
                    SegmentedOption(value: $0, title: $0.displayName, iconAsset: Theme.providerAssetName($0))
                },
                selection: Binding(get: { pick.provider }, set: switchProvider)
            )

            modelSection
            effortSection
            modeSection
            extraSection
        }
        .onAppear {
            showMore = split(pick.provider).more.contains { $0.id == pick.model }
        }
    }

    // MARK: - Sections

    private var modelSection: some View {
        let groups = split(pick.provider)

        return VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                SheetSectionLabel(title: L("Модель · \(pick.provider.cliName)", "Model · \(pick.provider.cliName)"))
                Spacer()
                if let note = accountsNote {
                    Text(note.text)
                        .font(.system(size: 12))
                        .foregroundStyle(note.color)
                }
            }

            VStack(spacing: 0) {
                if groups.main.isEmpty {
                    Text(L("Список моделей ещё не получен", "Model list not loaded yet"))
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.text3)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 16)
                }
                ForEach(groups.main) { model in
                    modelRow(model)
                    SheetGroupDivider()
                }
                if !groups.more.isEmpty {
                    Button {
                        withAnimation(.easeInOut(duration: 0.18)) { showMore.toggle() }
                    } label: {
                        HStack {
                            Text(L("Ещё модели (\(groups.more.count))", "More models (\(groups.more.count))"))
                                .font(.system(size: 14))
                                .foregroundStyle(Theme.text2)
                            Spacer()
                            Image(systemName: showMore ? "chevron.up" : "chevron.down")
                                .font(.system(size: 11, weight: .semibold))
                                .foregroundStyle(Theme.text3)
                        }
                        .padding(.horizontal, 14)
                        .frame(minHeight: 46)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)

                    if showMore {
                        ForEach(groups.more) { model in
                            SheetGroupDivider()
                            modelRow(model)
                        }
                    }
                }
            }
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
    }

    private func modelRow(_ model: ModelInfo) -> some View {
        let isSelected = selectedModel?.id == model.id
        return optionRow(title: model.name, subtitle: model.description, selected: isSelected) {
            pick.model = model.id
            if let effort = pick.effort, model.efforts.contains(effort) {
                // уровень подходит и новой модели
            } else {
                pick.effort = model.defaultEffort
            }
            if !model.fast { pick.fast = false }
            apply()
        }
    }

    @ViewBuilder
    private var effortSection: some View {
        if let efforts = selectedModel?.efforts, !efforts.isEmpty {
            SheetSectionLabel(title: L("Уровень рассуждения", "Reasoning effort"))
            let current = pick.effort ?? selectedModel?.defaultEffort
            HStack(spacing: 6) {
                ForEach(efforts, id: \.self) { effort in
                    let on = current == effort
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        pick.effort = effort
                        apply()
                    } label: {
                        Text(effort)
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(on ? Theme.text : Theme.text2)
                            .lineLimit(1)
                            .minimumScaleFactor(0.7)
                            .frame(maxWidth: .infinity)
                            .frame(height: 38)
                            .background(on ? Theme.surface3 : Theme.surface, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 11, style: .continuous)
                                    .stroke(on ? Theme.line2 : Color.clear, lineWidth: 0.5)
                            )
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(on ? .isSelected : [])
                }
            }
        }
    }

    private var modeSection: some View {
        let modes = store.snapshot?.modeOptions(pick.provider) ?? Mode.options(for: pick.provider)
        let current = pick.mode.normalized(for: pick.provider)

        return VStack(alignment: .leading, spacing: 0) {
            SheetSectionLabel(title: L("\(pick.provider.cliName) · режим разрешений", "\(pick.provider.cliName) · permission mode"))
            VStack(spacing: 0) {
                ForEach(Array(modes.enumerated()), id: \.element) { index, mode in
                    if index > 0 { SheetGroupDivider() }
                    optionRow(title: mode.label(for: pick.provider), subtitle: mode.hint(for: pick.provider), selected: current == mode) {
                        pick.mode = mode
                        apply()
                    }
                    .accessibilityIdentifier("mode-\(mode.rawValue)")
                }
            }
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
    }

    @ViewBuilder
    private var extraSection: some View {
        let canUltra = pick.provider == .claude
        let canFast = selectedModel?.fast == true
        if canUltra || canFast {
            SheetSectionLabel(title: L("Дополнительно", "More"))
            VStack(spacing: 0) {
                if canUltra {
                    toggleRow(
                        title: "Ultracode",
                        subtitle: L("Claude сам раздаёт работу субагентам и ведёт её по шагам. Тратит лимит быстрее.", "Claude delegates work to subagents step by step. Uses limit faster."),
                        isOn: Binding(get: { pick.ultra }, set: { pick.ultra = $0; apply() })
                    )
                }
                if canFast {
                    if canUltra { SheetGroupDivider() }
                    toggleRow(
                        title: L("Быстрый режим", "Fast mode"),
                        subtitle: L("Codex: ответы примерно вдвое быстрее, но лимит расходуется сильнее.", "Codex: replies about twice as fast, using more of your limit."),
                        isOn: Binding(get: { pick.fast }, set: { pick.fast = $0; apply() })
                    )
                }
            }
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
    }

    // MARK: - Rows

    private func optionRow(title: String, subtitle: String, selected: Bool, action: @escaping () -> Void) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            action()
        } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.system(size: 15, weight: .medium))
                        .foregroundStyle(Theme.text)
                    if !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.system(size: 12.5))
                            .foregroundStyle(Theme.text3)
                            .multilineTextAlignment(.leading)
                    }
                }
                Spacer(minLength: 8)
                if selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Theme.accent)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 11)
            .frame(minHeight: 50)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func toggleRow(title: String, subtitle: String, isOn: Binding<Bool>) -> some View {
        HStack(spacing: 12) {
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
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }

    // MARK: - Changes

    private func switchProvider(_ provider: Provider) {
        guard provider != pick.provider else { return }
        let model = split(provider).main.first
        pick.provider = provider
        pick.model = model?.id
        if let effort = pick.effort, model?.efforts.contains(effort) == true {
            // уровень есть и у этой модели
        } else {
            pick.effort = model?.defaultEffort
        }
        pick.mode = store.snapshot?.modes[provider.rawValue]?.defaultMode ?? pick.mode.normalized(for: provider)
        if provider != .claude { pick.ultra = false }
        if model?.fast != true { pick.fast = false }
        showMore = false
        apply()
    }

    private func apply() {
        let updated = pick
        Task { await store.updatePick(updated) }
    }
}
