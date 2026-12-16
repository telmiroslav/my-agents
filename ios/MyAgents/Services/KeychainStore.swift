import CryptoKit
import Foundation
import Security

/// Всё, что нужно, чтобы связаться с ПК.
struct StoredCredentials: Equatable, Codable {
    /// Постоянный открытый ключ ПК из QR-кода (32 байта).
    var serverKey: Data
    /// Секретный ключ этого телефона (32 байта). Из Keychain не уходит ни в iCloud, ни в резервные копии.
    var phoneKey: Data
    var deviceId: String
    var serverName: String
    /// Адреса ПК в локальной сети вида `192.168.1.42:8787`.
    var lanHosts: [String]
    var tunnelURL: String?
    var discoveryTopic: String?
    var discoveryKey: String?

    var linkKeys: LinkKeys? {
        guard serverKey.count == 32,
              let phone = try? Curve25519.KeyAgreement.PrivateKey(rawRepresentation: phoneKey) else {
            return nil
        }
        return LinkKeys(serverKey: serverKey, phoneKey: phone)
    }

    var endpoints: LinkEndpoints {
        LinkEndpoints(lanHosts: lanHosts, tunnelURL: tunnelURL)
    }

    var discovery: (topic: String, key: String)? {
        guard let topic = discoveryTopic, !topic.isEmpty, let key = discoveryKey, !key.isEmpty else { return nil }
        return (topic, key)
    }
}

final class KeychainStore {
    private let service = "com.myagents.ios.credentials"
    private let account = "credentials_v2"
    /// Записи старых версий с токеном: к сквозному шифрованию они не подходят.
    private let legacyAccounts = ["server_url", "bearer_token", "device_id", "server_name", "discovery_topic", "discovery_key"]

    func loadCredentials() -> StoredCredentials? {
        guard let data = read(account: account),
              let creds = try? JSONDecoder().decode(StoredCredentials.self, from: data),
              creds.linkKeys != nil else {
            for legacy in legacyAccounts {
                delete(account: legacy)
            }
            return nil
        }
        return creds
    }

    func saveCredentials(_ creds: StoredCredentials) {
        guard let data = try? JSONEncoder().encode(creds) else { return }
        save(data, account: account)
    }

    func clearCredentials() {
        delete(account: account)
        for legacy in legacyAccounts {
            delete(account: legacy)
        }
    }

    private func save(_ data: Data, account: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account
        ]
        SecItemDelete(query as CFDictionary)

        var attrs = query
        attrs[kSecValueData as String] = data
        // Только это устройство: ключ телефона не попадёт в резервную копию и на другой iPhone.
        attrs[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(attrs as CFDictionary, nil)
    }

    private func read(account: String) -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess else { return nil }
        return result as? Data
    }

    private func delete(account: String) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account
        ]
        SecItemDelete(query as CFDictionary)
    }
}
