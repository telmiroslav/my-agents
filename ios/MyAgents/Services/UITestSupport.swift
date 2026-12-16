#if DEBUG
import Foundation

/// Запуск из UI-тестов (только отладочная сборка): `-uitest YES` забывает прошлое, а
/// `-uitestServer` и `-uitestToken` привязывают приложение к тестовому серверу без QR.
enum UITestSupport {
    static func prepare() {
        let defaults = UserDefaults.standard
        guard defaults.bool(forKey: "uitest") else { return }

        let keychain = KeychainStore()
        keychain.clearCredentials()
        // Настройки возвращаются к начальным: в том числе язык, русский по умолчанию.
        for key in defaults.dictionaryRepresentation().keys where key.hasPrefix("myagents.") {
            defaults.removeObject(forKey: key)
        }
        if let server = defaults.string(forKey: "uitestServer"), let token = defaults.string(forKey: "uitestToken") {
            keychain.saveCredentials(StoredCredentials(
                serverURL: server,
                token: token,
                deviceId: "uitest",
                serverName: "UI test",
                discoveryTopic: nil,
                discoveryKey: nil
            ))
        }
    }
}
#endif
