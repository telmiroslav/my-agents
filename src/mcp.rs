//! MCP-серверы и плагины агентов. Всё идёт через официальные команды CLI
//! (`claude mcp …`, `codex mcp …`, `agy mcp …`); конфиги агентов читаются только
//! затем, чтобы знать полное описание сервера и скопировать его другому агенту.
//!
//! Секреты (переменные окружения, заголовки) никогда не показываются и не
//! пишутся в журнал: `Debug` у описания сервера их маскирует.

use crate::config::{Account, Provider};
use crate::i18n::t;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ---------- модель ----------

#[derive(Clone, PartialEq, Eq)]
pub enum Transport {
    Stdio { command: String, args: Vec<String> },
    Http { url: String, sse: bool },
}

impl Transport {
    /// Подпись без секретов: команда с аргументами или адрес без параметров запроса.
    pub fn label(&self) -> String {
        match self {
            Transport::Stdio { command, args } => {
                let mut s = command.clone();
                for a in args {
                    s.push(' ');
                    s.push_str(&safe_arg(a));
                }
                s
            }
            Transport::Http { url, .. } => strip_url(url),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Transport::Stdio { .. } => "stdio",
            Transport::Http { sse: true, .. } => "sse",
            Transport::Http { .. } => "http",
        }
    }
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.kind(), self.label())
    }
}

/// Полное описание сервера. Может содержать секреты в `env` и `headers`.
#[derive(Clone, PartialEq, Eq)]
pub struct Spec {
    pub transport: Transport,
    pub env: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    /// Codex: имя переменной окружения с токеном для HTTP-сервера.
    pub bearer_env: Option<String>,
}

impl Spec {
    pub fn new(transport: Transport) -> Spec {
        Spec { transport, env: vec![], headers: vec![], bearer_env: None }
    }
}

impl std::fmt::Debug for Spec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spec")
            .field("transport", &self.transport.label())
            .field("env", &self.env.iter().map(|(k, _)| format!("{k}=•••")).collect::<Vec<_>>())
            .field("headers", &self.headers.iter().map(|(k, _)| format!("{k}: •••")).collect::<Vec<_>>())
            .field("bearer_env", &self.bearer_env)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Сервер ответил: подключение проверено.
    Ok,
    /// Включён в настройках, но подключение CLI не проверяет.
    Enabled,
    Failed,
    NeedsAuth,
    /// CLI не стал проверять (например, папка не доверена).
    NotChecked,
    Disabled,
}

#[derive(Clone, Debug)]
pub struct Server {
    pub name: String,
    pub transport: Transport,
    /// Полное описание, если его удалось прочитать из конфига агента.
    pub spec: Option<Spec>,
    pub status: Status,
    /// Пояснение к статусу (текст ошибки CLI) — без секретов.
    pub detail: String,
    /// Сервер от плагина или коннектор: им управляет не пользователь.
    pub managed: bool,
}

/// «--token=abc» → «--token=•••»: значения секретных флагов не показываем.
pub fn safe_arg(a: &str) -> String {
    if let Some((k, _)) = a.split_once('=') {
        let l = k.to_lowercase();
        if k.starts_with('-') && ["token", "key", "secret", "password", "passwd", "auth", "bearer"].iter().any(|w| l.contains(w)) {
            return format!("{k}=•••");
        }
    }
    a.to_string()
}

/// Адрес без логина, параметров запроса и якоря: в них бывают токены.
pub fn strip_url(url: &str) -> String {
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (format!("{s}://"), r),
        None => (String::new(), url),
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host = host.rsplit('@').next().unwrap_or(host);
    format!("{scheme}{host}{path}")
}

// ---------- запуск команд ----------

pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    /// Последние строки вывода — для сообщения об ошибке.
    pub fn tail(&self) -> String {
        let s = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
        let from = lines.len().saturating_sub(3);
        crate::proto::proc::strip_ansi(&lines[from..].join(" · "))
    }
}

/// Запуск CLI с ожиданием не дольше `timeout`.
pub fn run(cmd: &Path, args: &[String], env: &[(String, String)], cwd: &Path, stdin: Option<&str>, timeout: Duration) -> Result<Out, String> {
    let mut c = Command::new(cmd);
    c.args(args).current_dir(cwd).stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).env("NO_COLOR", "1");
    for (k, v) in env {
        c.env(k, v);
    }
    let mut child = c.spawn().map_err(|e| format!("{}: {e}", t("не удалось запустить", "failed to start")))?;
    if let (Some(text), Some(mut si)) = (stdin, child.stdin.take()) {
        let _ = si.write_all(text.as_bytes());
    }
    let mut so = child.stdout.take().expect("stdout");
    let mut se = child.stderr.take().expect("stderr");
    let h_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = so.read_to_end(&mut b);
        b
    });
    let h_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = se.read_to_end(&mut b);
        b
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(40)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(t("превышено время ожидания", "timed out").into());
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let out = h_out.join().unwrap_or_default();
    let err = h_err.join().unwrap_or_default();
    Ok(Out { ok: status.success(), stdout: String::from_utf8_lossy(&out).into_owned(), stderr: String::from_utf8_lossy(&err).into_owned() })
}

/// Папка запуска служебных команд (та же, что у проверки аккаунтов).
fn work_dir() -> PathBuf {
    let d = crate::config::data_dir().join("probe");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Окружение команды для аккаунта: профиль CLI (у agy — подмена HOME).
fn cmd_env(acc: &Account) -> Vec<(String, String)> {
    match acc.provider {
        Provider::Gemini => crate::proto::agy::short_cmd_env(acc),
        _ => acc.env(),
    }
}

fn run_for(acc: &Account, args: &[String], stdin: Option<&str>, timeout: Duration) -> Result<Out, String> {
    acc.ensure_home();
    let cmd = acc.provider.command().ok_or_else(|| format!("{} {}", acc.provider.cli(), t("не установлен", "is not installed")))?;
    run(&cmd, args, &cmd_env(acc), &work_dir(), stdin, timeout)
}

fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

// ---------- разбор списков серверов ----------

fn pairs_of(v: Option<&Value>) -> Vec<(String, String)> {
    v.and_then(Value::as_object).map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect()).unwrap_or_default()
}

fn strings_of(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Вывод `claude mcp list`: «имя: команда или адрес (тип) - ✔ Connected».
pub fn parse_claude_list(text: &str) -> Vec<Server> {
    let mut out = vec![];
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(": ") else { continue };
        let Some(i) = rest.rfind(" - ") else { continue };
        if name.trim().is_empty() || name.starts_with("Checking") {
            continue;
        }
        let target = rest[..i].trim().trim_end_matches(" -").trim();
        let state = rest[i + 3..].trim();
        let (status, detail) = if state.contains("Connected") {
            (Status::Ok, String::new())
        } else if state.contains("Failed") {
            (Status::Failed, state.split_once('—').map(|x| x.1.trim().to_string()).unwrap_or_default())
        } else if state.contains("Needs authentication") {
            (Status::NeedsAuth, String::new())
        } else if state.contains("Disabled") {
            (Status::Disabled, String::new())
        } else {
            (Status::NotChecked, state.trim_start_matches(['-', ' ', '⏸']).to_string())
        };
        let transport = if let Some(u) = target.strip_suffix("(HTTP)") {
            Transport::Http { url: u.trim().into(), sse: false }
        } else if let Some(u) = target.strip_suffix("(SSE)") {
            Transport::Http { url: u.trim().into(), sse: true }
        } else if target.starts_with("http://") || target.starts_with("https://") {
            // Коннекторы claude.ai печатаются без пометки типа.
            Transport::Http { url: target.into(), sse: false }
        } else {
            let mut w = target.split_whitespace().map(str::to_string);
            Transport::Stdio { command: w.next().unwrap_or_default(), args: w.collect() }
        };
        let managed = name.starts_with("plugin:") || name.starts_with("claude.ai ");
        out.push(Server { name: name.trim().into(), transport, spec: None, status, detail, managed });
    }
    out
}

/// Серверы из `mcpServers` конфига Claude Code (`.claude.json`, уровень пользователя).
pub fn parse_claude_config(json: &str) -> BTreeMap<String, Spec> {
    let mut out = BTreeMap::new();
    let Ok(v) = serde_json::from_str::<Value>(json) else { return out };
    for (name, s) in v.get("mcpServers").and_then(Value::as_object).into_iter().flatten() {
        let ty = s.get("type").and_then(Value::as_str).unwrap_or(if s.get("url").is_some() { "http" } else { "stdio" });
        let transport = match ty {
            "http" | "sse" => match s.get("url").and_then(Value::as_str) {
                Some(u) => Transport::Http { url: u.into(), sse: ty == "sse" },
                None => continue,
            },
            _ => match s.get("command").and_then(Value::as_str) {
                Some(c) => Transport::Stdio { command: c.into(), args: strings_of(s.get("args")) },
                None => continue,
            },
        };
        out.insert(name.clone(), Spec { transport, env: pairs_of(s.get("env")), headers: pairs_of(s.get("headers")), bearer_env: None });
    }
    out
}

fn claude_config_path(acc: &Account) -> PathBuf {
    match &acc.home {
        Some(h) => h.join(".claude.json"),
        None => crate::config::home().join(".claude.json"),
    }
}

/// Добавляет к списку полные описания из конфига.
pub fn merge_specs(mut list: Vec<Server>, specs: &BTreeMap<String, Spec>) -> Vec<Server> {
    for s in &mut list {
        if s.managed {
            continue;
        }
        if let Some(sp) = specs.get(&s.name) {
            s.transport = sp.transport.clone();
            s.spec = Some(sp.clone());
        }
    }
    list
}

