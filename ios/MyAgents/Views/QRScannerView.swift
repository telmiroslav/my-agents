import AVFoundation
import SwiftUI
import UIKit

enum PairURIParser {
    static func parse(_ raw: String) -> (url: String, code: String)? {
        guard let components = URLComponents(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              components.scheme?.lowercased() == "myagents",
              components.host?.lowercased() == "pair",
              let queryItems = components.queryItems else {
            return nil
        }
        let serverURL = queryItems.first(where: { $0.name == "url" })?.value ?? ""
        let code = queryItems.first(where: { $0.name == "code" })?.value ?? ""
        guard !serverURL.isEmpty, !code.isEmpty else { return nil }
        return (serverURL, code)
    }
}

struct QRScannerOverlay: View {
    @Environment(\.appLanguage) private var _lang
    let onScanned: (String) -> Void
    let onClose: () -> Void

    @State private var authStatus = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var laserDown = false

    var body: some View {
        let _ = _lang
        ZStack {
            Theme.bg.ignoresSafeArea()

            switch authStatus {
            case .authorized:
                QRScannerRepresentable { code in
                    onScanned(code)
                }
                .ignoresSafeArea()
                scannerOverlay
            case .notDetermined:
                VStack(spacing: 14) {
                    SpinningRing(color: Theme.text2, size: 28, lineWidth: 2.5)
                    Text(L("Запрос доступа к камере…", "Requesting camera access…"))
                        .font(.system(size: 14.5))
                        .foregroundStyle(Theme.text2)
                }
                .task {
                    let granted = await AVCaptureDevice.requestAccess(for: .video)
                    authStatus = granted ? .authorized : .denied
                }
            case .denied, .restricted:
                VStack(spacing: 16) {
                    Image(systemName: "camera.fill")
                        .font(.system(size: 44))
                        .foregroundStyle(Theme.text2)
                    Text(L("Нет доступа к камере", "No camera access"))
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(Theme.text)
                    Text(L("Разрешите доступ к камере в Настройках iOS, чтобы отсканировать QR-код с компьютера.", "Allow camera access in iOS Settings to scan the QR code from the computer."))
                        .font(.system(size: 14))
                        .foregroundStyle(Theme.text2)
                        .multilineTextAlignment(.center)
                        .padding(.horizontal, 32)
                    Button {
                        if let url = URL(string: UIApplication.openSettingsURLString) {
                            UIApplication.shared.open(url)
                        }
                    } label: {
                        Text(L("Открыть Настройки", "Open Settings"))
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundStyle(Theme.onAccent)
                            .padding(.horizontal, 22)
                            .frame(height: 46)
                            .background(Theme.accent, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                    }
                    .buttonStyle(.plain)
                }
            @unknown default:
                EmptyView()
            }

            // Custom glassy top header (no NavigationStack)
            VStack {
                HStack {
                    Button(action: onClose) {
                        Image(systemName: "xmark")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundStyle(.white)
                            .frame(width: 38, height: 38)
                            .background(Color.black.opacity(0.45), in: Circle())
                    }
                    .buttonStyle(.plain)

                    Spacer()

                    Text(L("Сканировать QR", "Scan QR"))
                        .font(.system(size: 16.5, weight: .semibold))
                        .foregroundStyle(.white)

                    Spacer()

                    Spacer().frame(width: 38)
                }
                .padding(.horizontal, 16)
                .padding(.top, 10)

                Spacer()
            }
        }
        .transition(.move(edge: .bottom).combined(with: .opacity))
        .onAppear {
            withAnimation(.easeInOut(duration: 2.0).repeatForever(autoreverses: true)) {
                laserDown = true
            }
        }
    }

    private var scannerOverlay: some View {
        VStack {
            Spacer()

            ZStack {
                ViewfinderCorners(color: .white)
                    .padding(8)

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
                    .padding(.horizontal, 18)
                    .offset(y: laserDown ? 102 : -102)
            }
            .frame(width: 244, height: 244)

            Spacer()

            Text(L("Наведите камеру на QR-код в окне my-agents на ПК", "Point the camera at the QR code in My Agents on the computer"))
                .font(.system(size: 13.5, weight: .medium))
                .foregroundStyle(.white)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(Color.black.opacity(0.62), in: Capsule())
                .padding(.bottom, 36)
        }
    }
}

private struct QRScannerRepresentable: UIViewControllerRepresentable {
    let onCode: (String) -> Void

    func makeUIViewController(context: Context) -> QRScannerController {
        let vc = QRScannerController()
        vc.onCode = onCode
        return vc
    }

    func updateUIViewController(_ uiViewController: QRScannerController, context: Context) {}
}

private final class QRScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var onCode: ((String) -> Void)?

    private let session = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "com.myagents.qrscanner")
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var didEmit = false

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        setupCamera()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        sessionQueue.async { [weak self] in
            guard let self, !self.session.isRunning else { return }
            self.session.startRunning()
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        sessionQueue.async { [weak self] in
            guard let self, self.session.isRunning else { return }
            self.session.stopRunning()
        }
    }

    private func setupCamera() {
        guard let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device),
              session.canAddInput(input) else {
            return
        }
        session.addInput(input)

        let output = AVCaptureMetadataOutput()
        guard session.canAddOutput(output) else { return }
        session.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = [.qr]

        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.videoGravity = .resizeAspectFill
        preview.frame = view.bounds
        view.layer.addSublayer(preview)
        previewLayer = preview
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard !didEmit,
              let obj = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              obj.type == .qr,
              let raw = obj.stringValue else {
            return
        }
        didEmit = true
        let generator = UINotificationFeedbackGenerator()
        generator.notificationOccurred(.success)
        sessionQueue.async { [weak self] in
            self?.session.stopRunning()
        }
        onCode?(raw)
    }
}
