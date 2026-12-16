//! Встроенный сервер удалённого доступа для iPhone.
//!
//! Снаружи он принимает только одно: WebSocket `/e2e`, внутри которого всё зашифровано
//! ключами ПК и привязанного телефона (см. `e2e.rs`). Запросы приложения — обычный HTTP/1.1,
//! но идут они потоками внутри этого шифра (см. `session.rs`). Телефон приходит либо напрямую
//! по локальной сети, либо через встроенный туннель Cloudflare; для сервера разницы нет.

mod api;
pub mod apns;
pub mod e2e;
#[cfg(test)]
mod fixture_server;
pub mod qr;
mod session;
pub mod tunnel;

use crate::config::{Account, PairedDevice, Pick, Provider};
use crate::proto::{base64, Mode, ModelInfo};
use crate::store::Msg;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration as StdDuration, Instant};

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 28 * 1024 * 1024;
const MAX_UPLOAD_DECODED_BYTES: usize = 20 * 1024 * 1024;
#[cfg(test)]
const MAX_WS_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// Больше адресов локальной сети в QR не влезает.
const MAX_LAN_HOSTS: usize = 3;
const HTTP_TIMEOUT: StdDuration = StdDuration::from_secs(30);
const WS_READ_TIMEOUT: StdDuration = StdDuration::from_secs(90);
const PAIR_RATE_WINDOW: StdDuration = StdDuration::from_secs(300);
const PAIR_RATE_MAX_ATTEMPTS: usize = 10;
const PAIRING_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