/// `codex mcp list --json`.
pub fn parse_codex_list(json: &str) -> Vec<Server> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return vec![] };
    let mut out = vec![];
    for it in items {
        let Some(name) = it.get("name").and_then(Value::as_str) else { continue };
        let tr = it.get("transport").cloned().unwrap_or(Value::Null);
        let spec = match tr.get("type").and_then(Value::as_str) {
            Some("stdio") => Spec {
                transport: Transport::Stdio { command: tr.get("command").and_then(Value::as_str).unwrap_or_default().into(), args: strings_of(tr.get("args")) },
                env: pairs_of(tr.get("env")),
                headers: vec![],
                bearer_env: None,
            },
            Some(_) => Spec {
                transport: Transport::Http { url: tr.get("url").and_then(Value::as_str).unwrap_or_default().into(), sse: false },
                env: vec![],
                headers: pairs_of(tr.get("http_headers")),
                bearer_env: tr.get("bearer_token_env_var").and_then(Value::as_str).map(str::to_string),
            },
            None => continue,
        };
        let enabled = it.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let auth = it.get("auth_status").and_then(Value::as_str).unwrap_or("").replace('_', "").to_lowercase();
        let status = if !enabled {
            Status::Disabled
        } else if auth == "notloggedin" {
            Status::NeedsAuth
        } else {
            Status::Enabled
        };
        out.push(Server { name: name.into(), transport: spec.transport.clone(), spec: Some(spec), status, detail: String::new(), managed: false });
    }
    out
}

/// Ответ `mcpServerStatus/list` app-server Codex: уточняет статусы из `mcp list`.
pub fn apply_codex_status(list: &mut [Server], res: &Value) {
    for st in res.get("data").and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = st.get("name").and_then(Value::as_str) else { continue };
        let Some(s) = list.iter_mut().find(|s| s.name == name) else { continue };
        if st.get("pluginId").and_then(Value::as_str).is_some() {
            s.managed = true;
        }
        if s.status == Status::Disabled {
            continue;
        }
        let tools = st.get("tools").and_then(Value::as_object).map(|o| o.len()).unwrap_or(0);
        let err = st.get("toolsError").and_then(Value::as_str).filter(|e| !e.trim().is_empty());
        let auth = st.get("authStatus").and_then(Value::as_str).unwrap_or("");
        if let Some(e) = err {
            s.status = Status::Failed;
            s.detail = crate::proto::one_line(e, 160);
        } else if auth == "notLoggedIn" {
            s.status = Status::NeedsAuth;
        } else if tools > 0 {
            s.status = Status::Ok;
        }
    }
}

/// Таблица `agy mcp list`: NAME TYPE STATUS COMMAND/URL.
pub fn parse_agy_list(text: &str) -> Vec<Server> {
    let mut out = vec![];
    for line in text.lines().skip_while(|l| !l.trim_start().starts_with("NAME")).skip(1) {
        let mut w = line.split_whitespace();
        let (Some(name), Some(ty), Some(state)) = (w.next(), w.next(), w.next()) else { continue };
        let rest: Vec<&str> = w.collect();
        let transport = if ty == "stdio" {
            Transport::Stdio { command: rest.first().copied().unwrap_or_default().into(), args: rest.iter().skip(1).map(|s| s.to_string()).collect() }
        } else {
            Transport::Http { url: rest.join(" "), sse: ty == "sse" }
        };
        let status = if state == "disabled" { Status::Disabled } else { Status::Enabled };
        out.push(Server { name: name.into(), transport, spec: None, status, detail: String::new(), managed: false });
    }
    out
}

/// `config/mcp_config.json` профиля agy.
pub fn parse_agy_config(json: &str) -> BTreeMap<String, Spec> {
    let mut out = BTreeMap::new();
    let Ok(v) = serde_json::from_str::<Value>(json) else { return out };
    for (name, s) in v.get("mcpServers").and_then(Value::as_object).into_iter().flatten() {
        let url = ["serverUrl", "url", "httpUrl"].iter().find_map(|k| s.get(*k).and_then(Value::as_str));
        let transport = match (s.get("command").and_then(Value::as_str), url) {
            (Some(c), _) => Transport::Stdio { command: c.into(), args: strings_of(s.get("args")) },
            (None, Some(u)) => Transport::Http { url: u.into(), sse: false },
            _ => continue,
        };
        out.insert(name.clone(), Spec { transport, env: pairs_of(s.get("env")), headers: pairs_of(s.get("headers")), bearer_env: None });
    }
    out
}

fn gemini_dir(acc: &Account) -> PathBuf {
    acc.home.clone().unwrap_or_else(|| crate::config::home().join(".gemini"))
}

/// Список серверов аккаунта (блокирует поток: Claude проверяет подключение).
pub fn list_servers(acc: &Account) -> Result<Vec<Server>, String> {
    match acc.provider {
        Provider::Claude => {
            let o = run_for(acc, &strs(&["mcp", "list"]), None, Duration::from_secs(60))?;
            if !o.ok {
                return Err(o.tail());
            }
            let specs = std::fs::read_to_string(claude_config_path(acc)).map(|s| parse_claude_config(&s)).unwrap_or_default();
            Ok(merge_specs(parse_claude_list(&o.stdout), &specs))
        }
        Provider::Codex => {
            let o = run_for(acc, &strs(&["mcp", "list", "--json"]), None, Duration::from_secs(30))?;
            if !o.ok {
                return Err(o.tail());
            }
            let mut list = parse_codex_list(&o.stdout);
            // Живая проверка серверов — через app-server; без неё остаётся «включён».
            if list.iter().any(|s| s.status != Status::Disabled) {
                if let Ok(mut r) = codex_rpc(acc, vec![("mcpServerStatus/list", json!({}))], Duration::from_secs(40)) {
                    if let Some(res) = r.remove("mcpServerStatus/list") {
                        apply_codex_status(&mut list, &res);
                    }
                }
            }
            Ok(list)
        }
        Provider::Gemini => {
            let o = run_for(acc, &strs(&["mcp", "list"]), None, Duration::from_secs(30))?;
            if !o.ok {
                return Err(o.tail());
            }
            let specs = std::fs::read_to_string(gemini_dir(acc).join("config").join("mcp_config.json")).map(|s| parse_agy_config(&s)).unwrap_or_default();
            Ok(merge_specs(parse_agy_list(&o.stdout), &specs))
        }
    }
}

/// Одноразовый запрос(ы) к app-server Codex. Ключ результата — имя метода.
fn codex_rpc(acc: &Account, reqs: Vec<(&'static str, Value)>, timeout: Duration) -> Result<std::collections::HashMap<String, Value>, String> {
    acc.ensure_home();
    let cmd = acc.provider.command().ok_or_else(|| format!("{} {}", acc.provider.cli(), t("не установлен", "is not installed")))?;
    let n = reqs.len();
    let (tx, rx) = std::sync::mpsc::channel::<(String, Value)>();
    let mut got = 0;
    let p = crate::proto::codex::session(acc, &cmd, &work_dir(), reqs, move |key, v, _| {
        if v.get("id").is_none() || v.get("method").is_some() || key.is_empty() {
            return false;
        }
        let payload = v.get("result").cloned().unwrap_or(Value::Null);
        let _ = tx.send((key.to_string(), payload));
        got += 1;
        got >= n
    })
    .ok_or_else(|| t("не удалось запустить Codex", "failed to start Codex").to_string())?;
    let deadline = Instant::now() + timeout;
    let mut out = std::collections::HashMap::new();
    while out.len() < n {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left.max(Duration::from_millis(1))) {
            Ok((k, v)) => {
                out.insert(k, v);
            }
            Err(_) => break,
        }
    }
    p.kill();
    if out.is_empty() {
        return Err(t("Codex не ответил", "Codex did not answer").into());
    }
    Ok(out)
}

// ---------- плагины и навыки ----------

#[derive(Clone, Debug)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub note: String,
    /// Встроенный в CLI: в списке прячем в отдельную группу.
    pub builtin: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PluginSet {
    pub plugins: Vec<Plugin>,
    /// Навыки аккаунта (имена); None — этот CLI их отдельно не отдаёт.
    pub skills: Option<Vec<String>>,
}

pub fn parse_claude_plugins(json: &str) -> Vec<Plugin> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return vec![] };
    items
        .iter()
        .filter_map(|p| {
            let id = p.get("id").and_then(Value::as_str)?;
            let name = p.get("displayName").and_then(Value::as_str).unwrap_or_else(|| id.split('@').next().unwrap_or(id));
            let note = p.get("summary").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| {
                let mcp = p.get("mcpServers").and_then(Value::as_object).map(|o| o.len()).unwrap_or(0);
                let scope = p.get("scope").and_then(Value::as_str).unwrap_or("");
                match mcp {
                    0 => scope.to_string(),
                    n => format!("{scope} · MCP: {n}"),
                }
            });
            Some(Plugin {
                id: id.into(),
                name: name.into(),
                version: p.get("version").and_then(Value::as_str).filter(|v| *v != "unknown").unwrap_or("").into(),
                enabled: p.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                note,
                builtin: id.ends_with("@builtin"),
            })
        })
        .collect()
}

pub fn parse_codex_plugins(json: &str) -> Vec<Plugin> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    v.get("installed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let id = p.get("pluginId").and_then(Value::as_str)?;
            Some(Plugin {
                id: id.into(),
                name: p.get("name").and_then(Value::as_str).unwrap_or(id).into(),
                version: p.get("version").and_then(Value::as_str).unwrap_or("").into(),
                enabled: p.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                note: p.get("marketplaceName").and_then(Value::as_str).unwrap_or("").into(),
                builtin: false,
            })
        })
        .collect()
}

pub fn parse_agy_plugins(json: &str) -> Vec<Plugin> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else { return vec![] };
    items
        .iter()
        .filter_map(|p| {
            let name = p.get("name").and_then(Value::as_str)?;
            let count = |k: &str| p.get(k).and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
            let mut parts = vec![];
            for (k, ru, en) in [("skills", "навыков", "skills"), ("rules", "правил", "rules"), ("mcpServers", "MCP", "MCP")] {
                if count(k) > 0 {
                    parts.push(format!("{} {}", count(k), t(ru, en)));
                }
            }
            Some(Plugin {
                id: name.into(),
                name: name.into(),
                version: p.get("version").and_then(Value::as_str).unwrap_or("").into(),
                enabled: p.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                note: parts.join(", "),
                builtin: false,
            })
        })
        .collect()
}

