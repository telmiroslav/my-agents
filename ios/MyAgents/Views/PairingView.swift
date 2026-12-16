import SwiftUI

struct PairingView: View {
    @EnvironmentObject private var store: AppStore
    @Binding var incomingURL: URL?

    @State private var serverURL = ""
    @State private var pairingCode = ""
    @State private var showScanner = false
    @State private var isConnecting = false
    @State private var isCheckingHealth = false
    @State private var statusMessage: String?
    @State private var statusIsError = false
    @State private var scanLaserDown = false

    var body: some View {
        ZStack {
            Theme.bg.ignoresSafeArea()

            ScrollView(showsIndicators: false) {
                VStack(spacing: 0) {
                    AppLogoView(size: 84, cornerRadius: 24)
                        .padding(.top, 20)
                        .padding(.bottom, 18)

                    Text(L("Привязка к ПК", "Pair with the computer"))
                        .font(.system(size: 28, weight: .bold))
                        .tracking(-0.4)
                        .foregroundStyle(Theme.text)

                    Text(L("Открой My Agents на компьютере → Настройки → Удалённый доступ и отсканируй QR-код", "Open My Agents on the computer → Settings → Remote access and scan the QR code"))
                        .font(.system(size: 15))
                        .foregroundStyle(Theme.text3)
                        .multilineTextAlignment(.center)
                        .lineSpacing(3)
                        .padding(.top, 10)
                        .padding(.horizontal, 8)

                    // Visual animated viewfinder card (tapping opens camera scanner)
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        withAnimation(.easeOut(duration: 0.22)) {
                            showScanner = true
                        }
                    } label: {
                        viewfinderCard
                    }
                    .buttonStyle(.plain)
                    .padding(.top, 24)
                    .padding(.bottom, 20)

                    // Primary Scan Button
                    Button {
                        UIImpactFeedbackGenerator(style: .light).impactOccurred()
                        withAnimation(.easeOut(duration: 0.22)) {
                            showScanner = true
                        }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "qrcode.viewfinder")
                                .font(.system(size: 17, weight: .semibold))
                            Text(L("Сканировать QR", "Scan QR"))
                                .font(.system(size: 15, weight: .semibold))
                        }
                        .foregroundStyle(Theme.onAccent)
                        .frame(maxWidth: 300)
                        .frame(height: 48)
                        .background(Theme.accent, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    }
                    .buttonStyle(.plain)

                    Text(L("или введи адрес и код вручную", "or enter the address and code manually"))
                        .font(.system(size: 13))
                        .foregroundStyle(Theme.text3)
                        .padding(.top, 22)
                        .padding(.bottom, 12)

                    manualForm
                        .frame(maxWidth: 320)
                }
                .padding(.horizontal, 24)
                .padding(.bottom, 34)
                .frame(maxWidth: .infinity)
            }
            .scrollDismissesKeyboard(.interactively)

