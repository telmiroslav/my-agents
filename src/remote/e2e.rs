//! Сквозное шифрование между ПК и телефоном.
//!
//! Всё, что идёт между ними (запросы, ответы, файлы, события), шифруется ключами, которые есть
//! только у этих двух устройств. Cloudflare, ntfy.sh, провайдер и соседи по Wi-Fi видят только
//! зашифрованные байты, поэтому дорога (туннель или локальная сеть) может быть любой.
//!
//! Ключи:
//! - у ПК постоянная пара X25519; открытый ключ телефон получает из QR-кода камерой, мимо сети,
//!   поэтому подменить его по дороге нельзя;
//! - у телефона своя постоянная пара X25519, ПК запоминает её открытую часть при привязке;
//! - на каждое соединение обе стороны создают одноразовые пары, так что записанный трафик
//!   нельзя расшифровать даже после кражи постоянных ключей.
//!
//! Рукопожатие (первые два сообщения WebSocket):
//! 1. телефон → ПК: `MAE1 ‖ CE ‖ CS` (одноразовый и постоянный открытые ключи телефона);
//! 2. ПК → телефон: `MAE1 ‖ SE ‖ AEAD(k_s2c, 0, info, aad = th)`.
//!
//! Общий секрет — четыре DH: `ee`, `es` (одноразовый телефона × постоянный ПК), `se` (одноразовый
//! ПК × постоянный телефона), `ss`. Ключи направлений — HKDF-SHA256 с солью `th`, где
//! `th = SHA256("myagents-e2e-v1" ‖ SS ‖ CS ‖ CE ‖ SE)`. Расшифровать ответ ПК может только тот,
//! у кого есть секрет телефона, а составить его — только тот, у кого есть секрет ПК.
//!
//! Дальше каждое сообщение WebSocket — `ChaCha20-Poly1305(ключ направления, счётчик)`,
//! nonce = 4 нулевых байта ‖ счётчик (u64, little-endian). Счётчик у каждого направления свой
//! и растёт на единицу: подмена, повтор и перестановка сообщений рвут соединение.
//!
//! Внутри сообщения — запись `тип (u8) ‖ поток (u32, big-endian) ‖ данные`. Поток — один
//! HTTP-запрос: телефон шлёт байты запроса и `END`, ПК отвечает байтами HTTP-ответа и `END`.
//! События (снимок состояния, чат, уведомления) идут записями `EVENT` в потоке 0.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

pub const MAGIC: [u8; 4] = *b"MAE1";
const PROTOCOL: &[u8] = b"myagents-e2e-v1";
const KEYS_INFO: &[u8] = b"myagents-e2e-v1 keys";
pub const CLIENT_HELLO_LEN: usize = 4 + 32 + 32;
pub const TAG_LEN: usize = 16;

/// Байты HTTP-запроса или ответа в потоке.
pub const REC_DATA: u8 = 1;
/// Отправитель закончил писать в поток.
pub const REC_END: u8 = 2;
/// Поток прерван.
pub const REC_RESET: u8 = 3;
/// JSON-событие (поток 0).
pub const REC_EVENT: u8 = 4;

/// Постоянная или одноразовая пара ключей X25519.
#[derive(Clone)]
pub struct KeyPair {
    secret: StaticSecret,
    public: [u8; 32],
}

impl KeyPair {
    pub fn generate() -> Self {
        Self::from_secret(rand::random())
    }

    pub fn from_secret(bytes: [u8; 32]) -> Self {
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    pub fn from_hex(hex: &str) -> Option<Self> {
        Some(Self::from_secret(parse_hex_32(hex)?))
    }

    pub fn secret_hex(&self) -> String {
        to_hex(&self.secret.to_bytes())
    }

    pub fn public(&self) -> [u8; 32] {
        self.public
    }

    /// `None`, если ключ собеседника слабый (точка малого порядка): такой DH даёт известный всем секрет.
    fn dh(&self, peer: &[u8; 32]) -> Option<[u8; 32]> {
        let shared = self.secret.diffie_hellman(&PublicKey::from(*peer));
        shared.was_contributory().then(|| shared.to_bytes())
    }
}

/// Шифр одного направления: ключ и счётчик сообщений.
pub struct Cipher {
    aead: ChaCha20Poly1305,
    counter: u64,
}

impl Cipher {
    pub fn new(key: [u8; 32]) -> Self {
        Self {
            aead: ChaCha20Poly1305::new(&key.into()),
            counter: 0,
        }
    }

