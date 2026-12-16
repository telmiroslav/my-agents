//! Встроенный интернет-туннель для удалённого доступа с iPhone без VPN и доп. приложений.
//!
//! Жизненный цикл жёстко привязан к `my-agents`:
//! - При запуске сервера поднимается дочерний `cloudflared` (`PR_SET_PDEATHSIG(SIGKILL)` на Linux),
//!   что даёт валидный HTTPS/WSS адрес `https://*.trycloudflare.com`.
//! - При закрытии `my-agents` или выключении удалённого доступа процесс мгновенно завершается.
//! - Чтобы iPhone не приходилось перепривязывать QR-кодом после перезапуска ПК, свежий адрес
//!   туннеля шифруется ключом сервера (`ChaCha20-Poly1305`, совместимо с Apple `CryptoKit`)
//!   и публикуется в приватный зашифрованный канал обнаружения (`ntfy.sh`).
//! - Сам туннель видит только зашифрованные байты: всё, что идёт по нему, зашифровано ещё раз
//!   ключами ПК и телефона (`e2e.rs`).

use crate::proto::base64;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DISCOVERY_BASE: &str = "https://ntfy.sh";
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(3 * 60 * 60);
const HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(25);
const HEALTH_FAIL_THRESHOLD: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunnelStatus {
    Off,
    Downloading,
    Starting,
    Ready(String),
    Error(String),
}

pub struct TunnelHandle {
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<TunnelStatus>>,
    child: Arc<Mutex<Option<Child>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl TunnelHandle {
    pub fn start(port: u16, secret_hex: String, ctx: egui::Context) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(TunnelStatus::Starting));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        let s_stop = Arc::clone(&stop);
        let s_status = Arc::clone(&status);
        let s_child = Arc::clone(&child);

        let handle = std::thread::Builder::new()
            .name("remote-tunnel".into())
            .spawn(move || {
                tunnel_worker(port, secret_hex, s_stop, s_status, s_child, ctx);
            })
            .ok();

