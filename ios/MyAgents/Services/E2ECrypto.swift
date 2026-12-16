import CryptoKit
import Foundation

/// Сквозное шифрование с ПК: зеркало `src/remote/e2e.rs` на CryptoKit.
///
/// Ключ ПК приходит из QR-кода камерой, мимо сети, поэтому подменить его по дороге нельзя.
/// На каждое соединение обе стороны берут одноразовые ключи, а общий секрет считается из четырёх
/// DH: так ответ ПК может расшифровать только этот телефон, а составить — только этот ПК.
/// Дальше каждое сообщение — ChaCha20-Poly1305 со своим счётчиком в каждом направлении.
enum E2E {
    static let magic = Data("MAE1".utf8)
    static let protocolLabel = Data("myagents-e2e-v1".utf8)
    static let keysInfo = Data("myagents-e2e-v1 keys".utf8)
    static let tagLength = 16

    enum RecordKind: UInt8 {
        /// Байты HTTP-запроса или ответа в потоке.
        case data = 1
        /// Отправитель закончил писать в поток.
        case end = 2
        /// Поток прерван.
        case reset = 3
        /// JSON-событие (поток 0).
        case event = 4
    }

    enum Failure: Error {
        case badHandshake
        case weakKey
        /// Ответил не тот ПК, чей ключ в QR-коде.
        case serverMismatch
        case decrypt
        case badRecord
    }

    /// Шифр одного направления: ключ и счётчик сообщений. Счётчик — это nonce, поэтому
    /// повтор, пропуск или перестановка сообщения не расшифруются.
    struct Cipher {
        private let key: SymmetricKey
        private(set) var counter: UInt64 = 0

        init(key: SymmetricKey) {
            self.key = key
        }

        private func nonce() throws -> ChaChaPoly.Nonce {
            var bytes = Data(count: 4)
            withUnsafeBytes(of: counter.littleEndian) { bytes.append(contentsOf: $0) }
            return try ChaChaPoly.Nonce(data: bytes)
        }

        mutating func seal(_ plaintext: Data, aad: Data = Data()) throws -> Data {
            let box = try ChaChaPoly.seal(plaintext, using: key, nonce: try nonce(), authenticating: aad)
            counter += 1
            return box.ciphertext + box.tag
        }

        mutating func open(_ sealed: Data, aad: Data = Data()) throws -> Data {
            guard sealed.count >= tagLength else { throw Failure.decrypt }
            let box = try ChaChaPoly.SealedBox(
                nonce: try nonce(),
                ciphertext: sealed.prefix(sealed.count - tagLength),
                tag: sealed.suffix(tagLength)
            )
            guard let plain = try? ChaChaPoly.open(box, using: key, authenticating: aad) else {
                throw Failure.decrypt
            }
            counter += 1
            return plain
        }
    }

    struct ClientHandshake {
        let ephemeral: Curve25519.KeyAgreement.PrivateKey
        let serverKey: Data
        /// Первое сообщение: `MAE1 ‖ одноразовый ключ ‖ постоянный ключ телефона`.
        let hello: Data
    }

    static func hello(
        phone: Curve25519.KeyAgreement.PrivateKey,
        serverKey: Data,
        ephemeral: Curve25519.KeyAgreement.PrivateKey = .init()
    ) -> ClientHandshake {
        var hello = magic
        hello.append(ephemeral.publicKey.rawRepresentation)
        hello.append(phone.publicKey.rawRepresentation)
        return ClientHandshake(ephemeral: ephemeral, serverKey: serverKey, hello: hello)
    }