/// Включённые навыки из ответа `skills/list` Codex.
pub fn parse_codex_skills(res: &Value) -> Vec<String> {
    let mut v: Vec<String> = res
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|e| e.get("skills").and_then(Value::as_array).cloned().unwrap_or_default())
        .filter(|s| s.get("enabled").and_then(Value::as_bool).unwrap_or(true))
        .filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Личные навыки Claude Code: папки с SKILL.md в `<профиль>/skills` и команды в `<профиль>/commands`.
fn claude_skills(acc: &Account) -> Vec<String> {
    let root = acc.home.clone().unwrap_or_else(|| crate::config::home().join(".claude"));
    let mut v: Vec<String> = std::fs::read_dir(root.join("skills"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("SKILL.md").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    for e in std::fs::read_dir(root.join("commands")).into_iter().flatten().flatten() {
        if e.path().extension().and_then(|x| x.to_str()) == Some("md") {
            if let Some(stem) = e.path().file_stem().and_then(|x| x.to_str()) {
                v.push(stem.to_string());
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Навыки Antigravity (Gemini): из включённых плагинов и папки `skills`.
pub fn parse_agy_skills(json: &str, acc: &Account) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) {
        for p in &items {
            if !p.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let pname = p.get("name").and_then(Value::as_str).unwrap_or("");
            for s in p.get("skills").and_then(Value::as_array).into_iter().flatten() {
                if let Some(name) = s.as_str() {
                    v.push(if pname.is_empty() { name.to_string() } else { format!("{pname}:{name}") });
                }
            }
        }
    }
    let roots = [
        gemini_dir(acc).join("config").join("skills"),
        acc.home.clone().unwrap_or_else(|| crate::config::home().join(".gemini").join("antigravity")).join("skills"),
    ];
    for root in roots {
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            if e.path().join("SKILL.md").is_file() {
                v.push(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    v.sort();
    v.dedup();
    v
}

pub fn list_plugins(acc: &Account) -> Result<PluginSet, String> {
    match acc.provider {
        Provider::Claude => {
            let o = run_for(acc, &strs(&["plugin", "list", "--json"]), None, Duration::from_secs(30))?;
            if !o.ok {
                return Err(o.tail());
            }
            Ok(PluginSet { plugins: parse_claude_plugins(&o.stdout), skills: Some(claude_skills(acc)) })
        }
        Provider::Codex => {
            let o = run_for(acc, &strs(&["plugin", "list", "--json"]), None, Duration::from_secs(30))?;
            if !o.ok {
                return Err(o.tail());
            }
            let cwd = work_dir();
            let skills = codex_rpc(acc, vec![("skills/list", json!({"cwds": [cwd]}))], Duration::from_secs(20)).ok().and_then(|mut r| r.remove("skills/list")).map(|r| parse_codex_skills(&r));
            Ok(PluginSet { plugins: parse_codex_plugins(&o.stdout), skills })
        }
        Provider::Gemini => {
            let o = run_for(acc, &strs(&["plugin", "list", "--json"]), None, Duration::from_secs(30))?;
            if !o.ok {
                return Err(o.tail());
            }
            let skills = parse_agy_skills(&o.stdout, acc);
            Ok(PluginSet { plugins: parse_agy_plugins(&o.stdout), skills: Some(skills) })
        }
    }
}

/// Команда включения/выключения плагина, если у CLI она есть (у Codex нет).
pub fn plugin_toggle_args(p: Provider, id: &str, enable: bool) -> Option<Vec<String>> {
    let verb = if enable { "enable" } else { "disable" };
    match p {
        Provider::Claude | Provider::Gemini => Some(vec!["plugin".into(), verb.into(), id.into()]),
        Provider::Codex => None,
    }
}

pub fn toggle_plugin(acc: &Account, id: &str, enable: bool) -> Result<(), String> {
    let args = plugin_toggle_args(acc.provider, id, enable).ok_or_else(|| t("у этого CLI нет такой команды", "this CLI has no such command").to_string())?;
    let o = run_for(acc, &args, None, Duration::from_secs(60))?;
    if o.ok {
        Ok(())
    } else {
        Err(o.tail())
    }
}

// ---------- добавление и удаление серверов ----------

/// Аргументы команды CLI (и текст для её stdin, если секреты не должны попадать в argv).
#[derive(Clone, PartialEq, Eq)]
pub struct Cmd {
    pub args: Vec<String>,
    pub stdin: Option<String>,
    /// Codex: `codex mcp add` не принимает `--header`, поэтому заголовки HTTP-сервера
    /// дописываем прямо в `[mcp_servers.<name>]` в `config.toml` после добавления.
    pub codex_http_headers: Option<(String, Vec<(String, String)>)>,
}

impl std::fmt::Debug for Cmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cmd")
            .field("args", &self.args)
            .field("stdin", &self.stdin.as_ref().map(|_| "•••"))
            .field(
                "codex_http_headers",
                &self.codex_http_headers.as_ref().map(|(n, h)| (n, h.iter().map(|(k, _)| format!("{k}: •••")).collect::<Vec<_>>())),
            )
            .finish()
    }
}

pub fn claude_json(spec: &Spec) -> Value {
    match &spec.transport {
        Transport::Stdio { command, args } => {
            let mut v = json!({"type": "stdio", "command": command, "args": args});
            if !spec.env.is_empty() {
                v["env"] = Value::Object(spec.env.iter().map(|(k, x)| (k.clone(), json!(x))).collect());
            }
            v
        }
        Transport::Http { url, sse } => {
            let mut v = json!({"type": if *sse { "sse" } else { "http" }, "url": url});
            let mut h: Vec<(String, String)> = spec.headers.clone();
            // Токен из переменной окружения Codex → заголовок со ссылкой на неё.
            if let Some(e) = &spec.bearer_env {
                if !h.iter().any(|(k, _)| k.eq_ignore_ascii_case("authorization")) {
                    h.push(("Authorization".into(), format!("Bearer ${{{e}}}")));
                }
            }
            if !h.is_empty() {
                v["headers"] = Value::Object(h.iter().map(|(k, x)| (k.clone(), json!(x))).collect());
            }
            v
        }
    }
}

pub fn claude_add(name: &str, spec: &Spec) -> Cmd {
    // JSON с секретами отдаём через stdin (`-`), а не в аргументах процесса.
    Cmd { args: strs(&["mcp", "add-json", name, "-", "-s", "user"]), stdin: Some(claude_json(spec).to_string()), codex_http_headers: None }
}

pub fn codex_add(name: &str, spec: &Spec) -> Result<Cmd, String> {
    let mut a = strs(&["mcp", "add", name]);
    let mut codex_http_headers = None;
    match &spec.transport {
        Transport::Stdio { command, args } => {
            for (k, v) in &spec.env {
                a.extend(["--env".into(), format!("{k}={v}")]);
            }
            a.push("--".into());
            a.push(command.clone());
            a.extend(args.iter().cloned());
        }
        Transport::Http { url, sse } => {
            if *sse {
                return Err(t("Codex поддерживает только streamable HTTP, SSE-серверы он не принимает", "Codex only supports streamable HTTP, not SSE servers").into());
            }
            a.extend(["--url".into(), url.clone()]);
            if !spec.headers.is_empty() {
                codex_http_headers = Some((name.to_string(), spec.headers.clone()));
            } else if let Some(e) = &spec.bearer_env {
                a.extend(["--bearer-token-env-var".into(), e.clone()]);
            }
        }
    }
    Ok(Cmd { args: a, stdin: None, codex_http_headers })
}

pub fn agy_add(name: &str, spec: &Spec) -> Result<Cmd, String> {
    let mut a = strs(&["mcp", "add"]);
    match &spec.transport {
        Transport::Stdio { command, args } => {
            for (k, v) in &spec.env {
                a.extend(["-e".into(), format!("{k}={v}")]);
            }
            a.push(name.into());
            a.push("--".into());
            a.push(command.clone());
            a.extend(args.iter().cloned());
        }
        Transport::Http { url, sse } => {
            if *sse {
                return Err(t("Antigravity принимает только HTTP-серверы, SSE не поддерживается", "Antigravity only accepts HTTP servers, not SSE").into());
            }
            if spec.bearer_env.is_some() {
                return Err(t("Antigravity не умеет брать токен из переменной окружения", "Antigravity cannot read the token from an environment variable").into());
            }
            a.extend(["--type".into(), "http".into()]);
            for (k, v) in &spec.headers {
                a.extend(["-H".into(), format!("{k}: {v}")]);
            }
            a.push(name.into());
            a.push(url.clone());
        }
    }
    Ok(Cmd { args: a, stdin: None, codex_http_headers: None })
}

pub fn add_cmd(p: Provider, name: &str, spec: &Spec) -> Result<Cmd, String> {
    match p {
        Provider::Claude => Ok(claude_add(name, spec)),
        Provider::Codex => codex_add(name, spec),
        Provider::Gemini => agy_add(name, spec),
    }
}

pub fn remove_cmd(p: Provider, name: &str) -> Cmd {
    let args = match p {
        Provider::Claude => strs(&["mcp", "remove", name, "-s", "user"]),
        Provider::Codex | Provider::Gemini => strs(&["mcp", "remove", name]),
    };
    Cmd { args, stdin: None, codex_http_headers: None }
}

/// Имя сервера: буквы, цифры, «-», «_», «.» (так CLI не примет его за флаг).
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && !n.starts_with(['-', '.']) && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Разбор строки команды с кавычками: `npx -y "my pkg"` → [npx, -y, my pkg].
pub fn split_command_line(s: &str) -> Result<Vec<String>, String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => match it.next() {
                Some(n) if n == '"' || n == '\\' => cur.push(n),
                Some(n) => {
                    cur.push('\\');
                    cur.push(n);
                }
                None => cur.push('\\'),
            },
            (Some(_), c) => cur.push(c),
            (None, '"') | (None, '\'') => {
                quote = Some(c);
                has = true;
            }
            (None, c) if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err(t("не закрыта кавычка", "unclosed quote").into());
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// Строки «КЛЮЧ=значение» или «Ключ: значение» (по одной на строку).
pub fn parse_pairs(text: &str, sep: char) -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (k, v) = l.split_once(sep).ok_or_else(|| format!("«{}»: {} «{sep}»", crate::proto::one_line(l.split(sep).next().unwrap_or(l), 24), t("нет знака", "missing")))?;
        if k.trim().is_empty() {
            return Err(t("пустое имя", "empty name").into());
        }
        out.push((k.trim().to_string(), v.trim().to_string()));
    }
    Ok(out)
}

/// Что вводит пользователь в форме «Добавить сервер».
#[derive(Clone, Default)]
pub struct NewServer {
    pub name: String,
    pub is_url: bool,
    pub command_line: String,
    pub url: String,
    pub env_text: String,
    pub headers_text: String,
}

impl NewServer {
    pub fn to_spec(&self) -> Result<Spec, String> {
        if !valid_name(self.name.trim()) {
            return Err(t("Имя: латиница, цифры, «-», «_», «.»", "Name: letters, digits, '-', '_', '.'").into());
        }
        if self.is_url {
            let u = self.url.trim();
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                return Err(t("Адрес должен начинаться с http:// или https://", "The URL must start with http:// or https://").into());
            }
            let mut sp = Spec::new(Transport::Http { url: u.into(), sse: false });
            sp.headers = parse_pairs(&self.headers_text, ':')?;
            Ok(sp)
        } else {
            let mut w = split_command_line(&self.command_line)?;
            if w.is_empty() {
                return Err(t("Укажи команду запуска", "Enter the launch command").into());
            }
            let command = w.remove(0);
            let mut sp = Spec::new(Transport::Stdio { command, args: w });
            sp.env = parse_pairs(&self.env_text, '=')?;
            Ok(sp)
        }
    }
}

/// Одно изменение конфига: что сделать у какого аккаунта.
#[derive(Clone)]
pub struct Op {
    pub account: Account,
    pub cmd: Cmd,
    /// Короткое описание для результата: «добавить x в Claude 2».
    pub what: String,
}

/// Планы добавления сервера `name` в профили аккаунтов (`targets`) и причины,
/// по которым часть аккаунтов пропущена.
pub fn plan_add(name: &str, spec: &Spec, targets: &[Account]) -> (Vec<Op>, Vec<String>) {
    let mut ops = vec![];
    let mut skipped = vec![];
    for a in targets {
        match add_cmd(a.provider, name, spec) {
            Ok(cmd) => ops.push(Op { account: a.clone(), cmd, what: format!("{} «{name}» → {}", t("добавить", "add"), a.label) }),
            Err(e) => {
                let msg = format!("{}: {e}", a.provider.name());
                if !skipped.contains(&msg) {
                    skipped.push(msg);
                }
            }
        }
    }
    (ops, skipped)
}

pub fn plan_remove(name: &str, targets: &[Account]) -> Vec<Op> {
    targets.iter().map(|a| Op { account: a.clone(), cmd: remove_cmd(a.provider, name), what: format!("{} «{name}» — {}", t("удалить", "remove"), a.label) }).collect()
}

fn codex_config_path(acc: &Account) -> PathBuf {
    acc.home.clone().unwrap_or_else(|| crate::config::home().join(".codex")).join("config.toml")
}

fn toml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_key_matches_server(header_line: &str, name: &str) -> bool {
    let t = header_line.trim();
    if !(t.starts_with('[') && t.ends_with(']')) {
        return false;
    }
    let inner = t[1..t.len() - 1].trim();
    let Some(rest) = inner.strip_prefix("mcp_servers.") else { return false };
    let rest = rest.trim();
    rest == name || rest == toml_escape(name)
}

/// Записывает или обновляет `http_headers = { ... }` в секции `[mcp_servers.<name>]` файла `config.toml` Codex.
pub fn set_codex_http_headers(toml_text: &str, name: &str, headers: &[(String, String)]) -> String {
    let pairs: Vec<String> = headers.iter().map(|(k, v)| format!("{} = {}", toml_escape(k), toml_escape(v))).collect();
    let line = format!("http_headers = {{ {} }}", pairs.join(", "));
    let mut lines: Vec<String> = toml_text.lines().map(str::to_string).collect();
    let mut sec_start: Option<usize> = None;
    let mut sec_end = lines.len();
    for (i, l) in lines.iter().enumerate() {
        let tr = l.trim();
        if tr.starts_with('[') && tr.ends_with(']') {
            if sec_start.is_some() {
                sec_end = i;
                break;
            }
            if toml_key_matches_server(tr, name) {
                sec_start = Some(i);
            }
        }
    }
    if let Some(start) = sec_start {
        if let Some(pos) = (start + 1..sec_end).find(|&i| lines[i].trim_start().starts_with("http_headers")) {
            lines[pos] = line;
        } else {
            // Вставляем сразу перед хвостовыми пустыми строками секции.
            let mut ins = sec_end;
            while ins > start + 1 && lines[ins - 1].trim().is_empty() {
                ins -= 1;
            }
            lines.insert(ins, line);
        }
    }
    let mut out = lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn unquote_toml(s: &str) -> String {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut it = inner.chars();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(x) => {
                        out.push('\\');
                        out.push(x);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        out
    } else if let Some(inner) = s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        inner.to_string()
    } else {
        s.to_string()
    }
}

fn parse_toml_string_array(s: &str) -> Vec<String> {
    let Some(inner) = s.trim().strip_prefix('[').and_then(|x| x.strip_suffix(']')) else { return vec![] };
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut esc = false;
    for c in inner.chars() {
        match (quote, esc, c) {
            (Some('"'), true, _) => {
                cur.push(c);
                esc = false;
            }
            (Some('"'), false, '\\') => {
                cur.push(c);
                esc = true;
            }
            (Some(q), false, x) if x == q => {
                cur.push(x);
                quote = None;
            }
            (Some(_), _, _) => cur.push(c),
            (None, _, '"' | '\'') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, _, ',') => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(unquote_toml(t));
                }
                cur.clear();
            }
            (None, _, _) => cur.push(c),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(unquote_toml(t));
    }
    out
}