        Self {
            stop,
            status,
            child,
            thread: Mutex::new(handle),
        }
    }

    pub fn status_handle(&self) -> Arc<Mutex<TunnelStatus>> {
        Arc::clone(&self.status)
    }

    pub fn status(&self) -> TunnelStatus {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn url(&self) -> Option<String> {
        match self.status() {
            TunnelStatus::Ready(u) => Some(u),
            _ => None,
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        kill_child(&self.child);
        if let Some(h) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = TunnelStatus::Off;
    }
}

impl Drop for TunnelHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn kill_child(slot: &Arc<Mutex<Option<Child>>>) {
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut c) = guard.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn set_status(status: &Arc<Mutex<TunnelStatus>>, ctx: &egui::Context, next: TunnelStatus) {
    *status.lock().unwrap_or_else(|e| e.into_inner()) = next;
    ctx.request_repaint();
}

fn sleep_interruptible(stop: &AtomicBool, dur: Duration) -> bool {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    stop.load(Ordering::SeqCst)
}

fn tunnel_worker(
    port: u16,
    secret_hex: String,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<TunnelStatus>>,
    child_slot: Arc<Mutex<Option<Child>>>,
    ctx: egui::Context,
) {
    let bin = match ensure_cloudflared(&stop, &status, &ctx) {
        Ok(p) => p,
        Err(e) => {
            if !stop.load(Ordering::SeqCst) {
                set_status(&status, &ctx, TunnelStatus::Error(e));
            }
            return;
        }
    };

    let key = parse_hex_32(&secret_hex);
    let topic = key.map(|k| discovery_topic(&k));

    while !stop.load(Ordering::SeqCst) {
        set_status(&status, &ctx, TunnelStatus::Starting);

        let target = format!("http://127.0.0.1:{port}");
        let mut cmd = Command::new(&bin);
        cmd.args([
            "tunnel",
            "--no-autoupdate",
            "--protocol",
            "http2",
            "--edge-ip-version",
            "4",
            "--url",
            &target,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt;
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    Ok(())
                });
            }
        }

        let mut proc = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                set_status(&status, &ctx, TunnelStatus::Error(format!("cloudflared: {e}")));
                if sleep_interruptible(&stop, Duration::from_secs(5)) {
                    break;
                }
                continue;
            }
        };

        let Some(stderr) = proc.stderr.take() else {
            let _ = proc.kill();
            let _ = proc.wait();
            break;
        };

        *child_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(proc);

        let reader = BufReader::new(stderr);
        let active_url: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let hb_stop = Arc::new(AtomicBool::new(false));
        let mut hb_thread: Option<JoinHandle<()>> = None;

        for line in reader.lines() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(line) = line else { break };
            if active_url.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                if let Some(url) = extract_trycloudflare_url(&line) {
                    *active_url.lock().unwrap_or_else(|e| e.into_inner()) = Some(url.clone());

                    let pub_url = url.clone();
                    let topic_clone = topic.clone();
                    let s_hb = Arc::clone(&hb_stop);
                    let s_global = Arc::clone(&stop);
                    let s_status = Arc::clone(&status);
                    let s_ctx = ctx.clone();
                    let s_child = Arc::clone(&child_slot);
                    hb_thread = std::thread::Builder::new()
                        .name("remote-discovery".into())
                        .spawn(move || {
                            // Ждём появления A-записи в 1.1.1.1, чтобы не отравить локальный DNS кэшем NXDOMAIN (TTL 60s).
                            wait_dns_ready(&pub_url, &s_hb, &s_global);
                            if s_hb.load(Ordering::SeqCst) || s_global.load(Ordering::SeqCst) {
                                return;
                            }
                            set_status(&s_status, &s_ctx, TunnelStatus::Ready(pub_url.clone()));

                            let mut published = false;
                            if let (Some(k), Some(t)) = (key, topic_clone.as_ref()) {
                                for delay in [0u64, 3, 8] {
                                    if delay > 0
                                        && (sleep_interruptible(&s_hb, Duration::from_secs(delay))
                                            || s_global.load(Ordering::SeqCst))
                                    {
                                        return;
                                    }
                                    if publish_discovery(t, &k, &pub_url, port).is_ok() {
                                        published = true;
                                        break;
                                    }
                                }
                            }
                            let mut last_publish = Instant::now();
                            let mut consecutive_failures: u32 = 0;

                            loop {
                                if sleep_interruptible(&s_hb, HEALTH_CHECK_INTERVAL)
                                    || s_global.load(Ordering::SeqCst)
                                {
                                    break;
                                }
                                if check_tunnel_health(&pub_url) {
                                    consecutive_failures = 0;
                                    if let (Some(k), Some(t)) = (key, topic_clone.as_ref()) {
                                        if !published || last_publish.elapsed() >= HEARTBEAT_INTERVAL {
                                            if publish_discovery(t, &k, &pub_url, port).is_ok() {
                                                published = true;
                                                last_publish = Instant::now();
                                            }
                                        }
                                    }
                                } else {
                                    consecutive_failures += 1;
                                    if consecutive_failures >= HEALTH_FAIL_THRESHOLD {
                                        // Туннель завис или удалён на стороне Cloudflare (530 / NXDOMAIN) — перезапускаем.
                                        kill_child(&s_child);
                                        break;
                                    }
                                }
                            }
                        })
                        .ok();
                }
            }
        }

        hb_stop.store(true, Ordering::SeqCst);
        kill_child(&child_slot);
        if let Some(h) = hb_thread.take() {
            let _ = h.join();
        }

        if stop.load(Ordering::SeqCst) {
            break;
        }
        // Туннель неожиданно оборвался — переподключаем через 3 секунды
        if sleep_interruptible(&stop, Duration::from_secs(3)) {
            break;
        }
    }
}

fn cloudflared_bin_path() -> PathBuf {
    crate::config::data_dir().join("bin").join("cloudflared")
}