// ---------- Публичные типы API ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteChatMeta {
    pub id: String,
    pub folder: String,
    pub title: String,
    pub updated_at: DateTime<Utc>,
    pub provider: Option<Provider>,
    pub running: bool,
    pub pending_approvals: usize,
    pub pending_asks: usize,
    /// Название прямо сейчас придумывает ИИ.
    #[serde(default)]
    pub titling: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteNode {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub chats: Vec<RemoteChatMeta>,
    pub children: Vec<RemoteNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteLimit {
    pub label: String,
    pub used_pct: f32,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAccountLimit {
    pub id: String,
    pub label: String,
    pub logged_in: Option<bool>,
    pub who: Option<String>,
    pub plan: Option<String>,
    pub exhausted: bool,
    /// У Antigravity лимиты Gemini и Claude/GPT раздельные: это состояние вторых.
    #[serde(default)]
    pub exhausted_third_party: bool,
    pub limits: Vec<RemoteLimit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteProviderLimits {
    pub provider: Provider,
    pub accounts: Vec<RemoteAccountLimit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteSnapshot {
    pub server_name: String,
    pub tree: Vec<RemoteNode>,
    pub no_folder_chats: Vec<RemoteChatMeta>,
    pub pinned: Vec<RemoteChatMeta>,
    pub open_chat: Option<String>,
    pub pick: Pick,
    pub catalogs: HashMap<Provider, Vec<ModelInfo>>,
    pub limits: Vec<RemoteProviderLimits>,
    /// Выбор для нового чата (с родным режимом); `pick` — выбор чата, открытого на ПК.
    #[serde(default)]
    pub new_chat_pick: Option<Pick>,
    /// Родные режимы разрешений каждого провайдера с подписями, как на ПК.
    #[serde(default)]
    pub modes: HashMap<Provider, RemoteModes>,
    /// Id новейших моделей: остальные под «Ещё модели».
    #[serde(default)]
    pub catalog_main: HashMap<Provider, Vec<String>>,
    #[serde(default)]
    pub prompt_suggestions: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteMode {
    pub id: Mode,
    pub label: String,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteModes {
    /// Режим, который встанет при переходе на этого провайдера.
    pub default: Mode,
    pub options: Vec<RemoteMode>,
}

impl Default for RemoteSnapshot {
    fn default() -> Self {
        Self {
            server_name: "My Agents".into(),
            tree: Vec::new(),
            no_folder_chats: Vec::new(),
            pinned: Vec::new(),
            open_chat: None,
            pick: Pick {
                provider: Provider::Claude,
                model: None,
                effort: None,
                mode: Mode::Ask,
                ultra: false,
                fast: false,
            },
            catalogs: HashMap::new(),
            limits: Vec::new(),
            new_chat_pick: None,
            modes: HashMap::new(),
            catalog_main: HashMap::new(),
            prompt_suggestions: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteQueuedMsg {
    pub id: String,
    pub text: String,
    pub files: Vec<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteApprovalOption {
    pub id: String,
    pub label: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteApproval {
    pub index: usize,
    pub title: String,
    pub detail: String,
    /// Пояснение агента, зачем это действие (на ПК оно под заголовком карточки).
    #[serde(default)]
    pub description: String,
    pub options: Vec<RemoteApprovalOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAskOption {
    pub label: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAskQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<RemoteAskOption>,
    pub multi: bool,
    pub other: bool,
    pub secret: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAsk {
    pub index: usize,
    pub title: String,
    pub detail: String,
    pub questions: Vec<RemoteAskQuestion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteReplyOption {
    /// То, что отправится в чат.
    pub value: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteReplyOptions {
    pub question: String,
    pub options: Vec<RemoteReplyOption>,
    /// Сколько первых строк ответа остаётся, когда вопрос и список показаны карточкой.
    pub keep_lines: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteChatDetail {
    pub id: String,
    pub folder: String,
    pub title: String,
    pub provider: Option<Provider>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Mode,
    pub ultra: bool,
    pub fast: bool,
    pub running: bool,
    pub can_steer: bool,
    pub interrupt_for_queue: bool,
    pub context: Option<(u64, u64)>,
    pub messages: Vec<Msg>,
    pub queue: Vec<RemoteQueuedMsg>,
    pub approvals: Vec<RemoteApproval>,
    pub asks: Vec<RemoteAsk>,
    /// Родной режим разрешений (`mode` выше урезан до четырёх для старых клиентов).
    #[serde(default)]
    pub native_mode: Option<Mode>,
    #[serde(default)]
    pub reply_chips: Vec<String>,
    #[serde(default)]
    pub reply_options: Option<RemoteReplyOptions>,
}

// ---------- Команды к App ----------

pub enum RemoteCmd {
    CreateChat {
        folder_node: Option<String>,
        text: String,
        files: Vec<PathBuf>,
        reply: Sender<Result<Option<String>, String>>,
    },
    SendMessage {
        chat_id: String,
        folder: PathBuf,
        text: String,
        files: Vec<PathBuf>,
        reply: Sender<Result<(), String>>,
    },
    Stop {
        chat_id: String,
    },
    /// `idx` считается по очереди, которую видит клиент; `msg_id` точнее, если прислан.
    SendQueuedNow {
        chat_id: String,
        idx: usize,
        msg_id: Option<String>,
    },
    CancelQueued {
        chat_id: String,
        idx: usize,
        msg_id: Option<String>,
    },
    /// Забрать сообщение из очереди обратно в поле ввода телефона.
    TakeQueued {
        chat_id: String,
        idx: usize,
        msg_id: Option<String>,
        reply: Sender<Option<(String, Vec<String>)>>,
    },
    AnswerApproval {
        chat_id: String,
        idx: usize,
        option_id: String,
        /// «Добавить заметку»: уходит агенту следующим сообщением.
        note: Option<String>,
    },
    AnswerAsk {
        chat_id: String,
        idx: usize,
        answers: Option<Vec<Vec<String>>>,
    },
    RenameChat {
        chat_id: String,
        folder: PathBuf,
        title: String,
    },
    DeleteChat {
        chat_id: String,
        folder: PathBuf,
    },
    /// `chat_id`: None — старый клиент (чат, открытый на ПК), пустая строка — только новые чаты.
    SetPick {
        pick: Pick,
        chat_id: Option<String>,
        folder: Option<PathBuf>,
    },
    SetPinned {
        chat_id: String,
        folder: PathBuf,
        pinned: bool,
    },
    /// Изменить сообщение пользователя или повторить ответ (`text: None`).
    Resend {
        chat_id: String,
        folder: PathBuf,
        index: usize,
        uuid: Option<String>,
        text: Option<String>,
        rollback: bool,
        reply: Sender<Result<(), String>>,
    },
    Commands {
        provider: Provider,
        reply: Sender<Vec<(String, String)>>,
    },
    AddFolder {
        path: PathBuf,
        parent: Option<String>,
        reply: Sender<Result<String, String>>,
    },
    SetSuggestions {
        on: bool,
    },
    RefreshLimits,
    Accounts {
        reply: Sender<Vec<Account>>,
    },
    OpenChatForRemote {
        chat_id: String,
        folder: PathBuf,
        reply: Sender<Option<RemoteChatDetail>>,
    },
    DevicePaired(PairedDevice),
    RegisterPush {
        device_id: String,
        apns_token: String,
        sandbox: bool,
        muted_kinds: Vec<String>,
    },
}

// ---------- Сопряжение ----------

#[derive(Debug, Clone)]
pub struct PairingSession {
    pub code: String,
    pub expires_at: DateTime<Utc>,
}

impl PairingSession {
    fn new() -> Self {
        let mut code = String::with_capacity(12);
        for _ in 0..12 {
            let idx = (rand::random::<u8>() as usize) % PAIRING_ALPHABET.len();
            code.push(PAIRING_ALPHABET[idx] as char);
        }
        Self {
            code,
            expires_at: Utc::now() + Duration::minutes(3),
        }
    }
}

// ---------- Внутреннее состояние сервера ----------

struct CachedChat {
    detail: RemoteChatDetail,
    last_json: String,
}

enum WsOut {
    Text(String),
    Chat(String),
    State(String),
    Pong(Vec<u8>),
    /// Кусок HTTP-ответа в потоке.
    Data(u32, Vec<u8>),
    End(u32),
    Reset(u32),
    Close,
}

struct WsClient {
    conn_id: u64,
    device_id: String,
    tx: Sender<WsOut>,
    subscribed_chat: Option<String>,
}

struct ServerState {
    shutdown: AtomicBool,
    next_conn_id: AtomicU64,
    cmd_tx: Sender<RemoteCmd>,
    ctx: egui::Context,
    devices: Mutex<Vec<PairedDevice>>,
    allowed_roots: Mutex<Vec<PathBuf>>,
    snapshot: Mutex<RemoteSnapshot>,
    last_snapshot_json: Mutex<Option<String>>,
    chats: Mutex<HashMap<String, CachedChat>>,
    pairing: Mutex<Option<PairingSession>>,
    pair_rate: Mutex<HashMap<IpAddr, Vec<Instant>>>,
    ws_clients: Mutex<Vec<WsClient>>,
    discovery: Option<(String, String)>,
    server_key: e2e::KeyPair,
    port: u16,
    tunnel_status: Mutex<Option<Arc<Mutex<tunnel::TunnelStatus>>>>,
}

impl ServerState {
    fn send_cmd(&self, cmd: RemoteCmd) {
        let _ = self.cmd_tx.send(cmd);
        self.ctx.request_repaint();
    }

    /// Привязанное устройство по постоянному ключу телефона из рукопожатия.
    fn device_by_key(&self, key: &[u8; 32]) -> Option<PairedDevice> {
        let hex = e2e::to_hex(key);
        let devices = self.devices.lock().unwrap_or_else(|e| e.into_inner());
        devices.iter().find(|d| d.public_key.eq_ignore_ascii_case(&hex)).cloned()
    }

    fn tunnel_url(&self) -> Option<String> {
        let guard = self.tunnel_status.lock().unwrap_or_else(|e| e.into_inner());
        let status = guard.as_ref()?.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match status {
            tunnel::TunnelStatus::Ready(url) => Some(url),
            _ => None,
        }
    }

    /// Текущие дороги к ПК: телефон запоминает их, чтобы дома ходить напрямую.
    fn endpoints_msg(&self) -> String {
        serde_json::json!({
            "type": "endpoints",
            "lan": detect_lan_hosts(self.port),
            "tunnel": self.tunnel_url(),
        })
        .to_string()
    }

    fn check_pair_rate_limit(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let mut guard = self.pair_rate.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() > 1024 {
            guard.retain(|_, times| {
                times.retain(|t| now.saturating_duration_since(*t) < PAIR_RATE_WINDOW);
                !times.is_empty()
            });
        }
        let entry = guard.entry(ip).or_default();
        entry.retain(|t| now.saturating_duration_since(*t) < PAIR_RATE_WINDOW);
        if entry.len() >= PAIR_RATE_MAX_ATTEMPTS {
            return false;
        }
        entry.push(now);
        true
    }

    fn broadcast_ws_all(&self, msg: String) {
        let mut clients = self.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|c| c.tx.send(WsOut::Text(msg.clone())).is_ok());
    }

    fn broadcast_ws_state(&self, msg: String) {
        let mut clients = self.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|c| c.tx.send(WsOut::State(msg.clone())).is_ok());
    }

    fn broadcast_ws_chat(&self, chat_id: &str, msg: String) {
        let mut clients = self.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|c| {
            if c.subscribed_chat.as_deref() == Some(chat_id) {
                c.tx.send(WsOut::Chat(msg.clone())).is_ok()
            } else {
                true
            }
        });
    }

    fn current_snapshot_msg(&self) -> Option<String> {
        if let Some(json) = self.last_snapshot_json.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return Some(format!(r#"{{"type":"state","snapshot":{json}}}"#));
        }
        let snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        serde_json::to_string(&snap)
            .ok()
            .map(|json| format!(r#"{{"type":"state","snapshot":{json}}}"#))
    }
}

// ---------- RemoteServer ----------

pub struct RemoteServer {
    inner: Arc<ServerState>,
    local_addr: SocketAddr,
    accept_handle: Mutex<Option<JoinHandle<()>>>,
    tunnel: Option<tunnel::TunnelHandle>,
}

impl RemoteServer {
    /// Без туннеля и со случайным ключом — для тестов.
    #[cfg(test)]
    pub fn start(
        bind: &str,
        port: u16,
        devices: Vec<PairedDevice>,
        cmd_tx: Sender<RemoteCmd>,
        ctx: egui::Context,
    ) -> Result<RemoteServer, String> {
        Self::start_with(bind, port, devices, cmd_tx, ctx, e2e::KeyPair::generate(), None)
    }

    /// `server_key` — постоянный ключ ПК, его открытая часть уходит телефону в QR.
    /// `tunnel_secret` включает туннель Cloudflare и зашифрованную публикацию его адреса.
    pub fn start_with(
        bind: &str,
        port: u16,
        devices: Vec<PairedDevice>,
        cmd_tx: Sender<RemoteCmd>,
        ctx: egui::Context,
        server_key: e2e::KeyPair,
        tunnel_secret: Option<String>,
    ) -> Result<RemoteServer, String> {
        let addr = format!("{bind}:{port}");
        let listener = TcpListener::bind(&addr).map_err(|e| format!("bind {addr}: {e}"))?;
        let local_addr = listener.local_addr().map_err(|e| format!("local_addr: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("set_nonblocking: {e}"))?;

        let discovery = tunnel_secret
            .as_deref()
            .and_then(tunnel::discovery_credentials);

        let inner = Arc::new(ServerState {
            shutdown: AtomicBool::new(false),
            next_conn_id: AtomicU64::new(1),
            cmd_tx,
            ctx: ctx.clone(),
            devices: Mutex::new(devices),
            allowed_roots: Mutex::new(Vec::new()),
            snapshot: Mutex::new(RemoteSnapshot::default()),
            last_snapshot_json: Mutex::new(None),
            chats: Mutex::new(HashMap::new()),
            pairing: Mutex::new(None),
            pair_rate: Mutex::new(HashMap::new()),
            ws_clients: Mutex::new(Vec::new()),
            discovery,
            server_key,
            port: local_addr.port(),
            tunnel_status: Mutex::new(None),
        });

        let state = Arc::clone(&inner);
        let handle = std::thread::Builder::new()
            .name("remote-server".into())
            .spawn(move || accept_loop(listener, state))
            .map_err(|e| format!("spawn remote-server: {e}"))?;

        let tunnel = tunnel_secret.map(|secret| tunnel::TunnelHandle::start(local_addr.port(), secret, ctx));
        if let Some(t) = tunnel.as_ref() {
            *inner.tunnel_status.lock().unwrap_or_else(|e| e.into_inner()) = Some(t.status_handle());
        }

        Ok(RemoteServer {
            inner,
            local_addr,
            accept_handle: Mutex::new(Some(handle)),
            tunnel,
        })
    }

    pub fn stop(&self) {
        if let Some(t) = self.tunnel.as_ref() {
            t.stop();
        }
        self.inner.shutdown.store(true, Ordering::SeqCst);
        {
            let mut clients = self.inner.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
            for c in clients.drain(..) {
                let _ = c.tx.send(WsOut::Close);
            }
        }
        if let Some(h) = self.accept_handle.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
    }

    pub fn tunnel_status(&self) -> tunnel::TunnelStatus {
        match self.tunnel.as_ref() {
            Some(t) => t.status(),
            None => tunnel::TunnelStatus::Off,
        }
    }

    pub fn tunnel_url(&self) -> Option<String> {
        self.tunnel.as_ref().and_then(|t| t.url())
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    #[cfg(test)]
    pub fn server_public_key(&self) -> [u8; 32] {
        self.inner.server_key.public()
    }

    /// Ссылка для QR: ключ ПК, одноразовый код и дороги — туннель (если уже поднят) и локальная сеть.
    pub fn pairing_link(&self, session: &PairingSession) -> String {
        pairing_uri(
            &self.inner.server_key.public(),
            &session.code,
            self.tunnel_url().as_deref(),
            &detect_lan_hosts(self.local_addr.port()),
        )
    }

    pub fn sync_devices(&self, devices: Vec<PairedDevice>) {
        let valid_ids: HashSet<String> = devices.iter().map(|d| d.id.clone()).collect();
        *self.inner.devices.lock().unwrap_or_else(|e| e.into_inner()) = devices;
        let mut clients = self.inner.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|c| {
            if valid_ids.contains(&c.device_id) {
                true
            } else {
                let _ = c.tx.send(WsOut::Close);
                false
            }
        });
    }

    pub fn sync_allowed_roots(&self, roots: Vec<PathBuf>) {
        *self.inner.allowed_roots.lock().unwrap_or_else(|e| e.into_inner()) = roots;
    }

    pub fn publish_snapshot(&self, snap: RemoteSnapshot) {
        let Ok(json) = serde_json::to_string(&snap) else {
            return;
        };
        *self.inner.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = snap;
        let changed = {
            let mut last = self.inner.last_snapshot_json.lock().unwrap_or_else(|e| e.into_inner());
            if last.as_deref() == Some(json.as_str()) {
                false
            } else {
                *last = Some(json.clone());
                true
            }
        };
        if changed {
            let msg = format!(r#"{{"type":"state","snapshot":{json}}}"#);
            self.inner.broadcast_ws_state(msg);
        }
    }

    pub fn publish_chat(&self, detail: RemoteChatDetail) {
        let Ok(json) = serde_json::to_string(&detail) else {
            return;
        };
        let chat_id = detail.id.clone();
        let changed = {
            let mut chats = self.inner.chats.lock().unwrap_or_else(|e| e.into_inner());
            let is_changed = chats.get(&chat_id).map(|c| c.last_json != json).unwrap_or(true);
            chats.insert(
                chat_id.clone(),
                CachedChat {
                    detail,
                    last_json: json.clone(),
                },
            );
            is_changed
        };
        if changed {
            let msg = format!(r#"{{"type":"chat","chat":{json}}}"#);
            self.inner.broadcast_ws_chat(&chat_id, msg);
        }
    }

    pub fn broadcast_event(&self, kind: &str, chat_id: &str, title: &str, body: &str) {
        let msg = serde_json::json!({
            "type": "event",
            "kind": kind,
            "chat_id": chat_id,
            "title": title,
            "body": body,
        })
        .to_string();
        self.inner.broadcast_ws_all(msg);
    }

    pub fn start_pairing(&self) -> PairingSession {
        let session = PairingSession::new();
        *self.inner.pairing.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.clone());
        session
    }

    pub fn active_pairing(&self) -> Option<PairingSession> {
        let mut guard = self.inner.pairing.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(s) if s.expires_at > Utc::now() => Some(s.clone()),
            Some(_) => {
                *guard = None;
                None
            }
            None => None,
        }
    }

    pub fn clear_pairing(&self) {
        *self.inner.pairing.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn online_devices(&self) -> HashSet<String> {
        let clients = self.inner.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.iter().map(|c| c.device_id.clone()).collect()
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------- Адреса в локальной сети и ссылка привязки ----------

fn is_private_lan_ipv4(ip: &str) -> bool {
    let Ok(addr) = ip.parse::<std::net::Ipv4Addr>() else {
        return false;
    };
    let o = addr.octets();
    o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
}

/// Сети Docker, VPN и виртуальных машин телефону не видны, их адреса в QR не нужны.
fn is_virtual_iface(name: &str) -> bool {
    const PREFIXES: [&str; 19] = [
        "lo", "docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "tailscale", "tun", "tap", "wg", "zt",
        "podman", "cni", "flannel", "cali", "kube", "lxc", "lxd",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

fn parse_lan_hosts(ip_addr_output: &str, port: u16) -> Vec<String> {
    let mut hosts = Vec::new();
    for line in ip_addr_output.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let iface = parts.get(1).map(|s| s.trim_end_matches(':')).unwrap_or("");
        let Some(pos) = parts.iter().position(|&p| p == "inet") else {
            continue;
        };
        let Some(ip) = parts.get(pos + 1).and_then(|c| c.split('/').next()) else {
            continue;
        };
        if is_virtual_iface(iface) || !is_private_lan_ipv4(ip) {
            continue;
        }
        let host = format!("{ip}:{port}");
        if !hosts.contains(&host) {
            hosts.push(host);
        }
        if hosts.len() == MAX_LAN_HOSTS {
            break;
        }
    }
    hosts
}

/// Адреса ПК в локальной сети вида `192.168.1.42:8787`. Окно настроек спрашивает их каждый кадр,
/// поэтому ответ `ip` живёт 10 секунд.
pub fn detect_lan_hosts(port: u16) -> Vec<String> {
    static CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !cache.as_ref().is_some_and(|(at, _)| at.elapsed() < StdDuration::from_secs(10)) {
        let text = Command::new("ip")
            .args(["-4", "-o", "addr", "show"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        *cache = Some((Instant::now(), text));
    }
    parse_lan_hosts(cache.as_ref().map(|(_, t)| t.as_str()).unwrap_or(""), port)
}

/// `myagents://pair?v=2&k=<ключ ПК>&c=<код>&t=<поддомен туннеля>&l=<ip:порт,…>`.
/// Все части состоят из букв, цифр, `-_.:,`, поэтому кодировать их не нужно.
pub fn pairing_uri(server_key: &[u8; 32], code: &str, tunnel: Option<&str>, lan: &[String]) -> String {
    let mut uri = format!("myagents://pair?v=2&k={}&c={code}", e2e::b64url(server_key));
    if let Some(url) = tunnel {
        let host = url.trim_end_matches('/').trim_start_matches("https://");
        if let Some(sub) = host.strip_suffix(".trycloudflare.com") {
            uri.push_str(&format!("&t={sub}"));
        }
    }
    // Длинный список адресов не влезет в QR: лишние отбрасываем, остальные телефон узнает при подключении.
    let mut lan = lan.to_vec();
    loop {
        let candidate = if lan.is_empty() { uri.clone() } else { format!("{uri}&l={}", lan.join(",")) };
        if lan.is_empty() || qr::encode(candidate.as_bytes()).is_some() {
            return candidate;
        }
        lan.pop();
    }
}

// ---------- Криптография и кодирование ----------

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(data.len() + 72);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

pub fn ws_accept(key: &str) -> String {
    const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut input = Vec::with_capacity(key.trim().len() + GUID.len());
    input.extend_from_slice(key.trim().as_bytes());
    input.extend_from_slice(GUID.as_bytes());
    base64(&sha1(&input))
}

pub fn base64_decode(s: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = s
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 length".into());
    }
    if clean.is_empty() {
        return Ok(Vec::new());
    }

    let val = |b: u8| -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 byte: {b}")),
        }
    };

    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    let total_chunks = clean.len() / 4;
    for (ci, chunk) in clean.as_chunks::<4>().0.iter().enumerate() {
        let is_last = ci + 1 == total_chunks;
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;

        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err("invalid base64 padding".into());
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err("invalid base64 padding".into());
            }
            let c = val(chunk[2])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = val(chunk[2])?;
            let d = val(chunk[3])?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= (x ^ y) as usize;
    }
    diff == 0
}

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_start_matches('.');
    let without_dots = trimmed.replace("..", "_");
    let clipped: String = without_dots.chars().take(120).collect();
    if clipped.is_empty() {
        "upload.bin".into()
    } else {
        clipped
    }
}

fn is_path_allowed(path: &Path, roots: &[PathBuf]) -> bool {
    let Ok(canon) = std::fs::canonicalize(path) else {
        return false;
    };
    roots.iter().any(|root| {
        std::fs::canonicalize(root)
            .map(|r| canon.starts_with(&r))
            .unwrap_or(false)
    })
}

#[cfg(test)]
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if url_decode(k) == key {
            return Some(url_decode(v));
        }
    }
    None
}

// ---------- Цикл приёма соединений и HTTP-обработка ----------

fn accept_loop(listener: TcpListener, state: Arc<ServerState>) {
    while !state.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let st = Arc::clone(&state);
                let _ = std::thread::Builder::new()
                    .name("remote-conn".into())
                    .spawn(move || handle_connection(stream, peer, st));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(StdDuration::from_millis(50));
            }
            Err(_) => {
                std::thread::sleep(StdDuration::from_millis(50));
            }
        }
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    /// Постоянный ключ телефона из рукопожатия; по нему проверяется доступ.
    client_key: [u8; 32],
}

enum ParseHttpError {
    Io,
    TooLarge,
    BadRequest(&'static str),
}

/// Строка запроса и заголовки; тело читается отдельно (большие загрузки пишутся сразу на диск).
fn read_http_head<R: BufRead>(reader: &mut R) -> Result<(HttpRequest, usize), ParseHttpError> {
    let mut header_bytes = 0usize;
    let mut request_line = String::new();
    let n = reader.read_line(&mut request_line).map_err(|_| ParseHttpError::Io)?;
    if n == 0 {
        return Err(ParseHttpError::Io);
    }
    header_bytes += n;
    if header_bytes > MAX_HTTP_HEADER_BYTES {
        return Err(ParseHttpError::BadRequest("headers too large"));
    }

    let trimmed = request_line.trim_end_matches(['\r', '\n']);
    let mut parts = trimmed.split_whitespace();
    let method = parts
        .next()
        .ok_or(ParseHttpError::BadRequest("missing method"))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or(ParseHttpError::BadRequest("missing target"))?;
    let _version = parts
        .next()
        .ok_or(ParseHttpError::BadRequest("missing version"))?;

    let (raw_path, query) = target.split_once('?').unwrap_or((target, ""));

    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).map_err(|_| ParseHttpError::Io)?;
        if n == 0 {
            return Err(ParseHttpError::BadRequest("unexpected eof in headers"));
        }
        header_bytes += n;
        if header_bytes > MAX_HTTP_HEADER_BYTES {
            return Err(ParseHttpError::BadRequest("headers too large"));
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length = match headers.get("content-length") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| ParseHttpError::BadRequest("invalid content-length"))?,
        None => 0,
    };

    Ok((
        HttpRequest {
            method,
            path: raw_path.to_string(),
            query: query.to_string(),
            headers,
            body: Vec::new(),
            client_key: [0; 32],
        },
        content_length,
    ))
}

fn read_http_body<R: BufRead>(reader: &mut R, req: &mut HttpRequest, content_length: usize) -> Result<(), ParseHttpError> {
    if content_length > MAX_HTTP_BODY_BYTES {
        return Err(ParseHttpError::TooLarge);
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|_| ParseHttpError::BadRequest("incomplete body"))?;
    }
    req.body = body;
    Ok(())
}

/// Открыто снаружи только две вещи: `/e2e` (всё остальное идёт внутри шифра) и `/api/health`,
/// по которому ПК проверяет, что туннель живой.
fn handle_connection(stream: TcpStream, peer: SocketAddr, state: Arc<ServerState>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HTTP_TIMEOUT));
    let _ = stream.set_write_timeout(Some(HTTP_TIMEOUT));

    let mut reader = BufReader::new(stream);
    let req = match read_http_head(&mut reader) {
        Ok((req, _)) => req,
        Err(ParseHttpError::BadRequest(msg)) => {
            send_json_err(reader.get_mut(), 400, "Bad Request", msg);
            return;
        }
        Err(_) => return,
    };

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/e2e") => session::handle_e2e(reader, &req, peer, state),
        ("GET", "/api/health") => send_json(reader.get_mut(), 200, "OK", &serde_json::json!({ "ok": true })),
        _ => send_json_err(reader.get_mut(), 404, "Not Found", "not found"),
    }
}

/// Доступ есть у телефона, чей ключ сейчас записан в привязанных устройствах.
fn require_auth(req: &HttpRequest, state: &ServerState, writer: &mut dyn Write) -> Option<PairedDevice> {
    if let Some(dev) = state.device_by_key(&req.client_key) {
        Some(dev)
    } else {
        send_json_err(writer, 401, "Unauthorized", "unauthorized");
        None
    }
}

fn route_http(
    w: &mut dyn Write,
    req: &HttpRequest,
    segs: &[&str],
    session: &session::Session,
    state: &ServerState,
) {
    match (req.method.as_str(), segs) {
        ("GET", ["api", "health"]) => {
            let v = serde_json::json!({
                "ok": true,
                "name": "My Agents",
                "version": env!("CARGO_PKG_VERSION"),
            });
            send_json(w, 200, "OK", &v);
        }

        ("POST", ["api", "pair"]) => handle_pair(w, req, session, state),

        ("GET", ["api", "state"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            let snap = state.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone();
            send_json(w, 200, "OK", &snap);
        }

        ("POST", ["api", "chats"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            handle_create_chat(w, req, state);
        }

        ("GET", ["api", "chats", chat_id]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            handle_get_chat(w, req, chat_id, state);
        }

        ("DELETE", ["api", "chats", chat_id]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            let Some(folder) = resolve_folder(req, chat_id, state) else {
                send_json_err(w, 400, "Bad Request", "missing folder");
                return;
            };
            state.chats.lock().unwrap_or_else(|e| e.into_inner()).remove(*chat_id);
            state.send_cmd(RemoteCmd::DeleteChat {
                chat_id: (*chat_id).to_string(),
                folder,
            });
            send_ok(w);
        }

        ("POST", ["api", "chats", chat_id, "messages"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            handle_send_message(w, req, chat_id, state);
        }

        ("POST", ["api", "chats", chat_id, "stop"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            state.send_cmd(RemoteCmd::Stop {
                chat_id: (*chat_id).to_string(),
            });
            send_ok(w);
        }

        ("POST", ["api", "chats", chat_id, "queue", idx_s, "send"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            let Ok(idx) = idx_s.parse::<usize>() else {
                send_json_err(w, 400, "Bad Request", "invalid queue index");
                return;
            };
            state.send_cmd(RemoteCmd::SendQueuedNow {
                chat_id: (*chat_id).to_string(),
                idx,
                msg_id: api::body_msg_id(req),
            });
            send_ok(w);
        }

        ("POST", ["api", "chats", chat_id, "queue", idx_s, "cancel"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            let Ok(idx) = idx_s.parse::<usize>() else {
                send_json_err(w, 400, "Bad Request", "invalid queue index");
                return;
            };
            state.send_cmd(RemoteCmd::CancelQueued {
                chat_id: (*chat_id).to_string(),
                idx,
                msg_id: api::body_msg_id(req),
            });
            send_ok(w);
        }

        ("POST", ["api", "chats", chat_id, "approvals", idx_s]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            let Ok(idx) = idx_s.parse::<usize>() else {
                send_json_err(w, 400, "Bad Request", "invalid approval index");
                return;
            };
            #[derive(Deserialize)]
            struct Body {
                option_id: String,
                #[serde(default)]
                note: Option<String>,
            }
            let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
                send_json_err(w, 400, "Bad Request", "invalid json");
                return;
            };
            state.send_cmd(RemoteCmd::AnswerApproval {
                chat_id: (*chat_id).to_string(),
                idx,
                option_id: body.option_id,
                note: body.note,
            });
            send_ok(w);
        }

        ("POST", ["api", "chats", chat_id, "asks", idx_s]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            let Ok(idx) = idx_s.parse::<usize>() else {
                send_json_err(w, 400, "Bad Request", "invalid ask index");
                return;
            };
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                answers: Option<Vec<Vec<String>>>,
            }
            let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
                send_json_err(w, 400, "Bad Request", "invalid json");
                return;
            };
            state.send_cmd(RemoteCmd::AnswerAsk {
                chat_id: (*chat_id).to_string(),
                idx,
                answers: body.answers,
            });
            send_ok(w);
        }

        ("POST", ["api", "chats", chat_id, "rename"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            #[derive(Deserialize)]
            struct Body {
                #[serde(default)]
                folder: Option<String>,
                title: String,
            }
            let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
                send_json_err(w, 400, "Bad Request", "invalid json");
                return;
            };
            let folder = body
                .folder
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| resolve_folder(req, chat_id, state));
            let Some(folder) = folder else {
                send_json_err(w, 400, "Bad Request", "missing folder");
                return;
            };
            state.send_cmd(RemoteCmd::RenameChat {
                chat_id: (*chat_id).to_string(),
                folder,
                title: body.title,
            });
            send_ok(w);
        }

        ("POST", ["api", "pick"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            #[derive(Deserialize)]
            struct Target {
                #[serde(default)]
                chat_id: Option<String>,
                #[serde(default)]
                folder: Option<String>,
            }
            let (Ok(pick), Ok(target)) = (serde_json::from_slice::<Pick>(&req.body), serde_json::from_slice::<Target>(&req.body)) else {
                send_json_err(w, 400, "Bad Request", "invalid pick json");
                return;
            };
            state.send_cmd(RemoteCmd::SetPick { pick, chat_id: target.chat_id, folder: target.folder.filter(|f| !f.is_empty()).map(PathBuf::from) });
            send_ok(w);
        }

        ("POST", ["api", "upload"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            handle_upload(w, req);
        }

        ("GET", ["api", "files"]) => {
            if require_auth(req, state, w).is_none() {
                return;
            }
            api::handle_get_file(w, req, state);
        }

        ("POST", ["api", "push", "register"]) => {
            let Some(dev) = require_auth(req, state, w) else {
                return;
            };
            #[derive(Deserialize)]
            struct Body {
                apns_token: String,
                #[serde(default)]
                sandbox: bool,
                #[serde(default)]
                muted_kinds: Vec<String>,
            }
            let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
                send_json_err(w, 400, "Bad Request", "invalid json");
                return;
            };
            let tok = body.apns_token.trim();
            if !(64..=256).contains(&tok.len()) || !tok.bytes().all(|b| b.is_ascii_hexdigit()) {
                send_json_err(w, 400, "Bad Request", "invalid apns_token");
                return;
            }
            state.send_cmd(RemoteCmd::RegisterPush {
                device_id: dev.id,
                apns_token: tok.to_string(),
                sandbox: body.sandbox,
                muted_kinds: body.muted_kinds,
            });
            send_ok(w);
        }

        _ => api::route(w, req, segs, state),
    }
}

/// Привязка идёт уже внутри шифра: код и ответ не видны по дороге. Ключ телефона берётся из
/// рукопожатия, поэтому токенов больше нет — ПК просто запоминает этот ключ.
fn handle_pair(w: &mut dyn Write, req: &HttpRequest, session: &session::Session, state: &ServerState) {
    if !state.check_pair_rate_limit(session.client_ip) {
        send_json_err(w, 429, "Too Many Requests", "too many pairing attempts");
        return;
    }

    #[derive(Deserialize)]
    struct PairReq {
        code: String,
        #[serde(default)]
        device_name: Option<String>,
        #[serde(default)]
        platform: Option<String>,
    }

    let Ok(body) = serde_json::from_slice::<PairReq>(&req.body) else {
        send_json_err(w, 400, "Bad Request", "invalid json");
        return;
    };

    let candidate = body.code.trim().to_ascii_uppercase();
    {
        let mut pairing = state.pairing.lock().unwrap_or_else(|e| e.into_inner());
        let valid = match pairing.as_ref() {
            Some(session) if session.expires_at > Utc::now() => {
                ct_eq(candidate.as_bytes(), session.code.as_bytes())
            }
            Some(_) => {
                *pairing = None;
                false
            }
            None => false,
        };
        if !valid {
            send_json_err(w, 401, "Unauthorized", "invalid or expired pairing code");
            return;
        }
        *pairing = None;
    }

    let public_key = e2e::to_hex(&session.client_key);
    let device = PairedDevice {
        id: uuid::Uuid::new_v4().to_string(),
        name: body
            .device_name
            .map(|s| s.trim().chars().take(64).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "iPhone".into()),
        platform: body
            .platform
            .map(|s| s.trim().chars().take(16).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "ios".into()),
        public_key: public_key.clone(),
        paired_at: Utc::now(),
        apns_token: None,
        apns_sandbox: false,
        muted_kinds: vec![],
    };

    {
        // Повторная привязка того же телефона заменяет старую запись.
        let mut devices = state.devices.lock().unwrap_or_else(|e| e.into_inner());
        devices.retain(|d| !d.public_key.eq_ignore_ascii_case(&public_key));
        devices.push(device.clone());
    }
    state.send_cmd(RemoteCmd::DevicePaired(device.clone()));

    let server_name = state
        .snapshot
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .server_name
        .clone();
    let mut resp = serde_json::json!({
        "device_id": device.id,
        "server_name": server_name,
    });
    if let Some((topic, key)) = state.discovery.as_ref() {
        resp["discovery_topic"] = serde_json::Value::String(topic.clone());
        resp["discovery_key"] = serde_json::Value::String(key.clone());
    }
    send_json(w, 200, "OK", &resp);
    // Сразу после привязки это соединение получает события, переподключаться не нужно.
    session.register(state, &device.id);
}

fn handle_get_chat(w: &mut dyn Write, req: &HttpRequest, chat_id: &str, state: &ServerState) {
    {
        let chats = state.chats.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = chats.get(chat_id) {
            send_json(w, 200, "OK", &cached.detail);
            return;
        }
    }

    let Some(folder) = query_param(&req.query, "folder").filter(|s| !s.is_empty()) else {
        send_json_err(w, 404, "Not Found", "chat not found");
        return;
    };

    let (tx, rx) = mpsc::channel();
    state.send_cmd(RemoteCmd::OpenChatForRemote {
        chat_id: chat_id.to_string(),
        folder: PathBuf::from(folder),
        reply: tx,
    });

    match rx.recv_timeout(StdDuration::from_secs(2)) {
        Ok(Some(detail)) => {
            if let Ok(json) = serde_json::to_string(&detail) {
                state.chats.lock().unwrap_or_else(|e| e.into_inner()).insert(
                    detail.id.clone(),
                    CachedChat {
                        detail: detail.clone(),
                        last_json: json,
                    },
                );
            }
            send_json(w, 200, "OK", &detail);
        }
        _ => send_json_err(w, 404, "Not Found", "chat not found"),
    }
}

fn handle_create_chat(w: &mut dyn Write, req: &HttpRequest, state: &ServerState) {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        folder_node: Option<String>,
        #[serde(default)]
        text: String,
        #[serde(default)]
        files: Vec<String>,
    }

    let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
        send_json_err(w, 400, "Bad Request", "invalid json");
        return;
    };

    let files: Vec<PathBuf> = {
        let roots = state.allowed_roots.lock().unwrap_or_else(|e| e.into_inner());
        let mut ok_files = Vec::new();
        for f in body.files {
            let p = PathBuf::from(&f);
            if !is_path_allowed(&p, &roots) {
                send_json_err(w, 403, "Forbidden", "attachment path outside allowed roots");
                return;
            }
            ok_files.push(p);
        }
        ok_files
    };

    let (tx, rx) = mpsc::channel();
    state.send_cmd(RemoteCmd::CreateChat {
        folder_node: body.folder_node,
        text: body.text,
        files,
        reply: tx,
    });

    match rx.recv_timeout(StdDuration::from_secs(3)) {
        Ok(Ok(chat_id)) => {
            let v = serde_json::json!({ "ok": true, "chat_id": chat_id });
            send_json(w, 200, "OK", &v);
        }
        Ok(Err(err)) => send_json_err(w, 400, "Bad Request", &err),
        Err(_) => send_json_err(w, 504, "Gateway Timeout", "timeout waiting for app"),
    }
}

fn resolve_folder(req: &HttpRequest, chat_id: &str, state: &ServerState) -> Option<PathBuf> {
    if let Some(f) = query_param(&req.query, "folder").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(f));
    }
    let chats = state.chats.lock().unwrap_or_else(|e| e.into_inner());
    chats
        .get(chat_id)
        .map(|c| PathBuf::from(&c.detail.folder))
}

fn handle_send_message(w: &mut dyn Write, req: &HttpRequest, chat_id: &str, state: &ServerState) {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        folder: Option<String>,
        #[serde(default)]
        text: String,
        #[serde(default)]
        files: Vec<String>,
    }

    let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
        send_json_err(w, 400, "Bad Request", "invalid json");
        return;
    };

    let folder = body
        .folder
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| resolve_folder(req, chat_id, state));
    let Some(folder) = folder else {
        send_json_err(w, 400, "Bad Request", "missing folder");
        return;
    };

    let files: Vec<PathBuf> = {
        let roots = state.allowed_roots.lock().unwrap_or_else(|e| e.into_inner());
        let mut ok_files = Vec::new();
        for f in body.files {
            let p = PathBuf::from(&f);
            if !is_path_allowed(&p, &roots) {
                send_json_err(w, 403, "Forbidden", "attachment path outside allowed roots");
                return;
            }
            ok_files.push(p);
        }
        ok_files
    };

    let (tx, rx) = mpsc::channel();
    state.send_cmd(RemoteCmd::SendMessage {
        chat_id: chat_id.to_string(),
        folder,
        text: body.text,
        files,
        reply: tx,
    });

    match rx.recv_timeout(StdDuration::from_secs(3)) {
        Ok(Ok(())) => send_ok(w),
        Ok(Err(err)) => send_json_err(w, 400, "Bad Request", &err),
        Err(_) => send_json_err(w, 504, "Gateway Timeout", "timeout waiting for app"),
    }
}

fn handle_upload(w: &mut dyn Write, req: &HttpRequest) {
    #[derive(Deserialize)]
    struct Body {
        filename: String,
        data_base64: String,
    }

    let Ok(body) = serde_json::from_slice::<Body>(&req.body) else {
        send_json_err(w, 400, "Bad Request", "invalid json");
        return;
    };

    let bytes = match base64_decode(&body.data_base64) {
        Ok(b) => b,
        Err(_) => {
            send_json_err(w, 400, "Bad Request", "invalid base64");
            return;
        }
    };
    if bytes.len() > MAX_UPLOAD_DECODED_BYTES {
        send_json_err(w, 413, "Payload Too Large", "decoded upload exceeds 20 MB");
        return;
    }

    let safe_name = sanitize_filename(&body.filename);
    let dir = crate::config::data_dir().join("remote-uploads");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        send_json_err(w, 500, "Internal Server Error", &format!("mkdir failed: {e}"));
        return;
    }

    let dest = dir.join(format!("{}_{}", uuid::Uuid::new_v4(), safe_name));
    if let Err(e) = std::fs::write(&dest, &bytes) {
        send_json_err(w, 500, "Internal Server Error", &format!("write failed: {e}"));
        return;
    }

    let resp = serde_json::json!({
        "path": dest.to_string_lossy(),
        "name": safe_name,
        "size": bytes.len(),
    });
    send_json(w, 200, "OK", &resp);
}

fn send_ok(w: &mut dyn Write) {
    send_json(w, 200, "OK", &serde_json::json!({ "ok": true }));
}

fn send_json<T: Serialize>(w: &mut dyn Write, status: u16, reason: &str, body: &T) {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    send_bytes(w, status, reason, "application/json; charset=utf-8", &bytes);
}

fn send_json_err(w: &mut dyn Write, status: u16, reason: &str, msg: &str) {
    send_json(w, status, reason, &serde_json::json!({ "error": msg }));
}

fn send_bytes(w: &mut dyn Write, status: u16, reason: &str, content_type: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = w.write_all(head.as_bytes());
    let _ = w.write_all(body);
}

// ---------- RFC 6455 WebSocket ----------

struct WsFrame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

fn ws_encode_frame(fin: bool, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push((if fin { 0x80 } else { 0 }) | (opcode & 0x0F));
    let mask_bit = if mask.is_some() { 0x80 } else { 0 };
    if payload.len() < 126 {
        out.push(mask_bit | (payload.len() as u8));
    } else if payload.len() <= u16::MAX as usize {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    if let Some(m) = mask {
        out.extend_from_slice(&m);
        for (i, &b) in payload.iter().enumerate() {
            out.push(b ^ m[i % 4]);
        }
    } else {
        out.extend_from_slice(payload);
    }
    out
}

fn ws_read_frame<R: Read>(r: &mut R, max_len: usize) -> std::io::Result<WsFrame> {
    let mut hdr = [0u8; 2];
    r.read_exact(&mut hdr)?;
    let fin = (hdr[0] & 0x80) != 0;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let len7 = hdr[1] & 0x7F;

    let len: usize = match len7 {
        0..=125 => len7 as usize,
        126 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            u16::from_be_bytes(b) as usize
        }
        _ => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            usize::try_from(u64::from_be_bytes(b))
                .map_err(|_| std::io::Error::new(ErrorKind::InvalidData, "ws frame too large"))?
        }
    };

    if len > max_len {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "ws frame exceeds max length",
        ));
    }

    let mask = if masked {
        let mut m = [0u8; 4];
        r.read_exact(&mut m)?;
        Some(m)
    } else {
        None
    };

    let mut payload = vec![0u8; len];
    if len > 0 {
        r.read_exact(&mut payload)?;
    }
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }

    Ok(WsFrame {
        fin,
        opcode,
        payload,
    })
}

fn handle_ws_text(conn_id: u64, text: &str, tx: &Sender<WsOut>, state: &Arc<ServerState>) {
    #[derive(Deserialize)]
    struct WsIn {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        chat_id: Option<String>,
        #[serde(default)]
        folder: Option<String>,
    }

    let Ok(msg) = serde_json::from_str::<WsIn>(text) else {
        return;
    };

    match msg.kind.as_str() {
        "ping" => {
            let _ = tx.send(WsOut::Text(r#"{"type":"pong"}"#.into()));
        }
        "subscribe" => {
            let chat_id = msg.chat_id.filter(|s| !s.is_empty());
            {
                let mut clients = state.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(c) = clients.iter_mut().find(|c| c.conn_id == conn_id) {
                    c.subscribed_chat = chat_id.clone();
                }
            }
            let Some(cid) = chat_id else {
                return;
            };
            {
                let chats = state.chats.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(cached) = chats.get(&cid) {
                    let payload = format!(r#"{{"type":"chat","chat":{}}}"#, cached.last_json);
                    let _ = tx.send(WsOut::Text(payload));
                    return;
                }
            }
            if let Some(folder) = msg.folder.filter(|s| !s.is_empty()) {
                let (reply_tx, reply_rx) = mpsc::channel();
                state.send_cmd(RemoteCmd::OpenChatForRemote {
                    chat_id: cid.clone(),
                    folder: PathBuf::from(folder),
                    reply: reply_tx,
                });
                let st = Arc::clone(state);
                let client_tx = tx.clone();
                let _ = std::thread::Builder::new()
                    .name("remote-ws-open".into())
                    .spawn(move || {
                        if let Ok(Some(detail)) = reply_rx.recv_timeout(StdDuration::from_secs(2)) {
                            if let Ok(json) = serde_json::to_string(&detail) {
                                let mut chats = st.chats.lock().unwrap_or_else(|e| e.into_inner());
                                let already_sent = chats
                                    .get(&detail.id)
                                    .map(|c| c.last_json == json)
                                    .unwrap_or(false);
                                chats.insert(
                                    detail.id.clone(),
                                    CachedChat {
                                        detail,
                                        last_json: json.clone(),
                                    },
                                );
                                drop(chats);
                                if !already_sent {
                                    let payload = format!(r#"{{"type":"chat","chat":{json}}}"#);
                                    let _ = client_tx.send(WsOut::Text(payload));
                                }
                            }
                        }
                    });
            }
        }
        _ => {}
    }
}

// ---------- Тесты ----------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn http_req(
        addr: SocketAddr,
        method: &str,
        path: &str,
        bearer: Option<&str>,
        body: Option<&str>,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).expect("connect");
        let body_bytes = body.unwrap_or("").as_bytes();
        let mut raw = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n",
            body_bytes.len()
        );
        if let Some(tok) = bearer {
            raw.push_str(&format!("Authorization: Bearer {tok}\r\n"));
        }
        if body.is_some() {
            raw.push_str("Content-Type: application/json\r\n");
        }
        raw.push_str("\r\n");
        stream.write_all(raw.as_bytes()).unwrap();
        if !body_bytes.is_empty() {
            stream.write_all(body_bytes).unwrap();
        }
        stream.flush().unwrap();

        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        let (head, resp_body) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, resp_body.to_string())
    }

    #[test]
    fn sha1_and_ws_accept_rfc6455() {
        assert_eq!(
            ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        let empty_sha = sha1(b"");
        let empty_hex: String = empty_sha.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(empty_hex, "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn ws_frame_encode_decode() {
        // < 126 байт, без маски
        let small = b"hello world";
        let raw_small = ws_encode_frame(true, 0x1, small, None);
        let f1 = ws_read_frame(&mut raw_small.as_slice(), 1024).unwrap();
        assert!(f1.fin);
        assert_eq!(f1.opcode, 0x1);
        assert_eq!(f1.payload, small);

        // 126..65535 байт, с маской клиента
        let medium = vec![0x5Au8; 300];
        let mask = [0x12, 0x34, 0x56, 0x78];
        let raw_med = ws_encode_frame(true, 0x1, &medium, Some(mask));
        assert_eq!(raw_med[1] & 0x80, 0x80);
        assert_eq!(raw_med[1] & 0x7F, 126);
        let f2 = ws_read_frame(&mut raw_med.as_slice(), 4096).unwrap();
        assert!(f2.fin);
        assert_eq!(f2.opcode, 0x1);
        assert_eq!(f2.payload, medium);
    }

    #[test]
    fn base64_decode_roundtrip() {
        for sample in [
            b"".as_slice(),
            b"a",
            b"ab",
            b"abc",
            b"hello world! \x00\xff\x7f\x80",
        ] {
            let encoded = base64(sample);
            let decoded = base64_decode(&encoded).unwrap();
            assert_eq!(decoded, sample);
        }
        assert!(base64_decode("abc").is_err());
        assert!(base64_decode("ab=d").is_err());
        assert!(base64_decode("ab!d").is_err());
    }

    #[test]
    fn path_allowed_prevents_traversal() {
        let base = std::env::temp_dir().join(format!("my_agents_test_{}", uuid::Uuid::new_v4()));
        let inside = base.join("sub");
        std::fs::create_dir_all(&inside).unwrap();
        let file = inside.join("note.txt");
        std::fs::write(&file, b"ok").unwrap();

        let roots = vec![base.clone()];
        assert!(is_path_allowed(&file, &roots));
        assert!(!is_path_allowed(Path::new("/etc/passwd"), &roots));

        let traversal = inside.join("..").join("..").join("etc").join("passwd");
        assert!(!is_path_allowed(&traversal, &roots));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn ct_eq_and_sanitize_filename() {
        assert!(ct_eq(b"secret-token", b"secret-token"));
        assert!(!ct_eq(b"secret-token", b"secret-tokem"));
        assert!(!ct_eq(b"short", b"longer"));

        assert_eq!(sanitize_filename("../../evil/pic.png"), "pic.png");
        assert_eq!(sanitize_filename(r"C:\tmp\a b?.jpg"), "a_b_.jpg");
        assert_eq!(sanitize_filename("..."), "upload.bin");
    }

    fn device(id: &str, key: &e2e::KeyPair) -> PairedDevice {
        PairedDevice {
            id: id.into(),
            name: "Phone".into(),
            platform: "ios".into(),
            public_key: e2e::to_hex(&key.public()),
            paired_at: Utc::now(),
            apns_token: None,
            apns_sandbox: false,
            muted_kinds: vec![],
        }
    }

    fn connect(srv: &RemoteServer, key: &e2e::KeyPair) -> session::client::Client {
        session::client::Client::connect(srv.local_addr(), &srv.server_public_key(), key).expect("e2e connect")
    }

    fn call(c: &mut session::client::Client, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
        let r = c.request(method, path, body);
        (r.status, r.text())
    }

    #[test]
    fn only_e2e_and_health_are_open_outside() {
        let (tx, _rx) = mpsc::channel();
        let srv = RemoteServer::start("127.0.0.1", 0, vec![], tx, egui::Context::default()).unwrap();
        let addr = srv.local_addr();

        let (status, body) = http_req(addr, "GET", "/api/health", None, None);
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"ok":true}"#, "снаружи о сервере ничего не рассказываем");
        for path in ["/api/state", "/api/pair", "/ws", "/api/files?path=%2Fetc%2Fpasswd"] {
            assert_eq!(http_req(addr, "GET", path, Some(&"a".repeat(64)), None).0, 404, "{path}");
        }
        assert_eq!(http_req(addr, "POST", "/api/pair", None, Some(r#"{"code":"X"}"#)).0, 404);
        // Без WebSocket-заголовков /e2e не открывается.
        assert_eq!(http_req(addr, "GET", "/e2e", None, None).0, 400);
        srv.stop();
    }

    #[test]
    fn pairing_happens_inside_the_cipher() {
        let (tx, rx) = mpsc::channel();
        let srv = RemoteServer::start("127.0.0.1", 0, vec![], tx, egui::Context::default()).unwrap();
        let phone = e2e::KeyPair::generate();

        // Телефон с чужим ключом ПК (подмена по дороге) не подключится.
        let impostor = e2e::KeyPair::generate().public();
        assert!(session::client::Client::connect(srv.local_addr(), &impostor, &phone).is_err());

        let mut c = connect(&srv, &phone);
        assert_eq!(call(&mut c, "GET", "/api/state", None).0, 401);
        assert!(srv.online_devices().is_empty(), "непривязанный телефон событий не получает");

        let session = srv.start_pairing();
        let wrong = r#"{"code":"WRONGCODE123","device_name":"Test iPhone"}"#;
        assert_eq!(call(&mut c, "POST", "/api/pair", Some(wrong)).0, 401);

        let pair = serde_json::json!({ "code": session.code.to_lowercase(), "device_name": "Test iPhone", "platform": "ios" }).to_string();
        let (status, body) = call(&mut c, "POST", "/api/pair", Some(&pair));
        assert_eq!(status, 200, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(v.get("token").is_none(), "токенов больше нет");
        let device_id = v["device_id"].as_str().unwrap().to_string();
        match rx.recv_timeout(StdDuration::from_secs(1)).unwrap() {
            RemoteCmd::DevicePaired(dev) => {
                assert_eq!(dev.id, device_id);
                assert_eq!(dev.name, "Test iPhone");
                assert_eq!(dev.public_key, e2e::to_hex(&phone.public()));
            }
            _ => panic!("expected DevicePaired"),
        }

        // То же соединение сразу получает состояние и доступ.
        assert_eq!(c.wait_event("state").unwrap()["type"], "state");
        let endpoints = c.wait_event("endpoints").unwrap();
        assert!(endpoints["lan"].is_array());
        let (status, body) = call(&mut c, "GET", "/api/state", None);
        assert_eq!(status, 200);
        assert_eq!(serde_json::from_str::<RemoteSnapshot>(&body).unwrap().server_name, "My Agents");
        assert!(srv.online_devices().contains(&device_id));

        // Код одноразовый.
        assert_eq!(call(&mut c, "POST", "/api/pair", Some(&pair)).0, 401);

        // Новое соединение с тем же ключом пускают, с другим — нет.
        let mut again = connect(&srv, &phone);
        assert_eq!(call(&mut again, "GET", "/api/state", None).0, 200);
        let mut stranger = connect(&srv, &e2e::KeyPair::generate());
        assert_eq!(call(&mut stranger, "GET", "/api/state", None).0, 401);
        srv.stop();
    }

    #[test]
    fn events_ping_subscribe_dedup_and_revoke() {
        let (tx, _rx) = mpsc::channel();
        let phone = e2e::KeyPair::generate();
        let srv = RemoteServer::start("127.0.0.1", 0, vec![device("dev-1", &phone)], tx, egui::Context::default()).unwrap();
        let mut c = connect(&srv, &phone);

        assert_eq!(c.wait_event("state").unwrap()["type"], "state");
        assert!(srv.online_devices().contains("dev-1"));

        // Одинаковый снимок дважды — одно событие.
        let snap = RemoteSnapshot { server_name: "Workstation".into(), ..Default::default() };
        srv.publish_snapshot(snap.clone());
        srv.publish_snapshot(snap);
        assert_eq!(c.wait_event("state").unwrap()["snapshot"]["server_name"], "Workstation");
        c.send_event(r#"{"type":"ping"}"#).unwrap();
        c.wait_event("pong").unwrap();
        assert!(!c.events.iter().any(|e| e["type"] == "state"), "{:?}", c.events);

        c.send_event(r#"{"type":"subscribe","chat_id":"chat-42"}"#).unwrap();
        c.send_event(r#"{"type":"ping"}"#).unwrap();
        c.wait_event("pong").unwrap();
        srv.publish_chat(RemoteChatDetail {
            id: "chat-42".into(),
            folder: "/tmp".into(),
            title: "Hello".into(),
            provider: Some(Provider::Claude),
            mode: Mode::Ask,
            ..Default::default()
        });
        assert_eq!(c.wait_event("chat").unwrap()["chat"]["id"], "chat-42");

        srv.broadcast_event("approval", "chat-42", "Run?", "ls -la");
        assert_eq!(c.wait_event("event").unwrap()["kind"], "approval");

        // Отвязанный телефон отключается сразу.
        srv.sync_devices(vec![]);
        let deadline = Instant::now() + StdDuration::from_secs(3);
        let mut closed = false;
        while Instant::now() < deadline {
            if c.recv_record().is_err() {
                closed = true;
                break;
            }
        }
        assert!(closed);
        srv.stop();
    }

    #[test]
    fn broken_or_replayed_records_drop_the_connection() {
        let (tx, _rx) = mpsc::channel();
        let phone = e2e::KeyPair::generate();
        let srv = RemoteServer::start("127.0.0.1", 0, vec![device("dev-1", &phone)], tx, egui::Context::default()).unwrap();
        let mut c = connect(&srv, &phone);
        c.wait_event("state").unwrap();
        c.send_raw_frame(&[0u8; 40]).unwrap();
        let deadline = Instant::now() + StdDuration::from_secs(3);
        let mut closed = false;
        while Instant::now() < deadline {
            if c.recv_record().is_err() {
                closed = true;
                break;
            }
        }
        assert!(closed, "поддельная запись рвёт соединение");
        srv.stop();
    }

    #[test]
    fn rate_limit_body_limit_files_and_helpers() {
        let (tx, rx) = mpsc::channel();
        let phone = e2e::KeyPair::generate();
        let srv = RemoteServer::start("127.0.0.1", 0, vec![device("dev-2", &phone)], tx, egui::Context::default()).unwrap();
        let addr = srv.local_addr();
        let server_key = srv.server_public_key();

        // Подбор кода: 10 попыток, дальше 429. Через туннель адрес берётся из CF-Connecting-IP.
        let mut guesser = connect(&srv, &e2e::KeyPair::generate());
        for i in 0..10 {
            assert_eq!(call(&mut guesser, "POST", "/api/pair", Some(&format!(r#"{{"code":"BAD{i}"}}"#))).0, 401);
        }
        assert_eq!(call(&mut guesser, "POST", "/api/pair", Some(r#"{"code":"BAD10"}"#)).0, 429);
        let mut other = session::client::Client::connect_with_headers(addr, &server_key, &e2e::KeyPair::generate(), "CF-Connecting-IP: 203.0.113.5\r\n").unwrap();
        assert_eq!(call(&mut other, "POST", "/api/pair", Some(r#"{"code":"BAD11"}"#)).0, 401);

        let mut c = connect(&srv, &phone);

        // 413 на слишком большой Content-Length (> 28 МБ): тело даже не читается.
        let head = format!("POST /api/upload HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n", MAX_HTTP_BODY_BYTES + 1);
        assert_eq!(c.raw(&head, b"").unwrap().status, 413);

        // /api/files строго внутри разрешённых папок
        let root = std::env::temp_dir().join(format!("my_agents_files_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let txt = root.join("hello.txt");
        std::fs::write(&txt, b"hi remote").unwrap();
        srv.sync_allowed_roots(vec![root.clone()]);
        let ok_url = format!("/api/files?path={}", url_encode(&txt.to_string_lossy()));
        assert_eq!(call(&mut c, "GET", &ok_url, None), (200, "hi remote".to_string()));
        let bad_url = format!("/api/files?path={}", url_encode("/etc/passwd"));
        assert_eq!(call(&mut c, "GET", &bad_url, None).0, 403);
        let _ = std::fs::remove_dir_all(&root);

        // /api/push/register
        assert_eq!(call(&mut c, "POST", "/api/push/register", Some(r#"{"apns_token":"short"}"#)).0, 400);
        let apns = "0123456789abcdef".repeat(4);
        let body = format!(r#"{{"apns_token":"{apns}","sandbox":true,"muted_kinds":["error"]}}"#);
        assert_eq!(call(&mut c, "POST", "/api/push/register", Some(&body)).0, 200);
        match rx.recv_timeout(StdDuration::from_secs(1)).unwrap() {
            RemoteCmd::RegisterPush { device_id, apns_token, sandbox, muted_kinds } => {
                assert_eq!(device_id, "dev-2");
                assert_eq!(apns_token, apns);
                assert!(sandbox);
                assert_eq!(muted_kinds, ["error"]);
            }
            _ => panic!("expected RegisterPush"),
        }
        srv.stop();
    }

    #[test]
    fn pairing_link_and_lan_addresses() {
        let key = [7u8; 32];
        let lan = vec!["192.168.1.42:8787".to_string(), "10.0.0.5:8787".to_string()];
        let uri = pairing_uri(&key, "ABCD2345EFGH", Some("https://quiet-forest-sample-words.trycloudflare.com"), &lan);
        assert_eq!(
            uri,
            format!("myagents://pair?v=2&k={}&c=ABCD2345EFGH&t=quiet-forest-sample-words&l=192.168.1.42:8787,10.0.0.5:8787", e2e::b64url(&key))
        );
        assert!(qr::encode(uri.as_bytes()).is_some(), "ссылка влезает в QR");
        assert_eq!(pairing_uri(&key, "C", None, &[]), format!("myagents://pair?v=2&k={}&c=C", e2e::b64url(&key)));

        let many: Vec<String> = (0..40).map(|i| format!("192.168.{i}.200:65000")).collect();
        let long = pairing_uri(&key, "ABCD2345EFGH", Some("https://a-very-long-tunnel-name-for-testing.trycloudflare.com"), &many);
        assert!(qr::encode(long.as_bytes()).is_some(), "лишние адреса отбрасываются");

        let ip_output = "1: lo    inet 127.0.0.1/8 scope host lo\n\
            2: wlan0    inet 192.168.1.42/24 brd 192.168.1.255 scope global dynamic wlan0\n\
            3: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n\
            4: tailscale0    inet 100.101.102.103/32 scope global tailscale0\n\
            5: br-1a2b    inet 172.18.0.1/16 scope global br-1a2b\n\
            6: enp3s0    inet 10.0.0.5/24 scope global enp3s0\n\
            7: wg0    inet 10.8.0.2/24 scope global wg0\n\
            8: eth1    inet 203.0.113.9/24 scope global eth1\n";
        assert_eq!(parse_lan_hosts(ip_output, 8787), vec!["192.168.1.42:8787", "10.0.0.5:8787"]);
    }

    /// Отвечает на команды приложения, как это делает окно ПК, и складывает их описание в журнал.
    fn fake_app(rx: mpsc::Receiver<RemoteCmd>) -> mpsc::Receiver<String> {
        let (log_tx, log_rx) = mpsc::channel();
        std::thread::spawn(move || {
            for cmd in rx {
                let line = match cmd {
                    RemoteCmd::SetPinned { chat_id, pinned, .. } => format!("pin {chat_id} {pinned}"),
                    RemoteCmd::SetPick { pick, chat_id, .. } => format!("pick {:?} {:?}", pick.mode, chat_id),
                    RemoteCmd::AnswerApproval { option_id, note, .. } => format!("approval {option_id} {note:?}"),
                    RemoteCmd::CancelQueued { idx, msg_id, .. } => format!("cancel {idx} {msg_id:?}"),
                    RemoteCmd::TakeQueued { idx, reply, .. } => {
                        let _ = reply.send((idx == 0).then(|| ("вернуть".to_string(), vec!["/tmp/a.png".to_string()])));
                        "take".into()
                    }
                    RemoteCmd::Resend { index, text, rollback, reply, .. } => {
                        let _ = reply.send(if index == 9 { Err("нет такого".into()) } else { Ok(()) });
                        format!("resend {index} {text:?} {rollback}")
                    }
                    RemoteCmd::Commands { provider, reply } => {
                        let _ = reply.send(vec![("compact".into(), "Сжать".into())]);
                        format!("commands {provider:?}")
                    }
                    RemoteCmd::AddFolder { path, reply, .. } => {
                        let _ = reply.send(Ok("node-1".into()));
                        format!("folder {}", path.display())
                    }
                    RemoteCmd::SetSuggestions { on } => format!("suggestions {on}"),
                    RemoteCmd::RefreshLimits => "refresh".into(),
                    RemoteCmd::Accounts { reply } => {
                        let _ = reply.send(vec![]);
                        "accounts".into()
                    }
                    _ => "other".into(),
                };
                let _ = log_tx.send(line);
            }
        });
        log_rx
    }

    fn test_server() -> (RemoteServer, session::client::Client, mpsc::Receiver<RemoteCmd>) {
        let (tx, rx) = mpsc::channel();
        let phone = e2e::KeyPair::generate();
        let srv = RemoteServer::start("127.0.0.1", 0, vec![device("dev-3", &phone)], tx, egui::Context::default()).unwrap();
        let c = connect(&srv, &phone);
        (srv, c, rx)
    }

    #[test]
    fn phone_parity_routes_reach_the_app() {
        let (srv, mut c, rx) = test_server();
        let log = fake_app(rx);
        let mut call = |method: &str, path: &str, body: Option<&str>| super::tests::call(&mut c, method, path, body);
        let next = || log.recv_timeout(StdDuration::from_secs(1)).unwrap();

        // Непривязанному телефону маршруты закрыты.
        let mut stranger = connect(&srv, &e2e::KeyPair::generate());
        assert_eq!(super::tests::call(&mut stranger, "GET", "/api/about", None).0, 401);

        assert_eq!(call("POST", "/api/chats/c1/pin", Some(r#"{"pinned":true,"folder":"/tmp"}"#)).0, 200);
        assert_eq!(next(), "pin c1 true");

        // Старый клиент не шлёт chat_id, новый шлёт чат или пустую строку и родной режим.
        assert_eq!(call("POST", "/api/pick", Some(r#"{"provider":"claude","mode":"Auto"}"#)).0, 200);
        assert_eq!(next(), "pick Auto None");
        assert_eq!(call("POST", "/api/pick", Some(r#"{"provider":"codex","mode":"CodexReadOnly","chat_id":""}"#)).0, 200);
        assert_eq!(next(), "pick CodexReadOnly Some(\"\")");

        assert_eq!(call("POST", "/api/chats/c1/approvals/0", Some(r#"{"option_id":"deny","note":"не так"}"#)).0, 200);
        assert_eq!(next(), "approval deny Some(\"не так\")");
        assert_eq!(call("POST", "/api/chats/c1/queue/1/cancel", Some(r#"{"id":"q7"}"#)).0, 200);
        assert_eq!(next(), "cancel 1 Some(\"q7\")");
        assert_eq!(call("POST", "/api/chats/c1/queue/1/cancel", None).0, 200);
        assert_eq!(next(), "cancel 1 None");

        let (status, body) = call("POST", "/api/chats/c1/queue/0/take", None);
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["text"], "вернуть");
        assert_eq!(v["files"][0], "/tmp/a.png");
        assert_eq!(call("POST", "/api/chats/c1/queue/5/take", None).0, 404);
        next();
        next();

        assert_eq!(call("POST", "/api/chats/c1/resend", Some(r#"{"folder":"/tmp","index":2,"text":"новое","rollback":true}"#)).0, 200);
        assert_eq!(next(), "resend 2 Some(\"новое\") true");
        assert_eq!(call("POST", "/api/chats/c1/resend", Some(r#"{"folder":"/tmp","index":9}"#)).0, 400);
        next();

        let (status, body) = call("GET", "/api/commands?provider=claude", None);
        assert_eq!(status, 200);
        assert!(body.contains("compact"));
        assert_eq!(next(), "commands Claude");
        assert_eq!(call("GET", "/api/commands?provider=nobody", None).0, 400);

        assert_eq!(call("POST", "/api/settings", Some(r#"{"prompt_suggestions":false}"#)).0, 200);
        assert_eq!(next(), "suggestions false");
        assert_eq!(call("POST", "/api/limits/refresh", None).0, 200);
        assert_eq!(next(), "refresh");

        let (status, body) = call("GET", "/api/about", None);
        assert_eq!(status, 200);
        assert!(body.contains(env!("CARGO_PKG_VERSION")));
        let (status, body) = call("GET", "/api/plugins", None);
        assert_eq!(status, 200);
        assert_eq!(body, r#"{"accounts":[]}"#);
        next();
        assert_eq!(call("GET", "/api/nothing", None).0, 404);
        srv.stop();
    }

    #[test]
    fn folders_are_browsed_only_inside_home() {
        let (srv, mut c, rx) = test_server();
        let log = fake_app(rx);
        let mut call = |method: &str, path: &str, body: Option<&str>| super::tests::call(&mut c, method, path, body);

        let (status, body) = call("GET", "/api/fs", None);
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert!(v["parent"].is_null(), "выше домашней папки не пускаем");
        assert_eq!(call("GET", "/api/fs?path=%2Fetc", None).0, 403);
        assert_eq!(call("POST", "/api/fs/mkdir", Some(r#"{"path":"/etc","name":"x"}"#)).0, 403);
        let home = crate::config::home();
        let bad = serde_json::json!({ "path": home, "name": "a/b" }).to_string();
        assert_eq!(call("POST", "/api/fs/mkdir", Some(&bad)).0, 400);
        assert_eq!(call("POST", "/api/folders", Some(r#"{"path":"/etc"}"#)).0, 403);
        let ok = serde_json::json!({ "path": home }).to_string();
        let (status, body) = call("POST", "/api/folders", Some(&ok));
        assert_eq!(status, 200);
        assert!(body.contains("node-1"));
        assert!(log.recv_timeout(StdDuration::from_secs(1)).unwrap().starts_with("folder "));
        srv.stop();
    }

    #[test]
    fn large_upload_and_ranged_download() {
        let (srv, mut c, _rx) = test_server();

        // Больше старых 20 МБ: тело идёт потоком на диск.
        let data: Vec<u8> = (0..(MAX_UPLOAD_DECODED_BYTES + 1024 * 1024)).map(|i| (i % 251) as u8).collect();
        let head = format!(
            "POST /api/upload/raw?filename=%D0%B2%D0%B8%D0%B4%D0%B5%D0%BE.mp4 HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n",
            data.len()
        );
        let r = c.raw(&head, &data).unwrap();
        let (head, body) = (r.head, r.body);
        assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let path = PathBuf::from(v["path"].as_str().unwrap());
        assert_eq!(v["size"].as_u64().unwrap() as usize, data.len());
        assert_eq!(std::fs::read(&path).unwrap(), data);

        let unauthorized = "POST /api/upload/raw?filename=a HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\n";
        let mut stranger = connect(&srv, &e2e::KeyPair::generate());
        assert_eq!(stranger.raw(unauthorized, b"abcd").unwrap().status, 401);

        srv.sync_allowed_roots(vec![path.parent().unwrap().to_path_buf()]);
        let url = format!("/api/files?path={}", url_encode(&path.to_string_lossy()));
        let mut get = |range: &str| {
            let r = c.raw(&format!("GET {url} HTTP/1.1\r\nHost: x\r\nRange: {range}\r\n\r\n"), b"").unwrap();
            (r.head, r.body)
        };
        let (head, body) = get("bytes=100-109");
        assert!(head.starts_with("HTTP/1.1 206 "), "{head}");
        assert!(head.contains(&format!("Content-Range: bytes 100-109/{}", data.len())));
        assert!(head.contains("Content-Type: video/mp4"));
        assert_eq!(body, &data[100..110]);
        assert!(get("bytes=999999999-").0.starts_with("HTTP/1.1 416 "));
        let _ = std::fs::remove_file(&path);

        // Chunked-загрузка тоже понимается.
        let chunked_head = "POST /api/upload/raw?filename=shot.jpg HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
        let chunked_body = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        let r = c.raw(chunked_head, chunked_body).unwrap();
        let (chead, cbody) = (r.head, r.body);
        assert!(chead.starts_with("HTTP/1.1 200 "), "{chead}");
        let cv: serde_json::Value = serde_json::from_slice(&cbody).unwrap();
        let cpath = PathBuf::from(cv["path"].as_str().unwrap());
        assert_eq!(cv["size"].as_u64().unwrap(), 11);
        assert_eq!(std::fs::read(&cpath).unwrap(), b"hello world");
        let _ = std::fs::remove_file(&cpath);

        srv.stop();
    }

    #[test]
    fn files_named_in_a_chat_are_readable_outside_project_folders() {
        let (srv, mut c, _rx) = test_server();
        let dir = std::env::temp_dir().join(format!("my_agents_ref_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let shown = dir.join("shot.png");
        let other = dir.join("secret.txt");
        std::fs::write(&shown, b"png").unwrap();
        std::fs::write(&other, b"no").unwrap();
        let url = |p: &Path| format!("/api/files?path={}", url_encode(&p.to_string_lossy()));
        assert_eq!(call(&mut c, "GET", &url(&shown), None).0, 403);

        srv.publish_chat(RemoteChatDetail {
            id: "c".into(),
            messages: vec![Msg::Assistant {
                account: "claude-1".into(),
                provider: Provider::Claude,
                model: "m".into(),
                effort: None,
                parts: vec![crate::store::Part::Text { key: "k".into(), text: format!("Вот:\n![снимок]({})", shown.display()) }],
                at: Utc::now(),
                done: true,
                error: None,
            }],
            ..Default::default()
        });
        assert_eq!(call(&mut c, "GET", &url(&shown), None), (200, "png".to_string()));
        assert_eq!(call(&mut c, "GET", &url(&other), None).0, 403);
        let _ = std::fs::remove_dir_all(&dir);
        srv.stop();
    }
}
