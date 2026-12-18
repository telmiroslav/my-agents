//! iPhone push notification sender: Cloudflare Worker Push Relay (default) or direct Apple APNs
//! HTTP/2 using ES256 JWT + `openssl` + `curl` (optional self-hosted `.p8` mode).

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::config::{ApnsConfig, PairedDevice};

const JWT_TTL: Duration = Duration::from_secs(50 * 60);

/// Built-in Cloudflare Worker Push Relay URL for official App Store builds.
/// Can be overridden at compile time (`MY_AGENTS_PUSH_RELAY_URL`), runtime env
/// (`MY_AGENTS_PUSH_RELAY_URL`), or in `~/.config/my-agents/config.json` (`remote.apns.relay_url`).
pub const DEFAULT_PUSH_RELAY_URL: &str = "https://my-agents-push.my-agents-push-relay.workers.dev";

/// Notification payload dispatched to the Push Relay or direct APNs.
#[derive(Debug, Clone)]
pub struct ApnsPayload {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
    pub chat_id: Option<String>,
    pub folder: Option<String>,
    pub kind: String,
    pub lang: String,
}

#[derive(Serialize)]
struct RelayPushRequest<'a> {
    token: &'a str,
    sandbox: bool,
    kind: &'a str,
    lang: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_id: Option<&'a str>,
}

/// Resolves the active Push Relay base URL: config override -> runtime env -> compile-time env -> default.
pub fn resolve_relay_url(cfg: &ApnsConfig) -> Option<String> {
    let from_cfg = cfg.relay_url.trim();
    if !from_cfg.is_empty() {
        return Some(from_cfg.to_string());
    }
    if let Ok(env_val) = std::env::var("MY_AGENTS_PUSH_RELAY_URL") {
        let t = env_val.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(baked) = option_env!("MY_AGENTS_PUSH_RELAY_URL") {
        let t = baked.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    let def = DEFAULT_PUSH_RELAY_URL.trim();
    if !def.is_empty() {
        return Some(def.to_string());
    }
    None
}

/// Returns true when local `.p8` direct-APNs mode is configured in `config.json`.
pub fn is_direct_configured(cfg: &ApnsConfig) -> bool {
    !cfg.key_path.trim().is_empty()
}

/// Returns true when push notifications can be delivered (via direct `.p8` or Push Relay).
pub fn is_configured(cfg: &ApnsConfig) -> bool {
    !cfg.disabled && (is_direct_configured(cfg) || resolve_relay_url(cfg).is_some())
}

/// APNs client that signs ES256 provider JWTs (cached 50 min) and delivers pushes over HTTP/2 via `curl`.
#[derive(Default)]
pub struct ApnsClient {
    cache: Mutex<Option<(String, String, Instant)>>,
}

#[derive(Serialize)]
struct ApnsAlert<'a> {
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle: Option<&'a str>,
    body: &'a str,
}

#[derive(Serialize)]
struct ApnsAps<'a> {
    alert: ApnsAlert<'a>,
    sound: &'static str,
}

#[derive(Serialize)]
struct ApnsBody<'a> {
    aps: ApnsAps<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<&'a str>,
    kind: &'a str,
}

impl ApnsClient {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sends a push notification to a single device token (via local `.p8` if set, otherwise via Push Relay).
    pub fn send_to_device(
        &self,
        cfg: &ApnsConfig,
        apns_token: &str,
        sandbox: bool,
        payload: &ApnsPayload,
    ) -> Result<(), String> {
        if cfg.disabled {
            return Err("Push notifications are disabled in config".into());
        }
        validate_apns_token(apns_token)?;

        if is_direct_configured(cfg) {
            return self.send_direct(cfg, apns_token, sandbox, payload);
        }
        if let Some(relay_base) = resolve_relay_url(cfg) {
            return send_via_relay(&relay_base, apns_token, sandbox, payload);
        }
        Err("Push relay URL is not configured".into())
    }

