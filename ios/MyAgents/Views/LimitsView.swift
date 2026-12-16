import SwiftUI
import UIKit

// MARK: - Pool

/// Общие лимиты провайдера по всем его аккаунтам — те же правила, что в правой панели на ПК.
struct ProviderPool {
    let provider: Provider
    let accounts: [RemoteAccountLimit]
    /// Аккаунты, в которые выполнен вход.
    let logged: Int
    /// Из них не упёрлись в лимит.
    let free: Int
    /// Antigravity: у скольких ещё есть лимит Claude/GPT.
    let freeThirdParty: Int
    /// Средняя загрузка по аккаунтам и ближайший сброс.
    let limits: [RemoteLimit]

    init(_ block: RemoteProviderLimits) {
        provider = block.provider
        accounts = block.accounts
        let signedIn = block.accounts.filter { $0.loggedIn == true }
        logged = signedIn.count
        free = signedIn.filter { !$0.exhausted }.count
        freeThirdParty = block.provider == .gemini ? signedIn.filter { !$0.exhaustedThirdParty }.count : 0

        var order: [String] = []
        var sums: [String: (sum: Double, count: Int, reset: String?)] = [:]
        for account in signedIn {
            for limit in account.limits {
                if !order.contains(limit.label) {
                    order.append(limit.label)
                }
                var entry = sums[limit.label] ?? (0, 0, nil)
                entry.sum += limit.usedPct
                entry.count += 1
                if let raw = limit.resetsAt, let date = DateFormatting.parse(raw) {
                    if let current = entry.reset.flatMap(DateFormatting.parse), current <= date {
                        // уже есть более ранний сброс
                    } else {
                        entry.reset = raw
                    }
                }
                sums[limit.label] = entry
            }
        }
        limits = order.compactMap { label in
            guard let entry = sums[label], entry.count > 0 else { return nil }
            return RemoteLimit(label: label, usedPct: entry.sum / Double(entry.count), resetsAt: entry.reset)
        }
    }

    /// Короткое состояние рядом с названием провайдера.
    var status: (text: String, color: Color) {
        if logged == 0 {
            return (L("нет входа", "not signed in"), Theme.text3)
        }
        if free == 0 && provider == .gemini && freeThirdParty > 0 {
            return (L("Gemini исчерпан · Claude/GPT есть", "Gemini used up · Claude/GPT left"), Theme.warn)
        }
        if free == 0 {
            return (L("всё исчерпано", "all used up"), Theme.bad)
        }
        return (L("доступно \(free) из \(logged)", "available \(free) of \(logged)"), Theme.text2)
    }
}

/// Полоса загрузки лимита или контекста: цвет зависит от заполнения.
struct LimitBar: View {
    let pct: Double
    var height: CGFloat = 6

    private var clamped: Double { min(100, max(0, pct)) }

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.surface3)
                Capsule()
                    .fill(clamped >= 90 ? Theme.bad : (clamped >= 65 ? Theme.warn : Theme.ok))
                    .frame(width: geo.size.width * CGFloat(clamped / 100))
            }
        }
        .frame(height: height)
    }
}

// MARK: - Sheet

struct LimitsSheetContent: View {
    @EnvironmentObject private var store: AppStore
    @State private var openDetails: Set<Provider> = []

