import CryptoKit
import Foundation

struct DiscoveredTunnel: Equatable {
    let url: String
    let lan: [String]
    let timestamp: UInt64
}

/// Получает и расшифровывает актуальный адрес встроенного HTTPS-туннеля ПК и его адреса
/// в локальной сети (`ip:порт`) из приватного канала обнаружения (ChaCha20-Poly1305 через CryptoKit).
/// Сам туннель видит только зашифрованные байты: всё внутри ещё раз зашифровано ключами ПК и телефона.
enum TunnelDiscovery {
    private static let discoveryBase = "https://ntfy.sh"

    private struct NtfyLine: Decodable {
        let event: String?
        let message: String?
    }

    private struct Payload: Decodable {
        let url: String
        let lan: [String]?
        let ts: UInt64?
    }

    static func resolve(topic: String, keyHex: String) async -> DiscoveredTunnel? {
        let trimmedTopic = topic.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTopic.isEmpty,
              let keyData = decodeHex(keyHex),
              keyData.count == 32,
              let endpoint = URL(string: "\(discoveryBase)/\(trimmedTopic)/json?poll=1&since=12h") else {
            return nil
        }

        var request = URLRequest(url: endpoint)
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        request.cachePolicy = .reloadIgnoringLocalAndRemoteCacheData

        guard let (data, response) = try? await URLSession.shared.data(for: request),
              let http = response as? HTTPURLResponse,
              (200...299).contains(http.statusCode),
              let text = String(data: data, encoding: .utf8) else {
            return nil
        }

        let symKey = SymmetricKey(data: keyData)
        let decoder = JSONDecoder()

        let lines = text.split(whereSeparator: \.isNewline)
        for line in lines.reversed() {
            guard let lineData = line.data(using: .utf8),
                  let entry = try? decoder.decode(NtfyLine.self, from: lineData),
                  entry.event == "message",
                  let msg = entry.message?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !msg.isEmpty,
                  let combined = Data(base64Encoded: msg),
                  let box = try? ChaChaPoly.SealedBox(combined: combined),
                  let plaintext = try? ChaChaPoly.open(box, using: symKey),
                  let payload = try? decoder.decode(Payload.self, from: plaintext) else {
                continue
            }

            let normalized = APIClient.normalizeBaseURL(payload.url)
            if !normalized.isEmpty {
                return DiscoveredTunnel(
                    url: normalized,
                    lan: payload.lan ?? [],
                    timestamp: payload.ts ?? 0
                )
            }
        }

        return nil
    }

    private static func decodeHex(_ hex: String) -> Data? {
        let chars = Array(hex.trimmingCharacters(in: .whitespacesAndNewlines))
        guard chars.count % 2 == 0, !chars.isEmpty else { return nil }
        var out = Data(capacity: chars.count / 2)
        var i = 0
        while i < chars.count {
            let pair = String(chars[i...i + 1])
            guard let byte = UInt8(pair, radix: 16) else { return nil }
            out.append(byte)
            i += 2
        }
        return out
    }
}