            if showScanner {
                QRScannerOverlay(
                    onScanned: { rawCode in
                        withAnimation(.easeOut(duration: 0.2)) {
                            showScanner = false
                        }
                        handleScannedString(rawCode)
                    },
                    onClose: {
                        withAnimation(.easeOut(duration: 0.2)) {
                            showScanner = false
                        }
                    }
                )
            }
        }
        .onChange(of: incomingURL) { _, url in
            guard let url else { return }
            handleScannedString(url.absoluteString)
            incomingURL = nil
        }
        .onAppear {
            withAnimation(.easeInOut(duration: 2.2).repeatForever(autoreverses: true)) {
                scanLaserDown = true
            }
            if let url = incomingURL {
                handleScannedString(url.absoluteString)
                incomingURL = nil
            }
        }
    }

    private var viewfinderCard: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 28, style: .continuous)
                .fill(
                    RadialGradient(
                        colors: [Color(hex: 0x2A2A27), Color(hex: 0x141413)],
                        center: UnitPoint(x: 0.5, y: 0.4),
                        startRadius: 10,
                        endRadius: 160
                    )
                )

            // Subtle decorative QR mosaic
            VStack(spacing: 14) {
                ForEach(0..<4, id: \.self) { row in
                    HStack(spacing: 14) {
                        ForEach(0..<4, id: \.self) { col in
                            RoundedRectangle(cornerRadius: 3)
                                .fill(Color.white.opacity((row + col).isMultiple(of: 2) ? 0.12 : 0.04))
                                .frame(width: 18, height: 18)
                        }
                    }
                }
            }

            // Corner brackets
            ViewfinderCorners()
                .padding(18)

            // Animated green scan laser
            GeometryReader { geo in
                Rectangle()
                    .fill(
                        LinearGradient(
                            colors: [.clear, Theme.ok, .clear],
                            startPoint: .leading,
                            endPoint: .trailing
                        )
                    )
                    .frame(height: 2)
                    .shadow(color: Theme.ok, radius: 7)
                    .padding(.horizontal, 24)
                    .offset(y: scanLaserDown ? geo.size.height - 32 : 30)
            }
        }
        .frame(width: 240, height: 240)
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 28, style: .continuous)
                .stroke(Theme.line2, lineWidth: 0.5)
        )
    }

    private var manualForm: some View {
        VStack(spacing: 10) {
            TextField(L("Адрес сервера (https://… или http://…)", "Server address (https://… or http://…)"), text: $serverURL)
                .accessibilityIdentifier("pairURL")
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .font(.system(size: 14))
                .foregroundStyle(Theme.text)
                .padding(.horizontal, 14)
                .frame(height: 46)
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .stroke(Theme.line2, lineWidth: 0.5)
                )

            HStack(spacing: 8) {
                TextField("• • • • • •", text: $pairingCode)
                    .accessibilityIdentifier("pairCode")
                    .textInputAutocapitalization(.characters)
                    .autocorrectionDisabled()
                    .multilineTextAlignment(.center)
                    .font(.system(size: 16, weight: .medium, design: .monospaced))
                    .foregroundStyle(Theme.text)
                    .padding(.horizontal, 12)
                    .frame(height: 46)
                    .background(Theme.surface, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .stroke(Theme.line2, lineWidth: 0.5)
                    )

                Button {
                    Task { await pairNow() }
                } label: {
                    Group {
                        if isConnecting {
                            SpinningRing(color: Theme.text, size: 16, lineWidth: 2)
                        } else {
                            Text(L("Войти", "Sign in"))
                                .font(.system(size: 15, weight: .semibold))
                                .foregroundStyle(Theme.text)
                        }
                    }
                    .frame(width: 96, height: 46)
                    .background(Theme.surface3, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("pairButton")
                .disabled(isConnecting || serverURL.trimmingCharacters(in: .whitespaces).isEmpty || pairingCode.trimmingCharacters(in: .whitespaces).isEmpty)
            }

            if !serverURL.trimmingCharacters(in: .whitespaces).isEmpty {
                Button {
                    Task { await checkHealth() }
                } label: {
                    HStack(spacing: 6) {
                        if isCheckingHealth {
                            SpinningRing(color: Theme.text2, size: 13, lineWidth: 1.8)
                        } else {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 12))
                        }
                        Text(L("Проверить адрес", "Check the address"))
                            .font(.system(size: 13, weight: .medium))
                    }
                    .foregroundStyle(Theme.text2)
                    .padding(.top, 4)
                }
                .buttonStyle(.plain)
                .disabled(isCheckingHealth || isConnecting)
            }

            if let statusMessage {
                HStack(spacing: 8) {
                    Image(systemName: statusIsError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                    Text(statusMessage)
                        .font(.system(size: 13))
                        .multilineTextAlignment(.leading)
                }
                .foregroundStyle(statusIsError ? Theme.bad : Theme.ok)
                .padding(.top, 6)
            }
        }
    }

    private func handleScannedString(_ raw: String) {
        if let parsed = PairURIParser.parse(raw) {
            serverURL = parsed.url
            pairingCode = parsed.code
            statusMessage = L("QR-код считан, подключаюсь…", "QR code read, connecting…")
            statusIsError = false
            Task { await pairNow() }
        } else {
            statusMessage = L("Неверный QR-код. Ожидается формат myagents://pair?url=...&code=...", "Wrong QR code. Expected myagents://pair?url=...&code=...")
            statusIsError = true
        }
    }

    private func checkHealth() async {
        isCheckingHealth = true
        statusMessage = nil
        defer { isCheckingHealth = false }

        do {
            let res = try await store.apiClient.checkHealth(baseURL: serverURL)
            statusIsError = !res.ok
            statusMessage = res.ok
                ? L("Сервер доступен: \(res.name) v\(res.version)", "Server is up: \(res.name) v\(res.version)")
                : L("Сервер ответил ошибкой", "The server replied with an error")
        } catch {
            statusIsError = true
            statusMessage = error.localizedDescription
        }
    }

    private func pairNow() async {
        isConnecting = true
        statusMessage = nil
        defer { isConnecting = false }

        do {
            try await store.pair(baseURL: serverURL, code: pairingCode)
        } catch {
            statusIsError = true
            statusMessage = error.localizedDescription
        }
    }
}

struct ViewfinderCorners: View {
    var color: Color = Color(hex: 0xF3F0E8)

    var body: some View {
        GeometryReader { geo in
            let w = geo.size.width
            let h = geo.size.height
            let len: CGFloat = 28
            let r: CGFloat = 12

            Path { p in
                // Top-left
                p.move(to: CGPoint(x: 0, y: len))
                p.addLine(to: CGPoint(x: 0, y: r))
                p.addQuadCurve(to: CGPoint(x: r, y: 0), control: CGPoint(x: 0, y: 0))
                p.addLine(to: CGPoint(x: len, y: 0))

                // Top-right
                p.move(to: CGPoint(x: w - len, y: 0))
                p.addLine(to: CGPoint(x: w - r, y: 0))
                p.addQuadCurve(to: CGPoint(x: w, y: r), control: CGPoint(x: w, y: 0))
                p.addLine(to: CGPoint(x: w, y: len))

                // Bottom-left
                p.move(to: CGPoint(x: 0, y: h - len))
                p.addLine(to: CGPoint(x: 0, y: h - r))
                p.addQuadCurve(to: CGPoint(x: r, y: h), control: CGPoint(x: 0, y: h))
                p.addLine(to: CGPoint(x: len, y: h))

                // Bottom-right
                p.move(to: CGPoint(x: w - len, y: h))
                p.addLine(to: CGPoint(x: w - r, y: h))
                p.addQuadCurve(to: CGPoint(x: w, y: h - r), control: CGPoint(x: w, y: h))
                p.addLine(to: CGPoint(x: w, y: h - len))
            }
            .stroke(color, style: StrokeStyle(lineWidth: 3, lineCap: .round, lineJoin: .round))
        }
    }
}
