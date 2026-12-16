#if DEBUG
import CryptoKit
import Foundation

/// Запуск из UI-тестов (только отладочная сборка): `-uitest YES` забывает прошлое, а
/// `-uitestServer 127.0.0.1:18787` привязывает приложение к тестовому серверу без QR.
/// Ключи выдуманные и совпадают с `ui_fixture_server`: у ПК секрет 0x11…, у телефона 0x22….
enum UITestSupport {
    static let serverSecret = Data(repeating: 0x11, count: 32)
    static let phoneSecret = Data(repeating: 0x22, count: 32)

    static func prepare() {
        let defaults = UserDefaults.standard
        guard defaults.bool(forKey: "uitest") else { return }

        let keychain = KeychainStore()
        keychain.clearCredentials()
        // Настройки возвращаются к начальным: в том числе язык, русский по умолчанию.
        for key in defaults.dictionaryRepresentation().keys where key.hasPrefix("myagents.") {
            defaults.removeObject(forKey: key)
        }
        guard let raw = defaults.string(forKey: "uitestServer"),
              let server = try? Curve25519.KeyAgreement.PrivateKey(rawRepresentation: serverSecret) else {
            return
        }
        let host = raw
            .replacingOccurrences(of: "http://", with: "")
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard PairingLink.isLANHost(host) else { return }
        keychain.saveCredentials(StoredCredentials(
            serverKey: server.publicKey.rawRepresentation,
            phoneKey: phoneSecret,
            deviceId: "uitest",
            serverName: "UI test",
            lanHosts: [host],
            tunnelURL: nil,
            discoveryTopic: nil,
            discoveryKey: nil
        ))
    }
}
#endif