    fn nonce(&self) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&self.counter.to_le_bytes());
        n
    }

    pub fn seal(&mut self, plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
        let nonce = self.nonce();
        self.counter += 1;
        self.aead
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: plaintext, aad })
            .expect("chacha20poly1305 encrypt")
    }

    /// `None` при любой подделке, повторе или пропуске сообщения.
    pub fn open(&mut self, ciphertext: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
        let nonce = self.nonce();
        let plain = self
            .aead
            .decrypt(Nonce::from_slice(&nonce), Payload { msg: ciphertext, aad })
            .ok()?;
        self.counter += 1;
        Some(plain)
    }
}

struct Derived {
    c2s: [u8; 32],
    s2c: [u8; 32],
    transcript: [u8; 32],
}

fn derive(dh: [[u8; 32]; 4], ss: &[u8; 32], cs: &[u8; 32], ce: &[u8; 32], se: &[u8; 32]) -> Derived {
    let mut h = Sha256::new();
    h.update(PROTOCOL);
    h.update(ss);
    h.update(cs);
    h.update(ce);
    h.update(se);
    let transcript: [u8; 32] = h.finalize().into();

    let mut ikm = [0u8; 128];
    for (i, part) in dh.iter().enumerate() {
        ikm[i * 32..(i + 1) * 32].copy_from_slice(part);
    }
    let hk = Hkdf::<Sha256>::new(Some(&transcript), &ikm);
    let mut okm = [0u8; 64];
    hk.expand(KEYS_INFO, &mut okm).expect("hkdf expand 64");
    let mut c2s = [0u8; 32];
    let mut s2c = [0u8; 32];
    c2s.copy_from_slice(&okm[..32]);
    s2c.copy_from_slice(&okm[32..]);
    Derived { c2s, s2c, transcript }
}

/// Итог рукопожатия на стороне ПК.
pub struct Accepted {
    /// Постоянный открытый ключ телефона: по нему ПК узнаёт привязанное устройство.
    pub client_key: [u8; 32],
    /// Второе сообщение рукопожатия, его нужно отправить телефону.
    pub reply: Vec<u8>,
    pub recv: Cipher,
    pub send: Cipher,
}

/// Принимает первое сообщение телефона. `info` уходит телефону зашифрованным во втором сообщении.
pub fn server_accept(server: &KeyPair, hello: &[u8], info: &[u8]) -> Result<Accepted, &'static str> {
    server_accept_with(server, hello, info, KeyPair::generate())
}

fn server_accept_with(server: &KeyPair, hello: &[u8], info: &[u8], eph: KeyPair) -> Result<Accepted, &'static str> {
    if hello.len() != CLIENT_HELLO_LEN || hello[..4] != MAGIC {
        return Err("bad handshake");
    }
    let mut ce = [0u8; 32];
    let mut cs = [0u8; 32];
    ce.copy_from_slice(&hello[4..36]);
    cs.copy_from_slice(&hello[36..68]);
    let weak = "weak key";
    let dh = [
        eph.dh(&ce).ok_or(weak)?,
        server.dh(&ce).ok_or(weak)?,
        eph.dh(&cs).ok_or(weak)?,
        server.dh(&cs).ok_or(weak)?,
    ];
    let d = derive(dh, &server.public, &cs, &ce, &eph.public);
    let mut send = Cipher::new(d.s2c);
    let recv = Cipher::new(d.c2s);
    let mut reply = Vec::with_capacity(4 + 32 + info.len() + TAG_LEN);
    reply.extend_from_slice(&MAGIC);
    reply.extend_from_slice(&eph.public);
    reply.extend_from_slice(&send.seal(info, &d.transcript));
    Ok(Accepted { client_key: cs, reply, recv, send })
}

