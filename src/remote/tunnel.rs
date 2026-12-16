//! Встроенный интернет-туннель для удалённого доступа с iPhone без VPN и доп. приложений.
//!
//! Жизненный цикл жёстко привязан к `my-agents`:
//! - При запуске сервера поднимается дочерний `cloudflared` (`PR_SET_PDEATHSIG(SIGKILL)` на Linux),
//!   что даёт валидный HTTPS/WSS адрес `https://*.trycloudflare.com`.
//! - При закрытии `my-agents` или выключении удалённого доступа процесс мгновенно завершается.
//! - Чтобы iPhone не приходилось перепривязывать QR-кодом после перезапуска ПК, свежий адрес
//!   туннеля шифруется ключом сервера (`ChaCha20-Poly1305`, совместимо с Apple `CryptoKit`)
//!   и публикуется в приватный зашифрованный канал обнаружения (`ntfy.sh`).

use crate::proto::base64;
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
    pub fn start(
        port: u16,
        secret_hex: String,
        lan_urls: Vec<String>,
        ctx: egui::Context,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new(TunnelStatus::Starting));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        let s_stop = Arc::clone(&stop);
        let s_status = Arc::clone(&status);
        let s_child = Arc::clone(&child);

        let handle = std::thread::Builder::new()
            .name("remote-tunnel".into())
            .spawn(move || {
                tunnel_worker(port, secret_hex, lan_urls, s_stop, s_status, s_child, ctx);
            })
            .ok();

        Self {
            stop,
            status,
            child,
            thread: Mutex::new(handle),
        }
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
    lan_urls: Vec<String>,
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

                    let lan_clone = lan_urls.clone();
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
                                    if publish_discovery(t, &k, &pub_url, &lan_clone).is_ok() {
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
                                            if publish_discovery(t, &k, &pub_url, &lan_clone).is_ok() {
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
    let hash = sha256(&input);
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

fn publish_discovery(topic: &str, key: &[u8; 32], url: &str, lan_urls: &[String]) -> Result<(), String> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let payload = serde_json::json!({
        "url": url,
        "lan": lan_urls,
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

// ---------- Pure-Rust SHA-256 ----------

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];

    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

// ---------- Pure-Rust RFC 8439 ChaCha20-Poly1305 (CryptoKit-совместимый формат) ----------

fn quarter_round(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] ^= s[a];
    s[d] = s[d].rotate_left(16);

    s[c] = s[c].wrapping_add(s[d]);
    s[b] ^= s[c];
    s[b] = s[b].rotate_left(12);

    s[a] = s[a].wrapping_add(s[b]);
    s[d] ^= s[a];
    s[d] = s[d].rotate_left(8);

    s[c] = s[c].wrapping_add(s[d]);
    s[b] ^= s[c];
    s[b] = s[b].rotate_left(7);
}

fn chacha20_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut init = [0u32; 16];
    init[0] = 0x61707865;
    init[1] = 0x3320646e;
    init[2] = 0x79622d32;
    init[3] = 0x6b206574;
    for i in 0..8 {
        init[4 + i] = u32::from_le_bytes([
            key[4 * i],
            key[4 * i + 1],
            key[4 * i + 2],
            key[4 * i + 3],
        ]);
    }
    init[12] = counter;
    for i in 0..3 {
        init[13 + i] = u32::from_le_bytes([
            nonce[4 * i],
            nonce[4 * i + 1],
            nonce[4 * i + 2],
            nonce[4 * i + 3],
        ]);
    }

    let mut s = init;
    for _ in 0..10 {
        quarter_round(&mut s, 0, 4, 8, 12);
        quarter_round(&mut s, 1, 5, 9, 13);
        quarter_round(&mut s, 2, 6, 10, 14);
        quarter_round(&mut s, 3, 7, 11, 15);
        quarter_round(&mut s, 0, 5, 10, 15);
        quarter_round(&mut s, 1, 6, 11, 12);
        quarter_round(&mut s, 2, 7, 8, 13);
        quarter_round(&mut s, 3, 4, 9, 14);
    }

    let mut out = [0u8; 64];
    for i in 0..16 {
        let w = s[i].wrapping_add(init[i]);
        out[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

fn chacha20_xor(key: &[u8; 32], counter: u32, nonce: &[u8; 12], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut ctr = counter;
    for chunk in data.chunks(64) {
        let ks = chacha20_block(key, ctr, nonce);
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ ks[i]);
        }
        ctr = ctr.wrapping_add(1);
    }
    out
}

fn poly1305_mac(otk: &[u8; 32], msg: &[u8]) -> [u8; 16] {
    let t0 = u32::from_le_bytes([otk[0], otk[1], otk[2], otk[3]]) as u64;
    let t1 = u32::from_le_bytes([otk[4], otk[5], otk[6], otk[7]]) as u64;
    let t2 = u32::from_le_bytes([otk[8], otk[9], otk[10], otk[11]]) as u64;
    let t3 = u32::from_le_bytes([otk[12], otk[13], otk[14], otk[15]]) as u64;

    let r0 = t0 & 0x03ff_ffff;
    let r1 = ((t0 >> 26) | (t1 << 6)) & 0x03ff_ff03;
    let r2 = ((t1 >> 20) | (t2 << 12)) & 0x03ff_c0ff;
    let r3 = ((t2 >> 14) | (t3 << 18)) & 0x03f0_3fff;
    let r4 = (t3 >> 8) & 0x000f_ffff;

    let s1 = r1 * 5;
    let s2 = r2 * 5;
    let s3 = r3 * 5;
    let s4 = r4 * 5;

    let mut h0: u64 = 0;
    let mut h1: u64 = 0;
    let mut h2: u64 = 0;
    let mut h3: u64 = 0;
    let mut h4: u64 = 0;

    for chunk in msg.chunks(16) {
        let mut block = [0u8; 17];
        block[..chunk.len()].copy_from_slice(chunk);
        block[chunk.len()] = 1;

        let b0 = u32::from_le_bytes([block[0], block[1], block[2], block[3]]) as u64;
        let b1 = u32::from_le_bytes([block[4], block[5], block[6], block[7]]) as u64;
        let b2 = u32::from_le_bytes([block[8], block[9], block[10], block[11]]) as u64;
        let b3 = u32::from_le_bytes([block[12], block[13], block[14], block[15]]) as u64;
        let hibit = (block[16] as u64) << 24;

        h0 += b0 & 0x03ff_ffff;
        h1 += ((b0 >> 26) | (b1 << 6)) & 0x03ff_ffff;
        h2 += ((b1 >> 20) | (b2 << 12)) & 0x03ff_ffff;
        h3 += ((b2 >> 14) | (b3 << 18)) & 0x03ff_ffff;
        h4 += (b3 >> 8) | hibit;

        let d0 = (h0 as u128) * (r0 as u128)
            + (h1 as u128) * (s4 as u128)
            + (h2 as u128) * (s3 as u128)
            + (h3 as u128) * (s2 as u128)
            + (h4 as u128) * (s1 as u128);
        let mut d1 = (h0 as u128) * (r1 as u128)
            + (h1 as u128) * (r0 as u128)
            + (h2 as u128) * (s4 as u128)
            + (h3 as u128) * (s3 as u128)
            + (h4 as u128) * (s2 as u128);
        let mut d2 = (h0 as u128) * (r2 as u128)
            + (h1 as u128) * (r1 as u128)
            + (h2 as u128) * (r0 as u128)
            + (h3 as u128) * (s4 as u128)
            + (h4 as u128) * (s3 as u128);
        let mut d3 = (h0 as u128) * (r3 as u128)
            + (h1 as u128) * (r2 as u128)
            + (h2 as u128) * (r1 as u128)
            + (h3 as u128) * (r0 as u128)
            + (h4 as u128) * (s4 as u128);
        let mut d4 = (h0 as u128) * (r4 as u128)
            + (h1 as u128) * (r3 as u128)
            + (h2 as u128) * (r2 as u128)
            + (h3 as u128) * (r1 as u128)
            + (h4 as u128) * (r0 as u128);

        let mut c = (d0 >> 26) as u64;
        h0 = (d0 as u64) & 0x03ff_ffff;
        d1 += c as u128;
        c = (d1 >> 26) as u64;
        h1 = (d1 as u64) & 0x03ff_ffff;
        d2 += c as u128;
        c = (d2 >> 26) as u64;
        h2 = (d2 as u64) & 0x03ff_ffff;
        d3 += c as u128;
        c = (d3 >> 26) as u64;
        h3 = (d3 as u64) & 0x03ff_ffff;
        d4 += c as u128;
        c = (d4 >> 26) as u64;
        h4 = (d4 as u64) & 0x03ff_ffff;
        h0 += c * 5;
        c = h0 >> 26;
        h0 &= 0x03ff_ffff;
        h1 += c;
    }

    let mut c = h1 >> 26;
    h1 &= 0x03ff_ffff;
    h2 += c;
    c = h2 >> 26;
    h2 &= 0x03ff_ffff;
    h3 += c;
    c = h3 >> 26;
    h3 &= 0x03ff_ffff;
    h4 += c;
    c = h4 >> 26;
    h4 &= 0x03ff_ffff;
    h0 += c * 5;
    c = h0 >> 26;
    h0 &= 0x03ff_ffff;
    h1 += c;

    let mut g0 = h0.wrapping_add(5);
    c = g0 >> 26;
    g0 &= 0x03ff_ffff;
    let mut g1 = h1.wrapping_add(c);
    c = g1 >> 26;
    g1 &= 0x03ff_ffff;
    let mut g2 = h2.wrapping_add(c);
    c = g2 >> 26;
    g2 &= 0x03ff_ffff;
    let mut g3 = h3.wrapping_add(c);
    c = g3 >> 26;
    g3 &= 0x03ff_ffff;
    let g4 = h4.wrapping_add(c).wrapping_sub(1 << 26);

    let mask = (g4 >> 63).wrapping_sub(1);
    g0 &= mask;
    g1 &= mask;
    g2 &= mask;
    g3 &= mask;
    let g4_m = g4 & mask;
    let nmask = !mask;
    h0 = (h0 & nmask) | g0;
    h1 = (h1 & nmask) | g1;
    h2 = (h2 & nmask) | g2;
    h3 = (h3 & nmask) | g3;
    h4 = (h4 & nmask) | g4_m;

    let mut f0 = ((h0) | (h1 << 26)) & 0xffff_ffff;
    let mut f1 = ((h1 >> 6) | (h2 << 20)) & 0xffff_ffff;
    let mut f2 = ((h2 >> 12) | (h3 << 14)) & 0xffff_ffff;
    let mut f3 = ((h3 >> 18) | (h4 << 8)) & 0xffff_ffff;

    f0 += u32::from_le_bytes([otk[16], otk[17], otk[18], otk[19]]) as u64;
    f1 += (f0 >> 32) + u32::from_le_bytes([otk[20], otk[21], otk[22], otk[23]]) as u64;
    f2 += (f1 >> 32) + u32::from_le_bytes([otk[24], otk[25], otk[26], otk[27]]) as u64;
    f3 += (f2 >> 32) + u32::from_le_bytes([otk[28], otk[29], otk[30], otk[31]]) as u64;

    let mut tag = [0u8; 16];
    tag[0..4].copy_from_slice(&(f0 as u32).to_le_bytes());
    tag[4..8].copy_from_slice(&(f1 as u32).to_le_bytes());
    tag[8..12].copy_from_slice(&(f2 as u32).to_le_bytes());
    tag[12..16].copy_from_slice(&(f3 as u32).to_le_bytes());
    tag
}

fn poly1305_aead_tag(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ciphertext: &[u8]) -> [u8; 16] {
    let block0 = chacha20_block(key, 0, nonce);
    let mut otk = [0u8; 32];
    otk.copy_from_slice(&block0[..32]);

    let mut mac_data = Vec::with_capacity(aad.len() + ciphertext.len() + 48);
    mac_data.extend_from_slice(aad);
    let aad_pad = (16 - (aad.len() % 16)) % 16;
    mac_data.resize(mac_data.len() + aad_pad, 0);
    mac_data.extend_from_slice(ciphertext);
    let ct_pad = (16 - (ciphertext.len() % 16)) % 16;
    mac_data.resize(mac_data.len() + ct_pad, 0);
    mac_data.extend_from_slice(&(aad.len() as u64).to_le_bytes());
    mac_data.extend_from_slice(&(ciphertext.len() as u64).to_le_bytes());

    poly1305_mac(&otk, &mac_data)
}

/// Шифрует `plaintext` и возвращает `nonce (12B) || ciphertext || tag (16B)` —
/// точный формат `CryptoKit.ChaChaPoly.SealedBox(combined:)`.
pub fn chacha20_poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], plaintext: &[u8]) -> Vec<u8> {
    let ct = chacha20_xor(key, 1, nonce, plaintext);
    let tag = poly1305_aead_tag(key, nonce, &[], &ct);
    let mut out = Vec::with_capacity(12 + ct.len() + 16);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    out.extend_from_slice(&tag);
    out
}