    /// Sends a push directly to Apple APNs using a local `.p8` key.
    fn send_direct(
        &self,
        cfg: &ApnsConfig,
        apns_token: &str,
        sandbox: bool,
        payload: &ApnsPayload,
    ) -> Result<(), String> {
        if cfg.bundle_id.trim().is_empty() {
            return Err("APNs bundle_id is empty".into());
        }
        if cfg.bundle_id.contains(['\r', '\n']) {
            return Err("APNs bundle_id contains invalid newline characters".into());
        }

        let jwt = self.get_or_sign_jwt(cfg)?;
        let endpoint = if sandbox {
            format!("https://api.sandbox.push.apple.com/3/device/{apns_token}")
        } else {
            format!("https://api.push.apple.com/3/device/{apns_token}")
        };

        let body = ApnsBody {
            aps: ApnsAps {
                alert: ApnsAlert {
                    title: &payload.title,
                    subtitle: payload.subtitle.as_deref().filter(|s| !s.is_empty()),
                    body: &payload.body,
                },
                sound: "default",
            },
            chat_id: payload.chat_id.as_deref().filter(|s| !s.is_empty()),
            folder: payload.folder.as_deref().filter(|s| !s.is_empty()),
            kind: &payload.kind,
        };
        let json_body =
            serde_json::to_string(&body).map_err(|e| format!("failed to serialize APNs payload: {e}"))?;

        let config_stdin = format!(
            "header = \"authorization: bearer {}\"\n\
             header = \"apns-topic: {}\"\n\
             header = \"apns-push-type: alert\"\n\
             header = \"apns-priority: 10\"\n\
             header = \"content-type: application/json\"\n",
            escape_curl_cfg(&jwt),
            escape_curl_cfg(&cfg.bundle_id),
        );

        let mut child = Command::new("curl")
            .args([
                "--http2",
                "-sS",
                "-w",
                "\n%{http_code}",
                "--max-time",
                "10",
                "--config",
                "-",
                "--data-raw",
                &json_body,
                &endpoint,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to spawn curl: {e}"))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(config_stdin.as_bytes())
                .map_err(|e| format!("failed to write curl config to stdin: {e}"))?;
        }

        let output = child
            .wait_with_output()
            .map_err(|e| format!("failed waiting for curl: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!("curl failed ({}): {stderr}", output.status));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let (resp_body, status) = match stdout.rsplit_once('\n') {
            Some((b, s)) => (b.trim(), s.trim()),
            None => ("", stdout.trim()),
        };

        if status == "200" {
            Ok(())
        } else {
            Err(format!("APNs HTTP {status}: {resp_body}"))
        }
    }

    /// Sends `payload` to all paired devices that have an APNs device token.
    pub fn send_all(
        &self,
        cfg: &ApnsConfig,
        devices: &[PairedDevice],
        payload: &ApnsPayload,
    ) -> Vec<(String, Result<(), String>)> {
        devices
            .iter()
            .filter(|dev| wants(dev, &payload.kind))
            .filter_map(|dev| {
                let token = dev.apns_token.as_deref()?;
                let sandbox = dev.apns_sandbox || cfg.sandbox;
                let res = self.send_to_device(cfg, token, sandbox, payload);
                Some((dev.id.clone(), res))
            })
            .collect()
    }

    fn get_or_sign_jwt(&self, cfg: &ApnsConfig) -> Result<String, String> {
        let cache_key = format!("{}:{}:{}", cfg.team_id, cfg.key_id, cfg.key_path);
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((cached_key, jwt, created_at)) = guard.as_ref() {
            if *cached_key == cache_key && created_at.elapsed() < JWT_TTL {
                return Ok(jwt.clone());
            }
        }

        let jwt = sign_jwt(cfg)?;
        *guard = Some((cache_key, jwt.clone(), Instant::now()));
        Ok(jwt)
    }
}

/// Не выключен ли этот вид уведомлений на самом устройстве.
fn wants(dev: &PairedDevice, kind: &str) -> bool {
    !dev.muted_kinds.iter().any(|k| k == kind)
}

fn build_relay_endpoint(base: &str) -> Result<String, String> {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Push relay URL is empty".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Push relay URL contains invalid whitespace or control characters".into());
    }
    let allowed_scheme = trimmed.starts_with("https://")
        || trimmed.starts_with("http://127.0.0.1")
        || trimmed.starts_with("http://localhost")
        || trimmed.starts_with("http://[::1]");
    if !allowed_scheme {
        return Err("Push relay URL must use https://".into());
    }
    if trimmed.ends_with("/v1/push") {
        Ok(trimmed.to_string())
    } else {
        Ok(format!("{trimmed}/v1/push"))
    }
}

