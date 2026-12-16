import Foundation
import Security

struct StoredCredentials: Equatable {
    var serverURL: String
    var token: String
    var deviceId: String
    var serverName: String
    var discoveryTopic: String?
    var discoveryKey: String?
}

final class KeychainStore {
    private let service = "com.myagents.ios.credentials"

    private enum Key: String {
        case serverURL = "server_url"
        case token = "bearer_token"
        case deviceId = "device_id"
        case serverName = "server_name"
        case discoveryTopic = "discovery_topic"
        case discoveryKey = "discovery_key"
    }

    func loadCredentials() -> StoredCredentials? {
        guard
            let url = read(key: .serverURL), !url.isEmpty,
            let token = read(key: .token), !token.isEmpty
        else {
            return nil
        }
        let deviceId = read(key: .deviceId) ?? ""
        let serverName = read(key: .serverName) ?? "My Agents"
        let discoveryTopic = read(key: .discoveryTopic)
        let discoveryKey = read(key: .discoveryKey)
        return StoredCredentials(
            serverURL: url,
            token: token,
            deviceId: deviceId,
            serverName: serverName,
            discoveryTopic: discoveryTopic,
            discoveryKey: discoveryKey
        )
    }

    func saveCredentials(_ creds: StoredCredentials) {
        save(creds.serverURL, forKey: .serverURL)
        save(creds.token, forKey: .token)
        save(creds.deviceId, forKey: .deviceId)
        save(creds.serverName, forKey: .serverName)
        if let topic = creds.discoveryTopic, !topic.isEmpty {
            save(topic, forKey: .discoveryTopic)
        } else {
            delete(key: .discoveryTopic)
        }
        if let key = creds.discoveryKey, !key.isEmpty {
            save(key, forKey: .discoveryKey)
        } else {
            delete(key: .discoveryKey)
        }
    }

    func clearCredentials() {
        delete(key: .serverURL)
        delete(key: .token)
        delete(key: .deviceId)
        delete(key: .serverName)
        delete(key: .discoveryTopic)
        delete(key: .discoveryKey)
    }

    private func save(_ value: String, forKey key: Key) {
        let data = Data(value.utf8)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.rawValue
        ]
        SecItemDelete(query as CFDictionary)

        var attrs = query
        attrs[kSecValueData as String] = data
        attrs[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        SecItemAdd(attrs as CFDictionary, nil)
    }

    private func read(key: Key) -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.rawValue,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess, let data = result as? Data else {
            return nil
        }
        return String(data: data, encoding: .utf8)
    }

    private func delete(key: Key) {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key.rawValue
        ]
        SecItemDelete(query as CFDictionary)
    }
}