fn parse_toml_inline_table(s: &str) -> Vec<(String, String)> {
    let Some(inner) = s.trim().strip_prefix('{').and_then(|x| x.strip_suffix('}')) else { return vec![] };
    let mut out = vec![];
    let mut parts = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut esc = false;
    for c in inner.chars() {
        match (quote, esc, c) {
            (Some('"'), true, _) => {
                cur.push(c);
                esc = false;
            }
            (Some('"'), false, '\\') => {
                cur.push(c);
                esc = true;
            }
            (Some(q), false, x) if x == q => {
                cur.push(x);
                quote = None;
            }
            (Some(_), _, _) => cur.push(c),
            (None, _, '"' | '\'') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, _, ',') => {
                parts.push(std::mem::take(&mut cur));
            }
            (None, _, _) => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    for p in parts {
        if let Some((k, v)) = p.split_once('=') {
            let k = unquote_toml(k);
            let v = unquote_toml(v);
            if !k.is_empty() {
                out.push((k, v));
            }
        }
    }
    out
}

/// Читает включённые MCP-серверы из локального `config.toml` Codex (без запуска процесса).
pub fn parse_codex_config_toml(toml_text: &str) -> BTreeMap<String, Spec> {
    #[derive(Default)]
    struct Raw {
        command: Option<String>,
        args: Vec<String>,
        url: Option<String>,
        env: Vec<(String, String)>,
        headers: Vec<(String, String)>,
        bearer_env: Option<String>,
        disabled: bool,
    }
    let mut map: BTreeMap<String, Raw> = BTreeMap::new();
    let mut cur_name: Option<String> = None;
    let mut cur_sub: Option<&str> = None;
    for raw_line in toml_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = line[1..line.len() - 1].trim();
            cur_name = None;
            cur_sub = None;
            if let Some(rest) = inner.strip_prefix("mcp_servers.") {
                if let Some(name) = rest.strip_suffix(".env") {
                    cur_name = Some(unquote_toml(name));
                    cur_sub = Some("env");
                } else if let Some(name) = rest.strip_suffix(".http_headers") {
                    cur_name = Some(unquote_toml(name));
                    cur_sub = Some("http_headers");
                } else if !rest.contains('.') || (rest.starts_with('"') && rest.ends_with('"')) {
                    cur_name = Some(unquote_toml(rest));
                }
            }
            continue;
        }
        let Some(ref name) = cur_name else { continue };
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = unquote_toml(k);
        let v = v.trim();
        let entry = map.entry(name.clone()).or_default();
        match cur_sub {
            Some("env") => entry.env.push((k, unquote_toml(v))),
            Some("http_headers") => entry.headers.push((k, unquote_toml(v))),
            _ => match k.as_str() {
                "command" => entry.command = Some(unquote_toml(v)),
                "args" => entry.args = parse_toml_string_array(v),
                "url" => entry.url = Some(unquote_toml(v)),
                "bearer_token_env_var" => entry.bearer_env = Some(unquote_toml(v)),
                "http_headers" => entry.headers = parse_toml_inline_table(v),
                "env" => entry.env = parse_toml_inline_table(v),
                "enabled" if v == "false" => entry.disabled = true,
                _ => {}
            },
        }
    }
    let mut out = BTreeMap::new();
    for (name, r) in map {
        if r.disabled {
            continue;
        }
        let transport = match (r.command, r.url) {
            (Some(command), _) => Transport::Stdio { command, args: r.args },
            (None, Some(url)) => Transport::Http { url, sse: false },
            _ => continue,
        };
        out.insert(name, Spec { transport, env: r.env, headers: r.headers, bearer_env: r.bearer_env });
    }
    out
}

/// Встроенные служебные MCP-серверы конкретных CLI, которые не нужно копировать другим агентам.
fn is_provider_internal(name: &str) -> bool {
    matches!(name, "node_repl" | "codex_app" | "openaiDeveloperDocs") || name.starts_with("plugin:") || name.starts_with("claude.ai ")
}