    /// Провайдер открытого чата идёт первым.
    private var pools: [ProviderPool] {
        let current = store.currentPick.provider
        let blocks = store.snapshot?.limits ?? []
        let ordered = blocks.filter { $0.provider == current } + blocks.filter { $0.provider != current }
        return ordered.map(ProviderPool.init)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let chat = store.activeChat, store.selectedChatRef != nil {
                SheetSectionLabel(title: L("Контекст чата", "Chat context"))
                contextCard(chat)
            }

            if pools.isEmpty {
                VStack(spacing: 10) {
                    Image(systemName: "gauge.medium")
                        .font(.system(size: 36))
                        .foregroundStyle(Theme.text3)
                    Text(L("Нет данных о лимитах", "No limit data"))
                        .font(.system(size: 14.5))
                        .foregroundStyle(Theme.text2)
                }
                .frame(maxWidth: .infinity)
                .padding(.vertical, 36)
            } else {
                SheetSectionLabel(title: L("Общие по всем аккаунтам", "Shared across all accounts"))
                ForEach(pools, id: \.provider) { pool in
                    poolCard(pool)
                }
            }

            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                Task { await store.refreshLimits() }
            } label: {
                Label(L("Обновить все", "Refresh all"), systemImage: "arrow.clockwise")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(SoftButtonStyle())
            .padding(.top, 4)
        }
    }

    private func contextCard(_ chat: RemoteChatDetail) -> some View {
        let provider = chat.provider ?? .claude
        let used = chat.context?.first ?? 0
        let size = (chat.context?.count ?? 0) > 1 ? chat.context![1] : 0
        let pct = size > 0 ? Double(used) / Double(size) * 100 : 0

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ProviderIconView(provider: provider, size: 22, cornerRadius: 7)
                Text(store.snapshot?.modelName(provider, chat.model) ?? provider.displayName)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Spacer(minLength: 8)
                if chat.running {
                    SpinningRing(color: Theme.accent, size: 13, lineWidth: 1.8)
                }
                if size > 0 {
                    Text("\(Int(pct.rounded()))%")
                        .font(.system(size: 18))
                        .foregroundStyle(Theme.text)
                        .monospacedDigit()
                }
            }
            LimitBar(pct: pct)
            if size > 0 {
                Text(L("\(kilo(used)) из \(kilo(size)) токенов", "\(kilo(used)) of \(kilo(size)) tokens"))
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.text3)
                if pct >= 80 {
                    Text(L("Скоро агент сожмёт контекст сам", "The agent will compact context soon"))
                        .font(.system(size: 12))
                        .foregroundStyle(Theme.warn)
                }
            } else if used > 0 {
                Text(L("\(kilo(used)) токенов · размер окна узнаю после ответа", "\(kilo(used)) tokens · window size appears after reply"))
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.text3)
            } else {
                Text(L("Появится после первого ответа агента", "Appears after the agent's first reply"))
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.text3)
            }
        }
        .padding(14)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    private func poolCard(_ pool: ProviderPool) -> some View {
        let open = openDetails.contains(pool.provider)
        let status = pool.status

        return VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 8) {
                ProviderIconView(provider: pool.provider, size: 24, cornerRadius: 7)
                Text(pool.provider.displayName)
                    .font(.system(size: 15.5, weight: .semibold))
                    .foregroundStyle(Theme.text)
                Text(status.text)
                    .font(.system(size: 12))
                    .foregroundStyle(status.color)
                    .lineLimit(1)
                Spacer(minLength: 0)
            }

            if pool.logged == 0 {
                Text(L("Войди хотя бы в один аккаунт на ПК", "Sign in to at least one account on the computer"))
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text3)
            } else if pool.limits.isEmpty {
                Text(L("Нет данных о лимитах", "No limit data"))
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text3)
            } else {
                ForEach(pool.limits) { limit in
                    limitRow(limit, resetPrefix: L("ближайший сброс", "next reset"))
                }
            }

            Button {
                withAnimation(.easeInOut(duration: 0.18)) {
                    if open {
                        openDetails.remove(pool.provider)
                    } else {
                        openDetails.insert(pool.provider)
                    }
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: open ? "chevron.down" : "chevron.right")
                        .font(.system(size: 10, weight: .semibold))
                    Text(L("По аккаунтам · вход \(pool.logged) из \(pool.accounts.count)", "By account · signed in \(pool.logged) of \(pool.accounts.count)"))
                        .font(.system(size: 12.5))
                    Spacer()
                }
                .foregroundStyle(Theme.text3)
                .frame(minHeight: 30)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if open {
                ForEach(pool.accounts) { account in
                    accountBlock(account, provider: pool.provider)
                }
            }
        }
        .padding(14)
        .background(Theme.surface, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    }

    private func accountBlock(_ account: RemoteAccountLimit, provider: Provider) -> some View {
        let details = [account.who, account.plan]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
            .joined(separator: " · ")

        return VStack(alignment: .leading, spacing: 6) {
            SheetGroupDivider()
            HStack(spacing: 6) {
                Text(account.label.isEmpty ? provider.displayName : account.label)
                    .font(.system(size: 13.5, weight: .medium))
                    .foregroundStyle(Theme.text)
                if account.exhausted {
                    Text(L("лимит исчерпан", "limit reached"))
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.bad)
                } else if account.loggedIn == false {
                    Text(L("нет входа", "not signed in"))
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.text3)
                }
                Spacer(minLength: 0)
            }
            if !details.isEmpty {
                Text(details)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.text3)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            ForEach(account.limits) { limit in
                limitRow(limit, resetPrefix: L("сброс", "resets"))
            }
        }
    }

    private func limitRow(_ limit: RemoteLimit, resetPrefix: String) -> some View {
        let reset = limit.resetsAt.map { DateFormatting.shortTimestamp($0) } ?? ""

        return VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(limit.label)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text2)
                Spacer(minLength: 8)
                Text("\(Int(limit.usedPct.rounded()))%")
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.text)
                    .monospacedDigit()
            }
            LimitBar(pct: limit.usedPct)
            if !reset.isEmpty {
                Text("\(resetPrefix) \(reset)")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.text3)
            }
        }
    }

    private func kilo(_ n: UInt64) -> String {
        if n >= 1_000_000 {
            return String(format: "%.1fM", Double(n) / 1e6)
        }
        if n >= 1000 {
            return String(format: "%.0fk", Double(n) / 1e3)
        }
        return "\(n)"
    }
}