fn send_via_relay(
    relay_base: &str,
    apns_token: &str,
    sandbox: bool,
    payload: &ApnsPayload,
) -> Result<(), String> {
    let endpoint = build_relay_endpoint(relay_base)?;
    let lang = if payload.lang == "ru" { "ru" } else { "en" };
    let body = RelayPushRequest {
        token: apns_token,
        sandbox,
        kind: &payload.kind,
        lang,
        chat_id: payload.chat_id.as_deref().filter(|s| !s.is_empty()),
    };
    let json_body =
        serde_json::to_string(&body).map_err(|e| format!("failed to serialize push relay body: {e}"))?;

    let output = Command::new("curl")
        .args([
            "-sS",
            "-w",
            "\n%{http_code}",
            "--max-time",
            "10",
            "-H",
            "Content-Type: application/json",
            "--data-raw",
            &json_body,
            &endpoint,
        ])
        .output()
        .map_err(|e| format!("failed to run curl: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("curl failed ({}): {stderr}", output.status));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let (resp_body, status) = match stdout.rsplit_once('\n') {
        Some((b, s)) => (b.trim(), s.trim()),
        None => ("", stdout.trim()),
    };

    if status == "200" {
        Ok(())
    } else {
        let detail = serde_json::from_str::<serde_json::Value>(resp_body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from))
            .unwrap_or_else(|| resp_body.to_string());
        Err(format!("Push relay HTTP {status}: {detail}"))
    }
}

fn validate_apns_token(token: &str) -> Result<(), String> {
    if !(64..=256).contains(&token.len()) || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid APNs token: expected 64..=256 ASCII hex chars, got length {}",
            token.len()
        ));
    }
    Ok(())
}

fn escape_curl_cfg(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' => {}
            _ => out.push(ch),
        }
    }
    out
}