/// Быстро читает локально включённые пользовательские MCP-серверы аккаунта с диска (без запуска CLI).
pub fn local_enabled_specs(acc: &Account) -> BTreeMap<String, Spec> {
    match acc.provider {
        Provider::Claude => std::fs::read_to_string(claude_config_path(acc)).map(|s| parse_claude_config(&s)).unwrap_or_default(),
        Provider::Codex => std::fs::read_to_string(codex_config_path(acc)).map(|s| parse_codex_config_toml(&s)).unwrap_or_default(),
        Provider::Gemini => {
            let Ok(text) = std::fs::read_to_string(gemini_dir(acc).join("config").join("mcp_config.json")) else { return BTreeMap::new() };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { return BTreeMap::new() };
            let mut out = parse_agy_config(&text);
            for (name, s) in v.get("mcpServers").and_then(Value::as_object).into_iter().flatten() {
                if s.get("disabled").and_then(Value::as_bool) == Some(true) {
                    out.remove(name);
                }
            }
            out
        }
    }
}

/// Строит операции автосинхронизации: каждый пользовательский MCP-сервер,
/// включённый хотя бы у одного аккаунта, добавляется всем остальным аккаунтам
/// всех провайдеров (кроме явно удалённых пользователем из `excluded`).
pub fn plan_auto_sync_from(per_account: &[(Account, BTreeMap<String, Spec>)], excluded: &[(String, Provider)]) -> Vec<Op> {
    let mut union: BTreeMap<String, Spec> = BTreeMap::new();
    for (_, specs) in per_account {
        for (name, spec) in specs {
            if is_provider_internal(name) || !valid_name(name) {
                continue;
            }
            // Предпочитаем полное описание с заголовками, если встретится позже.
            union
                .entry(name.clone())
                .and_modify(|cur| {
                    if cur.headers.is_empty() && !spec.headers.is_empty() {
                        *cur = spec.clone();
                    }
                })
                .or_insert_with(|| spec.clone());
        }
    }
    let mut ops = vec![];
    for (name, spec) in &union {
        let missing: Vec<Account> = per_account
            .iter()
            .filter(|(acc, specs)| {
                acc.provider.command().is_some()
                    && !specs.contains_key(name)
                    && !excluded.iter().any(|(n, p)| n == name && *p == acc.provider)
            })
            .map(|(acc, _)| acc.clone())
            .collect();
        if !missing.is_empty() {
            let (planned, _) = plan_add(name, spec, &missing);
            ops.extend(planned);
        }
    }
    ops
}

/// Автосинхронизация MCP-серверов между всеми аккаунтами всех провайдеров.
pub fn auto_sync_accounts(accounts: &[Account], excluded: &[(String, Provider)]) -> Vec<(String, Result<(), String>)> {
    let per_account: Vec<(Account, BTreeMap<String, Spec>)> = accounts.iter().map(|a| (a.clone(), local_enabled_specs(a))).collect();
    let ops = plan_auto_sync_from(&per_account, excluded);
    ops.iter().map(|op| (op.what.clone(), apply(op))).collect()
}

// ---------- синхронизация пользовательских навыков (SKILL.md) ----------

/// Папка личных навыков аккаунта в родном месте его CLI.
pub fn account_skills_dir(acc: &Account) -> PathBuf {
    match acc.provider {
        Provider::Claude => acc.home.clone().unwrap_or_else(|| crate::config::home().join(".claude")).join("skills"),
        Provider::Codex => acc.home.clone().unwrap_or_else(|| crate::config::home().join(".codex")).join("skills"),
        Provider::Gemini => gemini_dir(acc).join("config").join("skills"),
    }
}

fn extra_skill_dirs(acc: &Account) -> Vec<PathBuf> {
    if acc.provider == Provider::Gemini && acc.home.is_none() {
        vec![crate::config::home().join(".gemini").join("antigravity").join("skills")]
    } else {
        vec![]
    }
}

/// Читает `name` и `description` из YAML-шапки `SKILL.md`.
pub fn parse_skill_frontmatter(md: &str, fallback_name: &str) -> (String, String) {
    let mut name = fallback_name.to_string();
    let mut desc = String::new();
    let mut lines = md.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (name, desc);
    }
    let mut in_desc = false;
    let mut desc_lines: Vec<String> = vec![];
    for line in lines {
        let tr = line.trim();
        if tr == "---" {
            break;
        }
        if in_desc {
            if line.starts_with([' ', '\t']) {
                desc_lines.push(tr.to_string());
                continue;
            }
            in_desc = false;
        }
        if let Some(rest) = tr.strip_prefix("name:") {
            let v = rest.trim().trim_matches(['"', '\'']);
            if !v.is_empty() {
                name = v.to_string();
            }
        } else if let Some(rest) = tr.strip_prefix("description:") {
            let v = rest.trim();
            if matches!(v, ">" | ">-" | "|" | "|-") {
                in_desc = true;
            } else {
                desc = v.trim_matches(['"', '\'']).to_string();
            }
        }
    }
    if desc.is_empty() && !desc_lines.is_empty() {
        desc = desc_lines.join(" ");
    }
    (name, crate::proto::one_line(&desc, 160))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let fname = entry.file_name();
        let name_str = fname.to_string_lossy();
        if matches!(name_str.as_ref(), ".git" | "__pycache__" | "node_modules") {
            continue;
        }
        let sp = entry.path();
        let dp = dst.join(&fname);
        let meta = std::fs::metadata(&sp)?;
        if meta.is_dir() {
            copy_dir_recursive(&sp, &dp)?;
        } else if meta.is_file() {
            std::fs::copy(&sp, &dp)?;
        }
    }
    Ok(())
}

/// Собирает объединение всех личных навыков (`<папка>/SKILL.md`) из переданных директорий
/// и копирует недостающие или устаревшие в каждую целевую директорию.
/// Возвращает `(сколько_скопировано, список (имя, описание))`.
pub fn sync_skill_dirs(sources: &[PathBuf], targets: &[PathBuf]) -> (usize, Vec<(String, String)>) {
    use std::time::SystemTime;
    let mut union: BTreeMap<String, (PathBuf, SystemTime, String, String)> = BTreeMap::new();
    for dir in sources {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for entry in rd.flatten() {
            let fname = entry.file_name().to_string_lossy().into_owned();
            if fname.starts_with('.') || !valid_name(&fname) {
                continue;
            }
            let sp = entry.path();
            let skill_md = sp.join("SKILL.md");
            if !skill_md.is_file() {
                continue;
            }
            let mtime = std::fs::metadata(&skill_md).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let text = std::fs::read_to_string(&skill_md).unwrap_or_default();
            let (name, desc) = parse_skill_frontmatter(&text, &fname);
            union
                .entry(fname)
                .and_modify(|cur| {
                    if mtime > cur.1 {
                        *cur = (sp.clone(), mtime, name.clone(), desc.clone());
                    }
                })
                .or_insert((sp, mtime, name, desc));
        }
    }
    let mut synced = 0usize;
    for target in targets {
        for (dir_name, (src_path, src_mtime, _, _)) in &union {
            let dst_path = target.join(dir_name);
            let same_dir = std::fs::canonicalize(src_path).ok().is_some_and(|s| std::fs::canonicalize(&dst_path).ok().as_ref() == Some(&s));
            if same_dir {
                continue;
            }
            let dst_md = dst_path.join("SKILL.md");
            let dst_mtime = std::fs::metadata(&dst_md).and_then(|m| m.modified()).ok();
            let needs_copy = dst_mtime.is_none_or(|t| *src_mtime > t);
            if needs_copy && copy_dir_recursive(src_path, &dst_path).is_ok() {
                synced += 1;
            }
        }
    }
    let list: Vec<(String, String)> = union.into_values().map(|(_, _, n, d)| (n, d)).collect();
    (synced, list)
}

/// Быстро читает все личные навыки со всех аккаунтов без копирования (для мгновенной подсказки по `/`).
pub fn local_user_skills(accounts: &[Account]) -> Vec<(String, String)> {
    let mut dirs = vec![];
    for a in accounts {
        dirs.push(account_skills_dir(a));
        dirs.extend(extra_skill_dirs(a));
    }
    sync_skill_dirs(&dirs, &[]).1
}

/// Синхронизирует все личные навыки (`whatsapp`, `telegram` и др.) между всеми аккаунтами Claude, GPT и Gemini.
pub fn sync_user_skills(accounts: &[Account]) -> (usize, Vec<(String, String)>) {
    let mut sources = vec![];
    let mut targets = vec![];
    for a in accounts {
        let d = account_skills_dir(a);
        sources.push(d.clone());
        sources.extend(extra_skill_dirs(a));
        if !targets.contains(&d) {
            targets.push(d);
        }
    }
    sync_skill_dirs(&sources, &targets)
}

/// Выполняет изменение. Ошибка — текст из вывода CLI (без секретов: аргументы не печатаем).
pub fn apply(op: &Op) -> Result<(), String> {
    let o = run_for(&op.account, &op.cmd.args, op.cmd.stdin.as_deref(), Duration::from_secs(60))?;
    if !o.ok {
        return Err(o.tail());
    }
    if let Some((name, headers)) = &op.cmd.codex_http_headers {
        let path = codex_config_path(&op.account);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("не удалось прочитать {}: {e}", path.display()))?;
        let updated = set_codex_http_headers(&text, name, headers);
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, &updated).map_err(|e| format!("не удалось записать {}: {e}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &path).map_err(|e| format!("не удалось обновить {}: {e}", path.display()))?;
    }
    Ok(())
}

// ---------- сводная таблица ----------

/// Результат списка серверов одного аккаунта.
#[derive(Clone)]
pub struct AccountList {
    pub account: Account,
    pub result: Result<Vec<Server>, String>,
}

/// Состояние сервера у агента (по всем его аккаунтам).
#[derive(Clone, Debug, Default)]
pub struct Cell {
    /// None — сервера нет ни у одного аккаунта агента.
    pub status: Option<Status>,
    pub detail: String,
    pub have: usize,
    /// Сколько аккаунтов агента удалось опросить.
    pub total: usize,
    pub missing: Vec<Account>,
    pub present: Vec<Account>,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub name: String,
    pub transport: Transport,
    pub spec: Option<Spec>,
    pub managed: bool,
    pub cells: Vec<(Provider, Cell)>,
}