    private static func dh(_ priv: Curve25519.KeyAgreement.PrivateKey, _ pub: Data) throws -> Data {
        let peer = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: pub)
        let shared = try priv.sharedSecretFromKeyAgreement(with: peer)
        let bytes = shared.withUnsafeBytes { Data($0) }
        // Ключ малого порядка даёт нулевой секрет, известный всем.
        guard bytes.contains(where: { $0 != 0 }) else { throw Failure.weakKey }
        return bytes
    }

    /// Проверяет ответ ПК и возвращает шифры отправки и приёма и `info` от ПК.
    static func finish(
        _ hs: ClientHandshake,
        phone: Curve25519.KeyAgreement.PrivateKey,
        reply: Data
    ) throws -> (send: Cipher, recv: Cipher, info: Data) {
        let reply = Data(reply)
        guard reply.count >= 4 + 32 + tagLength, reply.prefix(4) == magic else {
            throw Failure.badHandshake
        }
        let serverEphemeral = reply.subdata(in: 4..<36)
        var ikm = Data()
        ikm.append(try dh(hs.ephemeral, serverEphemeral))
        ikm.append(try dh(hs.ephemeral, hs.serverKey))
        ikm.append(try dh(phone, serverEphemeral))
        ikm.append(try dh(phone, hs.serverKey))

        var hasher = SHA256()
        hasher.update(data: protocolLabel)
        hasher.update(data: hs.serverKey)
        hasher.update(data: phone.publicKey.rawRepresentation)
        hasher.update(data: hs.ephemeral.publicKey.rawRepresentation)
        hasher.update(data: serverEphemeral)
        let transcript = Data(hasher.finalize())

        let okm = HKDF<SHA256>.deriveKey(
            inputKeyMaterial: SymmetricKey(data: ikm),
            salt: transcript,
            info: keysInfo,
            outputByteCount: 64
        ).withUnsafeBytes { Data($0) }
        let clientToServer = SymmetricKey(data: okm.prefix(32))
        let serverToClient = SymmetricKey(data: okm.suffix(32))

        var recv = Cipher(key: serverToClient)
        let info: Data
        do {
            info = try recv.open(reply.subdata(in: 36..<reply.count), aad: transcript)
        } catch {
            throw Failure.serverMismatch
        }
        return (Cipher(key: clientToServer), recv, info)
    }

    static func record(_ kind: RecordKind, stream: UInt32, payload: Data = Data()) -> Data {
        var out = Data([kind.rawValue])
        withUnsafeBytes(of: stream.bigEndian) { out.append(contentsOf: $0) }
        out.append(payload)
        return out
    }

    static func parseRecord(_ data: Data) -> (kind: UInt8, stream: UInt32, payload: Data)? {
        let data = Data(data)
        guard data.count >= 5 else { return nil }
        let stream = UInt32(data[1]) << 24 | UInt32(data[2]) << 16 | UInt32(data[3]) << 8 | UInt32(data[4])
        return (data[0], stream, data.subdata(in: 5..<data.count))
    }

    static func base64URLDecode(_ text: String) -> Data? {
        var s = text.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while s.count % 4 != 0 {
            s.append("=")
        }
        return Data(base64Encoded: s)
    }

    static func hex(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    static func fromHex(_ text: String) -> Data? {
        let chars = Array(text.trimmingCharacters(in: .whitespacesAndNewlines))
        guard chars.count % 2 == 0 else { return nil }
        var out = Data(capacity: chars.count / 2)
        var i = 0
        while i < chars.count {
            guard let byte = UInt8(String(chars[i...i + 1]), radix: 16) else { return nil }
            out.append(byte)
            i += 2
        }
        return out
    }
}

/// Содержимое QR-кода привязки:
/// `myagents://pair?v=2&k=<ключ ПК>&c=<код>&t=<поддомен туннеля>&l=<ip:порт,…>`.
struct PairingLink: Equatable {
    let serverKey: Data
    let code: String
    let tunnelURL: String?
    let lanHosts: [String]

    static func parse(_ raw: String) -> PairingLink? {
        guard let components = URLComponents(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              components.scheme?.lowercased() == "myagents",
              components.host?.lowercased() == "pair",
              let items = components.queryItems else {
            return nil
        }
        func value(_ name: String) -> String? {
            items.first(where: { $0.name == name })?.value?.trimmingCharacters(in: .whitespaces)
        }
        guard value("v") == "2",
              let key = value("k").flatMap(E2E.base64URLDecode), key.count == 32,
              let code = value("c"), !code.isEmpty else {
            return nil
        }
        let subdomainChars = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789-")
        let tunnel = value("t").flatMap { sub -> String? in
            guard !sub.isEmpty, sub.unicodeScalars.allSatisfy({ subdomainChars.contains($0) }) else { return nil }
            return "https://\(sub).trycloudflare.com"
        }
        let lan = (value("l") ?? "")
            .split(separator: ",")
            .map(String.init)
            .filter(isLANHost)
        return PairingLink(serverKey: key, code: code, tunnelURL: tunnel, lanHosts: lan)
    }

    /// `192.168.1.42:8787` — только цифры, точки и порт.
    static func isLANHost(_ host: String) -> Bool {
        let parts = host.split(separator: ":")
        guard parts.count == 2, let port = Int(parts[1]), (1...65535).contains(port) else { return false }
        let octets = parts[0].split(separator: ".")
        return octets.count == 4 && octets.allSatisfy { UInt8($0) != nil }
    }
}