fn sign_jwt(cfg: &ApnsConfig) -> Result<String, String> {
    if cfg.key_path.trim().is_empty() {
        return Err("APNs key_path is empty".into());
    }
    if cfg.key_id.trim().is_empty() {
        return Err("APNs key_id is empty".into());
    }
    if cfg.team_id.trim().is_empty() {
        return Err("APNs team_id is empty".into());
    }

    let iat = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("system clock error: {e}"))?
        .as_secs();

    let header_json = serde_json::json!({
        "alg": "ES256",
        "kid": cfg.key_id,
    })
    .to_string();
    let claims_json = serde_json::json!({
        "iss": cfg.team_id,
        "iat": iat,
    })
    .to_string();

    let signing_input = format!(
        "{}.{}",
        base64url(header_json.as_bytes()),
        base64url(claims_json.as_bytes())
    );

    let mut child = Command::new("openssl")
        .args(["dgst", "-sha256", "-sign", &cfg.key_path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn openssl: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(signing_input.as_bytes())
            .map_err(|e| format!("failed to write signing input to openssl stdin: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed waiting for openssl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("openssl signing failed ({}): {stderr}", output.status));
    }

    let p1363 = der_to_p1363(&output.stdout)?;
    Ok(format!("{signing_input}.{}", base64url(&p1363)))
}

/// Encodes `bytes` as URL-safe Base64 without `=` padding (RFC 4648 §5).
pub fn base64url(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        out.push(TABLE[b0 >> 2] as char);
        match chunk.len() {
            1 => {
                out.push(TABLE[(b0 & 0x03) << 4] as char);
            }
            2 => {
                let b1 = chunk[1] as usize;
                out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
                out.push(TABLE[(b1 & 0x0f) << 2] as char);
            }
            3 => {
                let b1 = chunk[1] as usize;
                let b2 = chunk[2] as usize;
                out.push(TABLE[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
                out.push(TABLE[((b1 & 0x0f) << 2) | (b2 >> 6)] as char);
                out.push(TABLE[b2 & 0x3f] as char);
            }
            _ => unreachable!(),
        }
    }
    out
}

/// Converts an ASN.1 DER ECDSA P-256 signature (`SEQUENCE { INTEGER r, INTEGER s }`)
/// into a 64-byte IEEE P1363 `r || s` signature (32 bytes each, big-endian).
pub(crate) fn der_to_p1363(der: &[u8]) -> Result<[u8; 64], String> {
    if der.len() < 8 || der[0] != 0x30 {
        return Err("invalid DER signature: expected SEQUENCE tag 0x30".into());
    }
    let seq_len = der[1] as usize;
    if seq_len >= 0x80 || 2 + seq_len != der.len() {
        return Err("invalid DER signature: malformed SEQUENCE length".into());
    }

    let body = &der[2..];
    let (r, rest) = read_der_integer(body)?;
    let (s, tail) = read_der_integer(rest)?;
    if !tail.is_empty() {
        return Err("invalid DER signature: trailing bytes after s".into());
    }

    let mut out = [0u8; 64];
    write_32_be(r, &mut out[..32])?;
    write_32_be(s, &mut out[32..])?;
    Ok(out)
}

fn read_der_integer(buf: &[u8]) -> Result<(&[u8], &[u8]), String> {
    if buf.len() < 2 || buf[0] != 0x02 {
        return Err("invalid DER signature: expected INTEGER tag 0x02".into());
    }
    let len = buf[1] as usize;
    if len == 0 || len >= 0x80 || 2 + len > buf.len() {
        return Err("invalid DER signature: malformed INTEGER length".into());
    }
    Ok((&buf[2..2 + len], &buf[2 + len..]))
}

fn write_32_be(mut int_bytes: &[u8], dst: &mut [u8]) -> Result<(), String> {
    while int_bytes.len() > 1 && int_bytes[0] == 0x00 {
        int_bytes = &int_bytes[1..];
    }
    if int_bytes.len() > 32 {
        return Err(format!(
            "invalid DER signature: ECDSA integer exceeds 32 bytes ({})",
            int_bytes.len()
        ));
    }
    let offset = 32 - int_bytes.len();
    dst[..offset].fill(0);
    dst[offset..].copy_from_slice(int_bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muted_kinds_are_not_pushed_to_the_device() {
        let mut dev: PairedDevice = serde_json::from_str(
            r#"{"id":"d","name":"iPhone","token":"t","paired_at":"2026-01-01T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(wants(&dev, "error"));
        dev.muted_kinds = vec!["error".into()];
        assert!(!wants(&dev, "error"));
        assert!(wants(&dev, "reply"));
        assert!(wants(&dev, "test"));
    }

    fn make_der(r: &[u8], s: &[u8]) -> Vec<u8> {
        let seq_len = 2 + r.len() + 2 + s.len();
        let mut v = vec![0x30, seq_len as u8, 0x02, r.len() as u8];
        v.extend_from_slice(r);
        v.push(0x02);
        v.push(s.len() as u8);
        v.extend_from_slice(s);
        v
    }

    #[test]
    fn der_to_p1363_handles_32_33_31_and_malformed() {
        // 32-byte r and s
        let r32 = [0x11u8; 32];
        let s32 = [0x22u8; 32];
        let p = der_to_p1363(&make_der(&r32, &s32)).expect("32-byte");
        assert_eq!(&p[..32], &r32);
        assert_eq!(&p[32..], &s32);

        // 33-byte leading 0x00 sign byte
        let mut r33 = vec![0x00u8];
        r33.extend_from_slice(&[0x80u8; 32]);
        let mut s33 = vec![0x00u8];
        s33.extend_from_slice(&[0xffu8; 32]);
        let p = der_to_p1363(&make_der(&r33, &s33)).expect("33-byte leading zero");
        assert_eq!(&p[..32], &[0x80u8; 32]);
        assert_eq!(&p[32..], &[0xffu8; 32]);

        // 31-byte short integer (left-padded with 0x00)
        let r31 = [0x33u8; 31];
        let s30 = [0x44u8; 30];
        let p = der_to_p1363(&make_der(&r31, &s30)).expect("short integers");
        assert_eq!(p[0], 0x00);
        assert_eq!(&p[1..32], &r31);
        assert_eq!(&p[32..34], &[0x00, 0x00]);
        assert_eq!(&p[34..64], &s30);

        // Malformed inputs
        assert!(der_to_p1363(&[]).is_err());
        assert!(der_to_p1363(&[0x31, 0x04, 0x02, 0x01, 0x01, 0x02, 0x01, 0x01]).is_err());
        let mut with_tail = make_der(&r32, &s32);
        with_tail.push(0x00);
        assert!(der_to_p1363(&with_tail).is_err());

        // 33 non-zero bytes must fail
        let r_too_big = [0x01u8; 33];
        assert!(der_to_p1363(&make_der(&r_too_big, &s32)).is_err());
    }

    #[test]
    fn real_es256_jwt_signing_with_openssl() {
        let dir = std::env::temp_dir().join(format!(
            "my_agents_apns_test_{}_{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let key_path = dir.join("AuthKey_TEST123456.p8");

        let status = Command::new("openssl")
            .args([
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
                key_path.to_str().unwrap(),
            ])
            .status()
            .expect("spawn openssl ecparam");
        assert!(status.success(), "openssl ecparam failed");

        let cfg = ApnsConfig {
            relay_url: String::new(),
            disabled: false,
            key_path: key_path.to_string_lossy().into_owned(),
            key_id: "TEST123456".into(),
            team_id: "TEAM987654".into(),
            bundle_id: "com.myagents.ios".into(),
            sandbox: true,
        };

        let client = ApnsClient::new();
        let jwt = client.get_or_sign_jwt(&cfg).expect("sign jwt");
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3, "JWT must have 3 dot-separated parts");
        for part in &parts {
            assert!(!part.is_empty());
            assert!(
                part.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "non-base64url char in JWT part: {part}"
            );
        }

        // Cached JWT returned on second call
        let jwt2 = client.get_or_sign_jwt(&cfg).expect("cached jwt");
        assert_eq!(jwt, jwt2);

        let _ = std::fs::remove_file(&key_path);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn base64url_matches_rfc4648() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(b"fooba"), "Zm9vYmE");
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn relay_endpoint_validation() {
        assert_eq!(
            build_relay_endpoint("https://push.example.com").unwrap(),
            "https://push.example.com/v1/push"
        );
        assert_eq!(
            build_relay_endpoint("https://push.example.com/").unwrap(),
            "https://push.example.com/v1/push"
        );
        assert_eq!(
            build_relay_endpoint("https://push.example.com/v1/push/").unwrap(),
            "https://push.example.com/v1/push"
        );
        assert_eq!(
            build_relay_endpoint("http://127.0.0.1:8787").unwrap(),
            "http://127.0.0.1:8787/v1/push"
        );
        assert!(build_relay_endpoint("http://example.com").is_err());
        assert!(build_relay_endpoint("https://push.example.com\nX-Evil: 1").is_err());
        assert!(build_relay_endpoint("").is_err());
    }

    #[test]
    fn legacy_apns_config_with_enabled_field_deserializes() {
        let cfg: ApnsConfig = serde_json::from_str(
            r#"{"enabled":false,"key_path":"","key_id":"","team_id":"","bundle_id":"com.myagents.ios","sandbox":false}"#,
        )
        .unwrap();
        assert!(!cfg.disabled);
        assert!(cfg.relay_url.is_empty());
        assert!(cfg.key_path.is_empty());
        assert_eq!(cfg.bundle_id, "com.myagents.ios");
    }

    #[test]
    fn relay_delivery_over_local_http_server() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                match stream.read(&mut tmp) {
                    Ok(0) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&buf[..pos]);
                            let content_len = headers
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if buf.len() >= pos + 4 + content_len {
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}";
            stream.write_all(resp.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).into_owned()
        });

        let tok = "0123456789abcdef".repeat(4);
        let dev: PairedDevice = serde_json::from_str(&format!(
            r#"{{"id":"d1","name":"iPhone","public_key":"k","paired_at":"2026-01-01T00:00:00Z","apns_token":"{tok}","apns_sandbox":true}}"#
        ))
        .unwrap();
        let cfg = ApnsConfig {
            relay_url: format!("http://127.0.0.1:{port}"),
            ..ApnsConfig::default()
        };
        let payload = ApnsPayload {
            title: "My Agents".into(),
            subtitle: None,
            body: "Secret chat body MUST NOT be sent to relay".into(),
            chat_id: Some("chat-99".into()),
            folder: Some("/secret/path".into()),
            kind: "reply".into(),
            lang: "ru".into(),
        };

        let client = ApnsClient::new();
        let results = client.send_all(&cfg, &[dev], &payload);
        assert_eq!(results.len(), 1);
        assert!(results[0].1.is_ok(), "unexpected error: {:?}", results[0].1);

        let raw_req = server.join().unwrap();
        assert!(raw_req.starts_with("POST /v1/push HTTP/1."), "got: {raw_req}");
        let body_str = raw_req.split_once("\r\n\r\n").unwrap().1;
        let json: serde_json::Value = serde_json::from_str(body_str).unwrap();
        assert_eq!(json["token"], tok);
        assert_eq!(json["sandbox"], true);
        assert_eq!(json["kind"], "reply");
        assert_eq!(json["lang"], "ru");
        assert_eq!(json["chat_id"], "chat-99");
        assert!(json.get("body").is_none(), "body must never be sent to relay");
        assert!(json.get("title").is_none(), "title must never be sent to relay");
        assert!(json.get("folder").is_none(), "folder must never be sent to relay");
    }

    #[test]
    fn relay_maps_error_status_from_server() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut tmp = [0u8; 2048];
            let _ = stream.read(&mut tmp);
            let body = r#"{"ok":false,"error":"Unregistered","unregister":true}"#;
            let resp = format!(
                "HTTP/1.1 410 Gone\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let tok = "abcdef0123456789".repeat(4);
        let cfg = ApnsConfig {
            relay_url: format!("http://127.0.0.1:{port}"),
            ..ApnsConfig::default()
        };
        let payload = ApnsPayload {
            title: "My Agents".into(),
            subtitle: None,
            body: String::new(),
            chat_id: None,
            folder: None,
            kind: "test".into(),
            lang: "en".into(),
        };

        let client = ApnsClient::new();
        let err = client.send_to_device(&cfg, &tok, false, &payload).unwrap_err();
        server.join().unwrap();
        assert!(err.contains("410"), "err={err}");
        assert!(err.contains("Unregistered"), "err={err}");
    }
}