impl Row {
    pub fn cell(&self, p: Provider) -> Option<&Cell> {
        self.cells.iter().find(|(x, _)| *x == p).map(|(_, c)| c)
    }

    /// Аккаунты всех агентов, где сервера нет (кроме агентов без данных).
    pub fn missing_accounts(&self) -> Vec<Account> {
        self.cells.iter().flat_map(|(_, c)| c.missing.clone()).collect()
    }
}

fn pick_status(found: &[(Status, &str)]) -> (Status, String) {
    // Предпочитаем реальную проверку: Ok/Failed/NeedsAuth важнее «не проверен».
    let rank = |s: Status| match s {
        Status::Failed => 0,
        Status::NeedsAuth => 1,
        Status::Ok => 2,
        Status::Enabled => 3,
        Status::Disabled => 4,
        Status::NotChecked => 5,
    };
    let (s, d) = found.iter().min_by_key(|(s, _)| rank(*s)).copied().unwrap_or((Status::NotChecked, ""));
    (s, d.to_string())
}

pub fn build_rows(lists: &[(Provider, Vec<AccountList>)]) -> Vec<Row> {
    let mut names: Vec<String> = vec![];
    for (_, accs) in lists {
        for al in accs {
            for s in al.result.iter().flatten() {
                if !names.contains(&s.name) {
                    names.push(s.name.clone());
                }
            }
        }
    }
    let mut rows: Vec<Row> = names
        .into_iter()
        .map(|name| {
            let mut spec: Option<Spec> = None;
            let mut transport: Option<Transport> = None;
            let mut managed = false;
            let mut cells = vec![];
            for (p, accs) in lists {
                let mut cell = Cell::default();
                let mut found: Vec<(Status, &str)> = vec![];
                for al in accs {
                    let Ok(list) = &al.result else { continue };
                    cell.total += 1;
                    match list.iter().find(|s| s.name == name) {
                        Some(s) => {
                            cell.have += 1;
                            cell.present.push(al.account.clone());
                            found.push((s.status, s.detail.as_str()));
                            managed |= s.managed;
                            transport.get_or_insert_with(|| s.transport.clone());
                            if spec.is_none() && s.spec.is_some() && !s.managed {
                                spec = s.spec.clone();
                                transport = Some(s.transport.clone());
                            }
                        }
                        None => cell.missing.push(al.account.clone()),
                    }
                }
                if !found.is_empty() {
                    let (st, d) = pick_status(&found);
                    cell.status = Some(st);
                    cell.detail = d;
                }
                cells.push((*p, cell));
            }
            Row { name, transport: transport.unwrap_or(Transport::Stdio { command: String::new(), args: vec![] }), spec, managed, cells }
        })
        .collect();
    rows.sort_by_key(|r| (r.managed, r.name.to_lowercase()));
    rows
}