fn ensure_cloudflared(
    stop: &AtomicBool,
    status: &Arc<Mutex<TunnelStatus>>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    let local = cloudflared_bin_path();
    if local.is_file() {
        return Ok(local);
    }

    // Если вдруг установлен в системе — используем его
    if let Ok(out) = Command::new("which").arg("cloudflared").output() {
        if out.status.success() {
            let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !p.is_empty() {
                return Ok(PathBuf::from(p));
            }
        }
    }

    if stop.load(Ordering::SeqCst) {
        return Err("stopped".into());
    }

    set_status(status, ctx, TunnelStatus::Downloading);
    let url = cloudflared_download_url()?;
    if let Some(parent) = local.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir bin: {e}"))?;
    }
    let tmp = local.with_extension("tmp");
    let out = Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "15", "--max-time", "120", "-o"])
        .arg(&tmp)
        .arg(url)
        .output()
        .map_err(|e| format!("curl: {e}"))?;

    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("download failed ({})", out.status)
        } else {
            err
        });
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, &local).map_err(|e| format!("install cloudflared: {e}"))?;
    Ok(local)
}

fn cloudflared_download_url() -> Result<&'static str, String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => {
            Ok("https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-amd64")
        }
        ("linux", "aarch64") => {
            Ok("https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64")
        }
        (os, arch) => Err(format!("unsupported platform for built-in tunnel: {os}/{arch}")),
    }
}

pub fn extract_trycloudflare_url(line: &str) -> Option<String> {
    let marker = "https://";
    let mut rest = line;
    while let Some(pos) = rest.find(marker) {
        let cand = &rest[pos..];
        let end = cand
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-')))
            .unwrap_or(cand.len());
        let url = cand[..end].trim_end_matches('/');
        if url.ends_with(".trycloudflare.com") && url.len() > "https://.trycloudflare.com".len() {
            return Some(url.to_string());
        }
        rest = &rest[pos + marker.len()..];
    }
    None
}

// ---------- Зашифрованное обнаружение туннеля ----------

pub fn generate_tunnel_secret_hex() -> String {
    let raw: [u8; 32] = rand::random();
    bytes_to_hex(&raw)
}

pub fn discovery_credentials(secret_hex: &str) -> Option<(String, String)> {
    let key = parse_hex_32(secret_hex)?;
    Some((discovery_topic(&key), secret_hex.to_ascii_lowercase()))
}

pub fn discovery_topic(key: &[u8; 32]) -> String {
    let mut input = Vec::with_capacity(14 + 32);
    input.extend_from_slice(b"my-agents-rdv:");
    input.extend_from_slice(key);
    let hash: [u8; 32] = Sha256::digest(&input).into();
    format!("ma-{}", bytes_to_hex(&hash[..16]))
}

fn wait_dns_ready(url: &str, stop_hb: &AtomicBool, stop_global: &AtomicBool) {
    let host = url.trim_start_matches("https://").trim_end_matches('/');
    if host.is_empty() {
        return;
    }
    let query = format!("https://1.1.1.1/dns-query?name={host}&type=A");
    for _ in 0..6 {
        if sleep_interruptible(stop_hb, Duration::from_secs(2)) || stop_global.load(Ordering::SeqCst) {
            return;
        }
        let Ok(out) = Command::new("curl")
            .args([
                "-fsS",
                "--connect-timeout",
                "4",
                "--max-time",
                "6",
                "-H",
                "accept: application/dns-json",
                &query,
            ])
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            let status_ok = v.get("Status").and_then(|s| s.as_u64()) == Some(0);
            let has_answer = v
                .get("Answer")
                .and_then(|a| a.as_array())
                .is_some_and(|arr| !arr.is_empty());
            if status_ok && has_answer {
                return;
            }
        }
    }
}