/// Сторона телефона (на iOS то же самое написано на CryptoKit); здесь — для тестов и тестового клиента.
#[cfg(test)]
pub struct ClientHandshake {
    eph: KeyPair,
    server_key: [u8; 32],
}

#[cfg(test)]
pub fn client_hello(client: &KeyPair, server_key: &[u8; 32]) -> (ClientHandshake, Vec<u8>) {
    client_hello_with(client, server_key, KeyPair::generate())
}

#[cfg(test)]
fn client_hello_with(client: &KeyPair, server_key: &[u8; 32], eph: KeyPair) -> (ClientHandshake, Vec<u8>) {
    let mut hello = Vec::with_capacity(CLIENT_HELLO_LEN);
    hello.extend_from_slice(&MAGIC);
    hello.extend_from_slice(&eph.public);
    hello.extend_from_slice(&client.public);
    (ClientHandshake { eph, server_key: *server_key }, hello)
}

#[cfg(test)]
/// Проверяет ответ ПК. Возвращает (шифр отправки, шифр приёма, info от ПК).
pub fn client_finish(hs: ClientHandshake, client: &KeyPair, reply: &[u8]) -> Result<(Cipher, Cipher, Vec<u8>), &'static str> {
    if reply.len() < 4 + 32 + TAG_LEN || reply[..4] != MAGIC {
        return Err("bad handshake");
    }
    let mut se = [0u8; 32];
    se.copy_from_slice(&reply[4..36]);
    let weak = "weak key";
    let dh = [
        hs.eph.dh(&se).ok_or(weak)?,
        hs.eph.dh(&hs.server_key).ok_or(weak)?,
        client.dh(&se).ok_or(weak)?,
        client.dh(&hs.server_key).ok_or(weak)?,
    ];
    let d = derive(dh, &hs.server_key, &client.public, &hs.eph.public, &se);
    let mut recv = Cipher::new(d.s2c);
    let info = recv.open(&reply[36..], &d.transcript).ok_or("server key mismatch")?;
    Ok((Cipher::new(d.c2s), recv, info))
}