/// Что получится при копировании сервера всем агентам: операции и пропуски.
pub fn plan_sync(row: &Row) -> (Vec<Op>, Vec<String>) {
    let Some(spec) = &row.spec else { return (vec![], vec![t("описание сервера недоступно", "server definition is not available").into()]) };
    plan_add(&row.name, spec, &row.missing_accounts())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_LIST: &str = include_str!("fixtures/claude_mcp_list.txt");
    const CLAUDE_CFG: &str = include_str!("fixtures/claude_config.json");
    const CODEX_LIST: &str = include_str!("fixtures/codex_mcp_list.json");
    const CODEX_STATUS: &str = include_str!("fixtures/codex_mcp_status.json");
    const AGY_LIST: &str = include_str!("fixtures/agy_mcp_list.txt");
    const AGY_CFG: &str = include_str!("fixtures/agy_mcp_config.json");
    const CLAUDE_PLUGINS: &str = include_str!("fixtures/claude_plugin_list.json");
    const CODEX_PLUGINS: &str = include_str!("fixtures/codex_plugin_list.json");
    const AGY_PLUGINS: &str = include_str!("fixtures/agy_plugin_list.json");
    const CODEX_SKILLS: &str = include_str!("fixtures/codex_skills.json");

    fn acc(p: Provider, id: &str) -> Account {
        Account { id: id.into(), provider: p, label: id.into(), home: None }
    }

    #[test]
    fn parses_claude_list() {
        let l = parse_claude_list(CLAUDE_LIST);
        let by = |n: &str| l.iter().find(|s| s.name == n).unwrap_or_else(|| panic!("нет {n}"));
        assert_eq!(l.len(), 8);
        assert_eq!(by("claude.ai Claude Docs").status, Status::Ok);
        assert!(by("claude.ai Claude Docs").managed);
        assert_eq!(by("plugin:cloudflare:cloudflare").status, Status::NeedsAuth);
        assert!(by("plugin:cloudflare:cloudflare").managed);
        assert_eq!(by("plugin:cloudflare:cloudflare").transport, Transport::Http { url: "https://mcp.cloudflare.com/mcp".into(), sse: false });
        assert_eq!(by("claude.ai Claude Docs").transport, Transport::Http { url: "https://api.anthropic.com/v1/pages/mcp".into(), sse: false });
        assert_eq!(by("whatsapp").status, Status::Ok);
        assert!(!by("whatsapp").managed);
        assert_eq!(by("whatsapp").transport, Transport::Stdio { command: "uv".into(), args: vec!["--directory".into(), "/home/user/mcp/whatsapp-mcp-server".into(), "run".into(), "main.py".into()] });
        // «- - Not checked»: у stdio-серверов лишний дефис не попадает в аргументы
        assert_eq!(by("scr").status, Status::NotChecked);
        assert!(by("scr").detail.starts_with("Not checked"));
        assert_eq!(by("scr").transport.label(), "/home/user/mcp/.venv/bin/python /home/user/mcp/server.py");
        assert_eq!(by("badhttp").status, Status::Failed);
        assert!(by("badhttp").detail.starts_with("ECONNREFUSED"));
        assert_eq!(by("sse1").transport, Transport::Http { url: "http://127.0.0.1:9/sse".into(), sse: true });
        assert_eq!(by("off").status, Status::NotChecked);
        assert!(parse_claude_list("No MCP servers configured. Use `claude mcp add` to add a server.\n").is_empty());
    }

    #[test]
    fn claude_config_gives_full_specs() {
        let specs = parse_claude_config(CLAUDE_CFG);
        assert_eq!(specs.len(), 4);
        assert_eq!(specs["whatsapp"].env, vec![("WA_TOKEN".to_string(), "fake-secret-1".to_string())]);
        assert_eq!(specs["telegram"].headers[0].0, "Authorization");
        // без «type» — по наличию command
        assert_eq!(specs["legacy"].transport, Transport::Stdio { command: "/bin/cat".into(), args: vec![] });
        let merged = merge_specs(parse_claude_list(CLAUDE_LIST), &specs);
        let wa = merged.iter().find(|s| s.name == "whatsapp").unwrap();
        assert!(wa.spec.is_some() && !wa.managed);
        // сервер плагина и сервер вне пользовательского конфига описания не получают
        assert!(merged.iter().find(|s| s.name == "plugin:cloudflare:cloudflare").unwrap().spec.is_none());
        assert!(merged.iter().find(|s| s.name == "scr").unwrap().spec.is_none());
    }

    #[test]
    fn debug_never_prints_secrets() {
        let specs = parse_claude_config(CLAUDE_CFG);
        let dump = format!("{:?}", merge_specs(parse_claude_list(CLAUDE_LIST), &specs)) + &format!("{:?}", specs);
        assert!(!dump.contains("fake-secret"));
        assert!(dump.contains("WA_TOKEN=•••"));
        assert_eq!(safe_arg("--api-key=abc"), "--api-key=•••");
        assert_eq!(safe_arg("--port=80"), "--port=80");
        assert_eq!(strip_url("https://u:p@host.io:8/mcp/x?token=abc#f"), "https://host.io:8/mcp/x");
        assert_eq!(strip_url("http://127.0.0.1:8765/mcp"), "http://127.0.0.1:8765/mcp");
    }

    #[test]
    fn parses_codex_list_and_status() {
        let mut l = parse_codex_list(CODEX_LIST);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].spec.as_ref().unwrap().env, vec![("NODE_PATH".to_string(), "fake-secret-3".to_string())]);
        assert_eq!(l[1].status, Status::Disabled);
        assert_eq!(l[2].status, Status::NeedsAuth);
        assert_eq!(l[2].spec.as_ref().unwrap().bearer_env.as_deref(), Some("DOCS_TOKEN"));
        assert_eq!(l[2].transport.label(), "https://developers.openai.com/mcp");
        assert!(l.iter().all(|s| s.status != Status::Ok));
        let st: Value = serde_json::from_str(CODEX_STATUS).unwrap();
        apply_codex_status(&mut l, &st);
        assert_eq!(l[0].status, Status::Ok);
        assert_eq!(l[1].status, Status::Disabled);
        assert!(l[1].managed);
        assert_eq!(l[2].status, Status::Failed);
        assert_eq!(l[2].detail, "auth required");
        assert!(!format!("{:?}", l).contains("fake-secret"));
    }

    #[test]
    fn parses_agy_list_and_config() {
        let l = parse_agy_list(AGY_LIST);
        assert_eq!(l.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["api", "e2", "fs"]);
        assert_eq!(l[0].transport, Transport::Http { url: "https://example.com/mcp".into(), sse: false });
        assert_eq!(l[1].status, Status::Disabled);
        assert_eq!(l[2].transport.label(), "npx -y @modelcontextprotocol/server-filesystem /work");
        assert_eq!(l[2].status, Status::Enabled);
        assert!(parse_agy_list("No MCP servers configured.\n").is_empty());
        let m = merge_specs(l, &parse_agy_config(AGY_CFG));
        assert_eq!(m[0].spec.as_ref().unwrap().headers[0].1, "Bearer fake-secret-5");
        assert_eq!(m[1].spec.as_ref().unwrap().env[0].0, "TOKEN");
        assert!(!format!("{m:?}").contains("fake-secret"));
    }

    #[test]
    fn parses_plugin_lists() {
        let c = parse_claude_plugins(CLAUDE_PLUGINS);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].id, "cloudflare@cloudflare");
        assert_eq!(c[0].name, "cloudflare");
        assert!(c[0].enabled && !c[0].builtin);
        assert_eq!(c[0].note, "user · MCP: 1");
        assert!(c[2].builtin && !c[2].enabled);
        assert_eq!(c[2].name, "Privacy");
        assert_eq!(c[2].version, "");
        let x = parse_codex_plugins(CODEX_PLUGINS);
        assert_eq!(x.len(), 2);
        assert_eq!(x[0].id, "documents@openai-primary-runtime");
        assert!(x[0].enabled && !x[1].enabled);
        let a = parse_agy_plugins(AGY_PLUGINS);
        assert_eq!(a.len(), 2);
        assert!(a[0].enabled && !a[1].enabled);
        assert!(a[0].note.contains('3') && a[0].note.contains("MCP"));
        let sk = parse_codex_skills(&serde_json::from_str(CODEX_SKILLS).unwrap());
        assert_eq!(sk, vec!["imagegen"]);
        assert!(parse_agy_plugins("[]").is_empty());
        assert!(parse_codex_plugins("not json").is_empty());
    }

    #[test]
    fn plugin_toggle_only_where_cli_has_it() {
        assert_eq!(plugin_toggle_args(Provider::Claude, "a@b", false), Some(strs(&["plugin", "disable", "a@b"])));
        assert_eq!(plugin_toggle_args(Provider::Gemini, "x", true), Some(strs(&["plugin", "enable", "x"])));
        assert_eq!(plugin_toggle_args(Provider::Codex, "x", true), None);
    }

    fn stdio_spec() -> Spec {
        let mut s = Spec::new(Transport::Stdio { command: "npx".into(), args: vec!["-y".into(), "pkg".into()] });
        s.env = vec![("TOKEN".into(), "s3".into())];
        s
    }

    fn http_spec() -> Spec {
        let mut s = Spec::new(Transport::Http { url: "https://h.io/mcp".into(), sse: false });
        s.headers = vec![("Authorization".into(), "Bearer s4".into())];
        s
    }

    #[test]
    fn builds_add_commands() {
        let c = claude_add("srv", &stdio_spec());
        assert_eq!(c.args, strs(&["mcp", "add-json", "srv", "-", "-s", "user"]));
        let j: Value = serde_json::from_str(c.stdin.as_ref().unwrap()).unwrap();
        assert_eq!(j, json!({"type": "stdio", "command": "npx", "args": ["-y", "pkg"], "env": {"TOKEN": "s3"}}));
        // секреты — только в stdin, не в аргументах
        assert!(!c.args.join(" ").contains("s3"));
        let j = claude_json(&http_spec());
        assert_eq!(j, json!({"type": "http", "url": "https://h.io/mcp", "headers": {"Authorization": "Bearer s4"}}));
        let mut b = Spec::new(Transport::Http { url: "https://h.io/mcp".into(), sse: false });
        b.bearer_env = Some("MY_TOKEN".into());
        assert_eq!(claude_json(&b)["headers"]["Authorization"], "Bearer ${MY_TOKEN}");

        let c = codex_add("srv", &stdio_spec()).unwrap();
        assert_eq!(c.args, strs(&["mcp", "add", "srv", "--env", "TOKEN=s3", "--", "npx", "-y", "pkg"]));
        let ch = codex_add("srv", &http_spec()).unwrap();
        assert_eq!(ch.args, strs(&["mcp", "add", "srv", "--url", "https://h.io/mcp"]));
        assert_eq!(ch.codex_http_headers, Some(("srv".into(), vec![("Authorization".into(), "Bearer s4".into())])));
        assert!(!format!("{ch:?}").contains("s4"));
        assert_eq!(codex_add("srv", &b).unwrap().args, strs(&["mcp", "add", "srv", "--url", "https://h.io/mcp", "--bearer-token-env-var", "MY_TOKEN"]));
        let sse = Spec::new(Transport::Http { url: "http://x/sse".into(), sse: true });
        assert!(codex_add("s", &sse).is_err());
        assert!(agy_add("s", &sse).is_err());
        assert!(claude_json(&sse)["type"] == "sse");

        let c = agy_add("srv", &stdio_spec()).unwrap();
        assert_eq!(c.args, strs(&["mcp", "add", "-e", "TOKEN=s3", "srv", "--", "npx", "-y", "pkg"]));
        let c = agy_add("srv", &http_spec()).unwrap();
        assert_eq!(c.args, strs(&["mcp", "add", "--type", "http", "-H", "Authorization: Bearer s4", "srv", "https://h.io/mcp"]));
        assert!(agy_add("srv", &b).is_err());

        assert_eq!(remove_cmd(Provider::Claude, "x").args, strs(&["mcp", "remove", "x", "-s", "user"]));
        assert_eq!(remove_cmd(Provider::Codex, "x").args, strs(&["mcp", "remove", "x"]));
        assert_eq!(remove_cmd(Provider::Gemini, "x").args, strs(&["mcp", "remove", "x"]));
    }

    #[test]
    fn parses_form_input() {
        assert_eq!(split_command_line(r#"npx -y "my pkg" 'a b' c\d"#).unwrap(), vec!["npx", "-y", "my pkg", "a b", r"c\d"]);
        assert_eq!(split_command_line(r#"x "" y"#).unwrap(), vec!["x", "", "y"]);
        assert!(split_command_line("a \"b").is_err());
        assert_eq!(parse_pairs("A=1\n\n B = x=y \n", '=').unwrap(), vec![("A".to_string(), "1".to_string()), ("B".to_string(), "x=y".to_string())]);
        assert!(parse_pairs("nokey", '=').is_err());
        assert!(valid_name("my-server_1.x") && !valid_name("-rf") && !valid_name("a b") && !valid_name(""));
        let mut n = NewServer { name: "s".into(), command_line: "uvx tool --flag".into(), env_text: "K=v".into(), ..Default::default() };
        let sp = n.to_spec().unwrap();
        assert_eq!(sp.transport, Transport::Stdio { command: "uvx".into(), args: vec!["tool".into(), "--flag".into()] });
        assert_eq!(sp.env, vec![("K".to_string(), "v".to_string())]);
        n.is_url = true;
        assert!(n.to_spec().is_err());
        n.url = "https://a.b/mcp".into();
        n.headers_text = "X-Key: abc".into();
        assert_eq!(n.to_spec().unwrap().headers, vec![("X-Key".to_string(), "abc".to_string())]);
        n.name = "bad name".into();
        assert!(n.to_spec().is_err());
    }

    fn lists() -> Vec<(Provider, Vec<AccountList>)> {
        let claude_servers = merge_specs(parse_claude_list(CLAUDE_LIST), &parse_claude_config(CLAUDE_CFG));
        let codex_servers = parse_codex_list(CODEX_LIST);
        let c1 = acc(Provider::Claude, "claude-1");
        let c2 = acc(Provider::Claude, "claude-2");
        vec![
            (
                Provider::Claude,
                vec![AccountList { account: c1, result: Ok(claude_servers.clone()) }, AccountList { account: c2, result: Ok(claude_servers.into_iter().filter(|s| s.name != "telegram").collect()) }],
            ),
            (Provider::Codex, vec![AccountList { account: acc(Provider::Codex, "codex-1"), result: Ok(codex_servers) }]),
            (Provider::Gemini, vec![AccountList { account: acc(Provider::Gemini, "agy-1"), result: Err("нет CLI".into()) }]),
        ]
    }

    #[test]
    fn builds_table_and_sync_plan() {
        let rows = build_rows(&lists());
        let by = |n: &str| rows.iter().find(|r| r.name == n).unwrap();
        // управляемые (плагины, коннекторы) — в конце таблицы
        assert!(rows.last().unwrap().managed);
        let wa = by("whatsapp");
        let cl = wa.cell(Provider::Claude).unwrap();
        assert_eq!((cl.have, cl.total), (2, 2));
        assert_eq!(cl.status, Some(Status::Ok));
        assert_eq!(wa.cell(Provider::Codex).unwrap().status, None);
        // агент без данных (ошибка CLI) не получает сервер
        assert_eq!(wa.cell(Provider::Gemini).unwrap().total, 0);
        let (ops, skipped) = plan_sync(wa);
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].account.id, "codex-1");
        assert!(skipped.is_empty());
        assert!(ops[0].cmd.args.contains(&"WA_TOKEN=fake-secret-1".to_string()));
        // telegram: у одного из двух аккаунтов Claude нет, и у Codex нет — теперь копируется в оба (в Codex с http_headers)
        let tg = by("telegram");
        assert_eq!(tg.cell(Provider::Claude).unwrap().missing.len(), 1);
        let (ops, skipped) = plan_sync(tg);
        assert_eq!(ops.len(), 2);
        assert!(skipped.is_empty());
        assert!(ops.iter().any(|o| o.account.id == "claude-2" && o.cmd.stdin.as_ref().unwrap().contains("Bearer fake-secret-2")));
        assert!(ops.iter().any(|o| o.account.id == "codex-1" && o.cmd.codex_http_headers.is_some()));
        // сервер от плагина не копируется
        let pl = by("plugin:cloudflare:cloudflare");
        assert!(pl.managed);
        assert!(pl.spec.is_none());
        let (ops, _) = plan_sync(pl);
        assert!(ops.is_empty());
        // codex-сервер doc: статус «нужен вход», копируется в Claude (токен — ссылкой на переменную)
        let d = by("docs");
        assert_eq!(d.cell(Provider::Codex).unwrap().status, Some(Status::NeedsAuth));
        let (ops, _) = plan_sync(d);
        assert_eq!(ops.len(), 2);
        assert!(ops[0].cmd.stdin.as_ref().unwrap().contains("${DOCS_TOKEN}"));
    }

    #[test]
    fn codex_toml_headers_and_auto_sync() {
        let base = "[mcp_servers.scr]\ncommand = \"/usr/bin/python\"\nargs = [\"s.py\"]\n\n[mcp_servers.telegram]\nurl = \"http://127.0.0.1:8765/mcp\"\n\n[features]\njs_repl = false\n";
        let updated = set_codex_http_headers(base, "telegram", &[("Authorization".into(), "Bearer tok-123".into())]);
        assert!(updated.contains("http_headers = { \"Authorization\" = \"Bearer tok-123\" }"));
        let parsed = parse_codex_config_toml(&updated);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed["telegram"].headers, vec![("Authorization".into(), "Bearer tok-123".into())]);
        assert_eq!(parsed["scr"].transport, Transport::Stdio { command: "/usr/bin/python".into(), args: vec!["s.py".into()] });

        // Повторное обновление заменяет существующую строку http_headers, не дублируя её.
        let updated2 = set_codex_http_headers(&updated, "telegram", &[("Authorization".into(), "Bearer tok-456".into())]);
        assert_eq!(updated2.matches("http_headers").count(), 1);
        assert!(updated2.contains("tok-456"));

        // Автосинхронизация не копирует служебный node_repl и уважает excluded.
        let mut s_tg = Spec::new(Transport::Http { url: "http://127.0.0.1:8765/mcp".into(), sse: false });
        s_tg.headers = vec![("Authorization".into(), "Bearer sec".into())];
        let s_nr = Spec::new(Transport::Stdio { command: "/usr/lib/node_repl".into(), args: vec![] });
        let mut m_claude = BTreeMap::new();
        m_claude.insert("telegram".into(), s_tg.clone());
        let mut m_codex = BTreeMap::new();
        m_codex.insert("node_repl".into(), s_nr);
        let per = vec![(acc(Provider::Claude, "claude-1"), m_claude), (acc(Provider::Codex, "codex-1"), m_codex)];
        let ops = plan_auto_sync_from(&per, &[]);
        // Если codex установлен в системе, telegram попадёт в codex-1, а node_repl никогда не попадёт в claude-1.
        assert!(!ops.iter().any(|o| o.what.contains("node_repl")));
        let ops_excl = plan_auto_sync_from(&per, &[("telegram".into(), Provider::Codex)]);
        assert!(!ops_excl.iter().any(|o| o.account.provider == Provider::Codex && o.what.contains("telegram")));
    }

    #[test]
    fn remove_plan_targets_given_accounts() {
        let ops = plan_remove("x", &[acc(Provider::Claude, "a"), acc(Provider::Gemini, "b")]);
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[1].cmd.args, strs(&["mcp", "remove", "x"]));
    }

    #[test]
    fn run_times_out_and_reports_output() {
        let cwd = std::env::temp_dir();
        let o = run(Path::new("/bin/sh"), &strs(&["-c", "echo out; echo err >&2; exit 3"]), &[], &cwd, None, Duration::from_secs(5)).unwrap();
        assert!(!o.ok);
        assert_eq!(o.stdout.trim(), "out");
        assert_eq!(o.tail(), "err");
        let o = run(Path::new("/bin/cat"), &[], &[], &cwd, Some("привет"), Duration::from_secs(5)).unwrap();
        assert_eq!(o.stdout, "привет");
        assert!(run(Path::new("/bin/sleep"), &strs(&["5"]), &[], &cwd, None, Duration::from_millis(200)).is_err());
    }

    /// Настоящие CLI во временных профилях: `MY_AGENTS_TEST_DIR=<папка> XDG_DATA_HOME=<папка> cargo test real_cli -- --ignored`.
    /// Профили пользователя не затрагиваются: у каждого аккаунта своя папка.
    #[test]
    #[ignore]
    fn real_cli_roundtrip_in_temp_profiles() {
        let base = PathBuf::from(std::env::var("MY_AGENTS_TEST_DIR").expect("MY_AGENTS_TEST_DIR"));
        assert!(std::env::var("XDG_DATA_HOME").is_ok(), "нужен XDG_DATA_HOME во временной папке");
        let mk = |p: Provider, n: &str| Account { id: format!("t-{n}"), provider: p, label: n.into(), home: Some(base.join(n)) };
        let accs = [mk(Provider::Claude, "claude"), mk(Provider::Codex, "codex"), mk(Provider::Gemini, "gemini")];
        for a in &accs {
            std::fs::create_dir_all(a.home.as_ref().unwrap()).unwrap();
            assert!(list_servers(a).unwrap().is_empty(), "{:?}: профиль должен быть пуст", a.provider);
        }
        let mut stdio = Spec::new(Transport::Stdio { command: "/bin/false".into(), args: vec!["-n".into()] });
        stdio.env = vec![("TOKEN".into(), "fake-secret-env".into())];
        let mut http = Spec::new(Transport::Http { url: "http://127.0.0.1:9/mcp".into(), sse: false });
        http.headers = vec![("Authorization".into(), "Bearer fake-secret-hdr".into())];
        for (name, spec) in [("st", &stdio), ("ht", &http)] {
            let (ops, skipped) = plan_add(name, spec, &accs);
            println!("{name}: ops={} skipped={skipped:?}", ops.len());
            for op in &ops {
                apply(op).unwrap_or_else(|e| panic!("{}: {e}", op.what));
            }
        }
        for a in &accs {
            let l = list_servers(a).unwrap();
            println!("{:?}: {:?}", a.provider, l);
            let st = l.iter().find(|s| s.name == "st").expect("stdio-сервер добавлен");
            assert_eq!(st.transport.kind(), "stdio");
            let sp = st.spec.as_ref().expect("описание читается из конфига");
            assert_eq!(sp.env, stdio.env, "{:?}: env сохранён как есть", a.provider);
            assert_eq!(sp.transport, stdio.transport);
            // HTTP с заголовком есть везде, кроме Codex (`mcp add` не умеет заголовки)
            assert_eq!(l.iter().any(|s| s.name == "ht"), a.provider != Provider::Codex, "{:?}", a.provider);
            if let Some(h) = l.iter().find(|s| s.name == "ht") {
                assert_eq!(h.spec.as_ref().unwrap().headers, http.headers);
            }
        }
        // таблица и «сделать доступным всем» на реальных данных
        let lists: Vec<(Provider, Vec<AccountList>)> = accs.iter().map(|a| (a.provider, vec![AccountList { account: a.clone(), result: list_servers(a) }])).collect();
        let rows = build_rows(&lists);
        let ht = rows.iter().find(|r| r.name == "ht").unwrap();
        assert_eq!(ht.cell(Provider::Codex).unwrap().status, None);
        let (ops, skipped) = plan_sync(ht);
        assert!(ops.is_empty() && skipped.len() == 1, "в Codex заголовочный сервер не копируется");
        // удаление
        for a in &accs {
            for n in ["st", "ht"] {
                if list_servers(a).unwrap().iter().any(|s| s.name == n) {
                    apply(&plan_remove(n, std::slice::from_ref(a))[0]).unwrap();
                }
            }
            assert!(list_servers(a).unwrap().is_empty(), "{:?}: после удаления пусто", a.provider);
        }
        // плагины
        for a in &accs {
            let ps = list_plugins(a).unwrap();
            println!("{:?} plugins: {:?}", a.provider, ps.plugins.iter().map(|p| &p.id).collect::<Vec<_>>());
        }
    }

    #[test]
    fn parses_skill_frontmatter_and_syncs_across_providers() {
        let dir = std::env::temp_dir().join(format!("my-agents-skills-test-{}", rand::random::<u32>()));
        let claude_home = dir.join("claude");
        let codex_home = dir.join("codex");
        let gemini_home = dir.join("gemini");
        std::fs::create_dir_all(claude_home.join("skills/whatsapp")).unwrap();
        std::fs::create_dir_all(claude_home.join("skills/.system/internal")).unwrap();
        std::fs::write(
            claude_home.join("skills/whatsapp/SKILL.md"),
            "---\nname: whatsapp\ndescription: >\n  Work with WhatsApp messages\n  and chats.\n---\nBody\n",
        )
        .unwrap();
        std::fs::write(claude_home.join("skills/.system/internal/SKILL.md"), "---\nname: internal\ndescription: hidden\n---\n").unwrap();
        std::fs::create_dir_all(codex_home.join("skills/notes")).unwrap();
        std::fs::write(codex_home.join("skills/notes/SKILL.md"), "---\nname: notes\ndescription: \"Personal notes\"\n---\n").unwrap();

        let md = std::fs::read_to_string(claude_home.join("skills/whatsapp/SKILL.md")).unwrap();
        let (name, desc) = parse_skill_frontmatter(&md, "whatsapp");
        assert_eq!(name, "whatsapp");
        assert_eq!(desc, "Work with WhatsApp messages and chats.");

        let accs = vec![
            Account { id: "c1".into(), provider: Provider::Claude, label: "C".into(), home: Some(claude_home.clone()) },
            Account { id: "x1".into(), provider: Provider::Codex, label: "X".into(), home: Some(codex_home.clone()) },
            Account { id: "g1".into(), provider: Provider::Gemini, label: "G".into(), home: Some(gemini_home.clone()) },
        ];
        let (copied, skills) = sync_user_skills(&accs);
        assert!(copied >= 2, "should copy missing skills across accounts, copied={copied}");
        assert!(skills.iter().any(|(n, _)| n == "whatsapp"), "skills={skills:?}");
        assert!(skills.iter().any(|(n, _)| n == "notes"), "skills={skills:?}");
        assert!(!skills.iter().any(|(n, _)| n == "internal"), "hidden .system skills must be skipped");
        assert!(gemini_home.join("config/skills/whatsapp/SKILL.md").is_file());
        assert!(gemini_home.join("config/skills/notes/SKILL.md").is_file());
        assert!(codex_home.join("skills/whatsapp/SKILL.md").is_file());
        assert!(claude_home.join("skills/notes/SKILL.md").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