fn check_tunnel_health(url: &str) -> bool {
    let health_url = format!("{}/api/health", url.trim_end_matches('/'));
    let Ok(out) = Command::new("curl")
        .args(["-fsS", "--connect-timeout", "6", "--max-time", "10", &health_url])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    serde_json::from_slice::<serde_json::Value>(&out.stdout)
        .ok()
        .and_then(|v| v.get("ok").and_then(|b| b.as_bool()))
        == Some(true)
}

/// Адреса в локальной сети берутся заново при каждой публикации: их меняет роутер.
fn publish_discovery(topic: &str, key: &[u8; 32], url: &str, port: u16) -> Result<(), String> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let payload = serde_json::json!({
        "url": url,
        "lan": super::detect_lan_hosts(port),
        "ts": ts,
    })
    .to_string();

    let nonce: [u8; 12] = rand::random();
    let sealed = chacha20_poly1305_seal(key, &nonce, payload.as_bytes());
    let encoded = base64(&sealed);

    let endpoint = format!("{DISCOVERY_BASE}/{topic}");
    let out = Command::new("curl")
        .args([
            "-fsS",
            "--connect-timeout",
            "8",
            "--max-time",
            "15",
            "-X",
            "POST",
            "-H",
            "Cache: yes",
            "-H",
            "Title: ma",
            "--data-binary",
            &encoded,
            &endpoint,
        ])
        .output()
        .map_err(|e| format!("curl publish: {e}"))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ntfy publish failed ({}): {stderr}", out.status));
    }
    Ok(())
}

pub fn parse_hex_32(hex: &str) -> Option<[u8; 32]> {
    let s = hex.trim();
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, chunk) in s.as_bytes().chunks_exact(2).enumerate() {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

// ---------- ChaCha20-Poly1305 в формате CryptoKit ----------

/// Шифрует `plaintext` и возвращает `nonce (12B) || ciphertext || tag (16B)` —
/// точный формат `CryptoKit.ChaChaPoly.SealedBox(combined:)`.
pub fn chacha20_poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], plaintext: &[u8]) -> Vec<u8> {
    let sealed = ChaCha20Poly1305::new(key.into())
        .encrypt(Nonce::from_slice(nonce), plaintext)
        .expect("chacha20poly1305 encrypt");
    let mut out = Vec::with_capacity(12 + sealed.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&sealed);
    out
}

#[cfg(test)]
pub fn chacha20_poly1305_open(key: &[u8; 32], combined: &[u8]) -> Option<Vec<u8>> {
    if combined.len() < 28 {
        return None;
    }
    ChaCha20Poly1305::new(key.into())
        .decrypt(Nonce::from_slice(&combined[..12]), &combined[12..])
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_topic_is_stable() {
        assert_eq!(discovery_topic(&[0x42; 32]), discovery_topic(&[0x42; 32]));
        assert_ne!(discovery_topic(&[0x42; 32]), discovery_topic(&[0x43; 32]));
        assert!(discovery_topic(&[0; 32]).starts_with("ma-"));
        assert_eq!(discovery_topic(&[0; 32]).len(), 3 + 32);
    }

    #[test]
    fn chacha20_poly1305_roundtrip() {
        let key: [u8; 32] = [0x42; 32];
        let nonce: [u8; 12] = [0x11; 12];
        let msg = br#"{"url":"https://hello-world.trycloudflare.com","ts":12345}"#;
        let sealed = chacha20_poly1305_seal(&key, &nonce, msg);
        assert_eq!(sealed.len(), 12 + msg.len() + 16);
        let opened = chacha20_poly1305_open(&key, &sealed).expect("decrypt");
        assert_eq!(opened, msg);

        let mut tampered = sealed.clone();
        tampered[20] ^= 0x01;
        assert!(chacha20_poly1305_open(&key, &tampered).is_none());
    }

    #[test]
    fn extract_trycloudflare_from_log_line() {
        let line = "2026-12-13T18:45:00Z INF |  https://quiet-forest-sample-words.trycloudflare.com  |";
        assert_eq!(
            extract_trycloudflare_url(line).as_deref(),
            Some("https://quiet-forest-sample-words.trycloudflare.com")
        );
    }
}