pub fn record(kind: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&stream.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn parse_record(plain: &[u8]) -> Option<(u8, u32, &[u8])> {
    if plain.len() < 5 {
        return None;
    }
    let stream = u32::from_be_bytes([plain[1], plain[2], plain[3], plain[4]]);
    Some((plain[0], stream, &plain[5..]))
}

// ---------- кодирование ключей ----------

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_hex_32(hex: &str) -> Option<[u8; 32]> {
    let s = hex.trim();
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url без `=` — короче hex, ключ занимает в QR 43 символа.
pub fn b64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(B64URL[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(byte: u8) -> KeyPair {
        KeyPair::from_secret([byte; 32])
    }

    #[test]
    fn handshake_roundtrip_and_records() {
        let server = KeyPair::generate();
        let phone = KeyPair::generate();
        let (hs, hello) = client_hello(&phone, &server.public());
        let mut acc = server_accept(&server, &hello, br#"{"v":1}"#).unwrap();
        assert_eq!(acc.client_key, phone.public());
        let (mut send, mut recv, info) = client_finish(hs, &phone, &acc.reply).unwrap();
        assert_eq!(info, br#"{"v":1}"#);

        let rec = record(REC_DATA, 7, b"GET /api/state HTTP/1.1\r\n\r\n");
        let wire = send.seal(&rec, &[]);
        assert!(!wire.windows(4).any(|w| w == b"/api"), "plaintext leaked");
        let plain = acc.recv.open(&wire, &[]).unwrap();
        assert_eq!(parse_record(&plain), Some((REC_DATA, 7, &b"GET /api/state HTTP/1.1\r\n\r\n"[..])));

        let back = acc.send.seal(&record(REC_END, 7, &[]), &[]);
        assert_eq!(parse_record(&recv.open(&back, &[]).unwrap()), Some((REC_END, 7, &[][..])));
    }

    #[test]
    fn tampering_replay_and_reordering_are_rejected() {
        let server = KeyPair::generate();
        let phone = KeyPair::generate();
        let (hs, hello) = client_hello(&phone, &server.public());
        let mut acc = server_accept(&server, &hello, b"").unwrap();
        let (mut send, _, _) = client_finish(hs, &phone, &acc.reply).unwrap();

        let first = send.seal(b"one", &[]);
        let second = send.seal(b"two", &[]);
        let mut bad = first.clone();
        bad[0] ^= 1;
        assert!(acc.recv.open(&bad, &[]).is_none());
        assert!(acc.recv.open(&second, &[]).is_none(), "out of order");
        assert_eq!(acc.recv.open(&first, &[]).unwrap(), b"one");
        assert!(acc.recv.open(&first, &[]).is_none(), "replay");
        assert_eq!(acc.recv.open(&second, &[]).unwrap(), b"two");
    }

    #[test]
    fn wrong_server_key_is_detected_by_the_phone() {
        let real = KeyPair::generate();
        let impostor = KeyPair::generate();
        let phone = KeyPair::generate();
        let (hs, hello) = client_hello(&phone, &real.public());
        let acc = server_accept(&impostor, &hello, b"hi").unwrap();
        assert!(client_finish(hs, &phone, &acc.reply).is_err());
    }

    #[test]
    fn low_order_keys_are_refused() {
        let server = KeyPair::generate();
        let mut hello = Vec::new();
        hello.extend_from_slice(&MAGIC);
        hello.extend_from_slice(&[0u8; 32]);
        hello.extend_from_slice(&[0u8; 32]);
        assert!(server_accept(&server, &hello, b"").is_err());
        assert!(server_accept(&server, &hello[..10], b"").is_err());
    }

    /// Те же числа проверяет `MyAgentsTests.testE2EVector` на iOS: обе стороны считают одинаково.
    #[test]
    fn cross_platform_vector() {
        let server = fixed(0x11);
        let phone = fixed(0x22);
        let (hs, hello) = client_hello_with(&phone, &server.public(), fixed(0x33));
        let mut acc = server_accept_with(&server, &hello, br#"{"v":1}"#, fixed(0x44)).unwrap();
        assert_eq!(to_hex(&server.public()), "7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13");
        assert_eq!(to_hex(&phone.public()), "0faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20");
        assert_eq!(
            to_hex(&hello),
            "4d4145317b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b140faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20"
        );
        assert_eq!(
            to_hex(&acc.reply),
            "4d414531ff2ee45601ec1b67310c7790404585ae697331eee1c1f8cf2419731c1fff3e6b1c3c68546f5164a5e2db88f8f2366c295829778ecb0887"
        );
        let (mut send, mut recv, info) = client_finish(hs, &phone, &acc.reply).unwrap();
        assert_eq!(info, br#"{"v":1}"#);
        let wire = send.seal(&record(REC_EVENT, 0, br#"{"type":"ping"}"#), &[]);
        assert_eq!(to_hex(&wire), "ad8600dc24832e00f0d6ba87485a9ac8981774806ad906d47de57e6494a7bfeee3c748b3");
        assert!(acc.recv.open(&wire, &[]).is_some());
        let back = acc.send.seal(b"pong", &[]);
        assert_eq!(to_hex(&back), "a2d4fc710506420229e0f8cc8086de81a26b1328");
        assert_eq!(recv.open(&back, &[]).unwrap(), b"pong");
    }

    #[test]
    fn hex_and_b64url() {
        let k = [0xabu8; 32];
        assert_eq!(parse_hex_32(&to_hex(&k)), Some(k));
        assert_eq!(parse_hex_32("zz"), None);
        assert_eq!(b64url(b""), "");
        assert_eq!(b64url(b"f"), "Zg");
        assert_eq!(b64url(b"fo"), "Zm8");
        assert_eq!(b64url(b"foo"), "Zm9v");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(b64url(&[0u8; 32]).len(), 43);
    }
}