pub fn chacha20_poly1305_open(key: &[u8; 32], combined: &[u8]) -> Option<Vec<u8>> {
    if combined.len() < 28 {
        return None;
    }
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&combined[..12]);
    let ct = &combined[12..combined.len() - 16];
    let tag = &combined[combined.len() - 16..];
    let expected = poly1305_aead_tag(key, &nonce, &[], ct);
    let mut diff = 0u8;
    for i in 0..16 {
        diff |= tag[i] ^ expected[i];
    }
    if diff != 0 {
        return None;
    }
    Some(chacha20_xor(key, 1, &nonce, ct))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_rfc_vector() {
        let h = sha256(b"abc");
        assert_eq!(
            bytes_to_hex(&h),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn chacha20_poly1305_rfc8439_vector() {
        // RFC 8439 Section 2.8.2 test vector
        let key: [u8; 32] = [
            0x80, 0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
            0x88, 0x89, 0x8a, 0x8b, 0x8c, 0x8d, 0x8e, 0x8f,
            0x90, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97,
            0x98, 0x99, 0x9a, 0x9b, 0x9c, 0x9d, 0x9e, 0x9f,
        ];
        let nonce: [u8; 12] = [
            0x07, 0x00, 0x00, 0x00, 0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47,
        ];
        let aad: [u8; 12] = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let ct = chacha20_xor(&key, 1, &nonce, pt);
        let tag = poly1305_aead_tag(&key, &nonce, &aad, &ct);
        assert_eq!(
            bytes_to_hex(&tag),
            "1ae10b594f09e26a7e902ecbd0600691"
        );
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
