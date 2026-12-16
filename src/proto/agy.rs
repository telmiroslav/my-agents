//! Antigravity CLI через `agy acp`: Agent Client Protocol (JSON-RPC 2.0 по stdio).

use super::proc::{run, Proc};
use super::*;
use crate::config::Account;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct St {
    next_id: u64,
    pending: HashMap<u64, &'static str>,
    session_id: Option<String>,
    /// Пока идёт session/load, agy повторяет старую переписку: её не показываем.
    replaying: bool,
    turn: u64,
    /// (модель, уровень) → modelId в agy
    variants: HashMap<(String, String), String>,
    model: Option<String>,
    effort: Option<String>,
    mode: Mode,
    /// Сколько запросов `session/set_model` / `session/set_mode` ещё ждут ответа перед отправкой промпта.
    pending_settings: usize,
    queued: Vec<(String, Vec<std::path::PathBuf>)>,
}

pub struct AgyAgent {
    proc: Proc,
    st: Arc<Mutex<St>>,
}

fn mode_id(m: Mode) -> Option<&'static str> {
    match m.normalize_for(Provider::Gemini) {
        Mode::Ask => Some("default"),
        Mode::Edits => Some("accept-edits"),
        Mode::Auto => Some("auto"),
        Mode::Plan => Some("plan"),
        // В режиме Bypass запускаем `agy acp --dangerously-skip-permissions`,
        // поэтому `session/set_mode` поверх него не перетираем.
        Mode::Bypass => None,
        _ => Some("default"),
    }
}

fn request(proc: &Proc, st: &Arc<Mutex<St>>, kind: &'static str, method: &str, params: Value) {
    let id = {
        let mut s = st.lock().unwrap();
        s.next_id += 1;
        let n = s.next_id;
        s.pending.insert(n, kind);
        n
    };
    proc.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
}

fn init_params() -> Value {
    json!({
        "protocolVersion": 1,
        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
        "clientInfo": {"name": "my-agents", "version": env!("CARGO_PKG_VERSION")}
    })
}

/// `_meta` для session/new и session/load: дописывает инструкцию к системному промпту agy.
fn session_meta() -> Value {
    json!({"antigravity": {"systemPrompt": {"append": system_prompt()}}})
}

fn acp_args(acc: &Account, mode: Mode) -> Vec<String> {
    let mut a = vec!["acp".to_string()];
    a.extend(acc.profile_args());
    match mode.normalize_for(Provider::Gemini) {
        // Режим `auto` в Antigravity требует включённой OS-песочницы терминала (`--sandbox`),
        // иначе CLI не может авто-одобрять команды и продолжает спрашивать на каждое действие.
        Mode::Auto => a.push("--sandbox".into()),
        // Режим «Всегда разрешать» — родной флаг Antigravity CLI без подтверждений.
        Mode::Bypass => a.push("--dangerously-skip-permissions".into()),
        _ => {}
    }
    a
}

pub fn start(acc: &Account, cmd: &Path, opts: StartOpts, sink: Sink) -> Result<AgyAgent, String> {
    let mode = opts.mode.normalize_for(Provider::Gemini);
    let st = Arc::new(Mutex::new(St { model: opts.model.clone(), effort: opts.effort.clone(), mode, ..Default::default() }));
    let cell: Arc<Mutex<Option<Proc>>> = Arc::new(Mutex::new(None));
    let (cell_r, st_r, s_line, s_exit) = (cell.clone(), st.clone(), sink.clone(), sink.clone());
    let cwd = opts.cwd.clone();
    let resume = opts.resume.clone();
    let mut env = acc.env();
    env.extend(opts.chat_env());
    let proc = Proc::spawn(
        cmd,
        &acp_args(acc, mode),
        &env,
        &opts.cwd,
        move |v| {
            let Some(p) = cell_r.lock().unwrap().clone() else { return };
            handle_line(&v, &p, &st_r, &s_line, &cwd, resume.as_deref());
        },
        move |err| s_exit.send(AgentEvent::Exited(err)),
    )
    .map_err(|e| format!("Не удалось запустить Antigravity CLI: {e}"))?;
    *cell.lock().unwrap() = Some(proc.clone());
    request(&proc, &st, "init", "initialize", init_params());
    Ok(AgyAgent { proc, st })
}

fn new_session(proc: &Proc, st: &Arc<Mutex<St>>, cwd: &Path) {
    request(proc, st, "session", "session/new", json!({"cwd": cwd, "mcpServers": [], "_meta": session_meta()}));
}

fn apply_settings(proc: &Proc, st: &Arc<Mutex<St>>) -> usize {
    let (sid, model, effort, mode) = {
        let s = st.lock().unwrap();
        (s.session_id.clone(), s.model.clone(), s.effort.clone(), s.mode)
    };
    let Some(sid) = sid else { return 0 };
    let mut sent = 0usize;
    if let Some(m) = model {
        let id = resolve_model(st, &m, effort.as_deref());
        st.lock().unwrap().pending_settings += 1;
        request(proc, st, "set", "session/set_model", json!({"sessionId": sid, "modelId": id}));
        sent += 1;
    }
    if let Some(mid) = mode_id(mode) {
        st.lock().unwrap().pending_settings += 1;
        request(proc, st, "set", "session/set_mode", json!({"sessionId": sid, "modeId": mid}));
        sent += 1;
    }
    sent
}

fn flush_queued(proc: &Proc, st: &Arc<Mutex<St>>) {
    let queued = {
        let mut s = st.lock().unwrap();
        if s.session_id.is_none() || s.pending_settings > 0 {
            return;
        }
        std::mem::take(&mut s.queued)
    };
    for (q, f) in queued {
        prompt_now(proc, st, &q, &f);
    }
}

fn resolve_model(st: &Arc<Mutex<St>>, model: &str, effort: Option<&str>) -> String {
    let s = st.lock().unwrap();
    if let Some(e) = effort {
        if let Some(id) = s.variants.get(&(model.to_string(), e.to_string())) {
            return id.clone();
        }
    }
    model.to_string()
}

fn prompt_now(proc: &Proc, st: &Arc<Mutex<St>>, text: &str, files: &[std::path::PathBuf]) {
    let sid = {
        let mut s = st.lock().unwrap();
        if s.session_id.is_none() || s.pending_settings > 0 {
            s.queued.push((text.to_string(), files.to_vec()));
            return;
        }
        s.turn += 1;
        s.session_id.clone().unwrap()
    };
    let mut prompt = vec![];
    for f in files.iter().filter(|f| is_image(&f.to_string_lossy())) {
        if let Ok(b) = std::fs::read(f) {
            prompt.push(json!({"type": "image", "mimeType": mime_of(f), "data": base64(&b)}));
        }
    }
    prompt.push(json!({"type": "text", "text": format!("{text}{}", files_note(files))}));
    request(proc, st, "prompt", "session/prompt", json!({"sessionId": sid, "prompt": prompt}));
}

fn on_session_ready(proc: &Proc, st: &Arc<Mutex<St>>, sink: &Sink, sid: &str, res: &Value) {
    let (catalog, variants) = parse_models(res);
    {
        let mut s = st.lock().unwrap();
        s.session_id = Some(sid.to_string());
        s.replaying = false;
        s.variants.extend(variants);
    }
    if !catalog.is_empty() {
        sink.send(AgentEvent::Catalog(catalog));
    }
    if let Some(t) = res.pointer("/_meta/antigravity/tier/name").and_then(Value::as_str) {
        sink.send(AgentEvent::Status(AccountStatus { logged_in: Some(true), who: None, plan: Some(t.to_string()) }));
    }
    sink.send(AgentEvent::Started { native_id: sid.to_string(), model: res.pointer("/models/currentModelId").and_then(Value::as_str).map(str::to_string) });
    // Сначала применяем модель и режим, и только после их ответа отправляем
    // накопленный промпт — `agy acp` обрабатывает запросы в отдельных горутинах.
    if apply_settings(proc, st) == 0 {
        flush_queued(proc, st);
    }
}

fn handle_line(v: &Value, proc: &Proc, st: &Arc<Mutex<St>>, sink: &Sink, cwd: &Path, resume: Option<&str>) {
    let method = str_of(v, "method");
    let id = v.get("id");

    if method.is_none() {
        let Some(n) = id.and_then(Value::as_u64) else { return };
        let kind = st.lock().unwrap().pending.remove(&n).unwrap_or("");
        let res = v.get("result").cloned().unwrap_or(Value::Null);
        let err = v.pointer("/error/message").and_then(Value::as_str).map(str::to_string);
        match kind {
            "init" => match resume {
                Some(sid) => {
                    st.lock().unwrap().replaying = true;
                    request(proc, st, "load", "session/load", json!({"sessionId": sid, "cwd": cwd, "mcpServers": [], "_meta": session_meta()}));
                }
                None => new_session(proc, st, cwd),
            },
            "load" => {
                if err.is_some() {
                    // Разговор не нашёлся: начинаем новый, история передастся оболочкой.
                    st.lock().unwrap().replaying = false;
                    sink.send(AgentEvent::Notice("Antigravity не нашёл прошлый разговор, начат новый.".into()));
                    new_session(proc, st, cwd);
                } else if let Some(sid) = resume {
                    on_session_ready(proc, st, sink, sid, &res);
                }
            }
            "session" => match str_of(&res, "sessionId") {
                Some(sid) => on_session_ready(proc, st, sink, sid, &res),
                None => sink.send(AgentEvent::TurnDone { error: Some(err.unwrap_or_else(|| "Antigravity не открыл разговор".into())) }),
            },
            "prompt" => {
                let reason = str_of(&res, "stopReason").unwrap_or("");
                let error = err.or_else(|| (reason == "refusal").then(|| "Модель отказалась отвечать".to_string()));
                sink.send(AgentEvent::TurnDone { error });
            }
            "set" => {
                {
                    let mut s = st.lock().unwrap();
                    s.pending_settings = s.pending_settings.saturating_sub(1);
                }
                if let Some(e) = err {
                    sink.send(AgentEvent::Notice(format!("Antigravity: {e}")));
                }
                flush_queued(proc, st);
            }
            _ => {}
        }
        return;
    }

    let method = method.unwrap_or("");
    let params = v.get("params").cloned().unwrap_or(Value::Null);

    if let Some(rid) = id {
        if method == "session/request_permission" {
            let tc = params.get("toolCall").cloned().unwrap_or(Value::Null);
            let options: Vec<ApprovalOption> = params
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|o| {
                    let kind = match str_of(o, "kind").unwrap_or("") {
                        "allow_always" => OptKind::AllowAlways,
                        k if k.starts_with("reject") => OptKind::Deny,
                        _ => OptKind::Allow,
                    };
                    let label = match kind {
                        OptKind::Allow => "Разрешить".to_string(),
                        OptKind::AllowAlways => "Разрешать всегда".to_string(),
                        OptKind::Deny => "Отклонить".to_string(),
                    };
                    ApprovalOption { id: str_of(o, "optionId").unwrap_or("").into(), label, kind }
                })
                .collect();
            // Подстраховка для режима Bypass: если CLI всё-таки прислал запрос разрешения,
            // одобряем его сразу без участия пользователя.
            if st.lock().unwrap().mode == Mode::Bypass {
                if let Some(opt) = options.iter().find(|o| o.kind == OptKind::AllowAlways).or_else(|| options.iter().find(|o| o.kind == OptKind::Allow)) {
                    proc.send(&json!({"jsonrpc": "2.0", "id": rid, "result": {"outcome": {"outcome": "selected", "optionId": opt.id}}}));
                    return;
                }
            }
            let (title, detail) = approval_title_and_detail(&tc);
            sink.send(AgentEvent::Approval(ApprovalReq {
                id: rid.clone(),
                title,
                detail,
                options,
                raw: params.clone(),
            }));
        } else {
            proc.send(&json!({"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "not supported by my-agents"}}));
        }
        return;
    }

    if method != "session/update" || st.lock().unwrap().replaying {
        return;
    }
    let u = params.get("update").cloned().unwrap_or(Value::Null);
    match str_of(&u, "sessionUpdate").unwrap_or("") {
        "agent_message_chunk" => {
            let key = format!("agy-{}", st.lock().unwrap().turn);
            sink.send(AgentEvent::TextDelta { key, text: text_of(u.get("content").unwrap_or(&Value::Null)) });
        }
        "agent_thought_chunk" => {
            let t = text_of(u.get("content").unwrap_or(&Value::Null));
            if !t.is_empty() {
                sink.send(AgentEvent::ThinkingDelta(t));
            }
        }
        "plan" => {
            let items = plan_from(u.get("entries").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]));
            if !items.is_empty() {
                sink.send(AgentEvent::Plan(items));
            }
        }
        "available_commands_update" => {
            let cmds = parse_commands(&u);
            if !cmds.is_empty() {
                sink.send(AgentEvent::Commands(cmds));
            }
        }
        "tool_call" => {
            if let Some(items) = plan_from_steps_tool(&u) {
                sink.send(AgentEvent::Plan(items));
                return;
            }
            let raw_title = str_of(&u, "title").unwrap_or("Инструмент");
            let title = one_line_trim(raw_title, 90);
            let detail = u.get("rawInput").map(summarize).filter(|s| !s.is_empty() && s != "{}").unwrap_or_else(|| str_of(&u, "kind").unwrap_or("").to_string());
            let files = u.get("rawInput").map(files_in).unwrap_or_default();
            sink.send(AgentEvent::ToolStart { id: str_of(&u, "toolCallId").unwrap_or("").into(), title, detail, files });
            if let Some(s) = str_of(&u, "status") {
                if s == "completed" || s == "failed" {
                    sink.send(AgentEvent::ToolEnd { id: str_of(&u, "toolCallId").unwrap_or("").into(), ok: s == "completed", output: String::new() });
                }
            }
        }
        "tool_call_update" => {
            if let Some(items) = plan_from_steps_tool(&u) {
                sink.send(AgentEvent::Plan(items));
                return;
            }
            if let Some(s) = str_of(&u, "status") {
                if s == "completed" || s == "failed" {
                    sink.send(AgentEvent::ToolEnd {
                        id: str_of(&u, "toolCallId").unwrap_or("").into(),
                        ok: s == "completed",
                        output: u.get("content").map(text_of).unwrap_or_default(),
                    });
                }
            }
        }
        "usage_update" => {
            let used = u.get("used").and_then(Value::as_u64).unwrap_or(0);
            let size = u.get("size").and_then(Value::as_u64).unwrap_or(0);
            if size > 0 {
                sink.send(AgentEvent::Context { used, size });
            }
        }
        _ => {}
    }
}

/// agy ведёт план через обычный инструмент `update_steps` с аргументом `steps`:
/// это либо массив, либо JSON-строка с массивом `[{status, title}]`.
fn plan_from_steps_tool(u: &Value) -> Option<Vec<PlanItem>> {
    let title = str_of(u, "title").unwrap_or("");
    let input = u.get("rawInput")?;
    if !title.contains("update_steps") && input.get("steps").is_none() {
        return None;
    }
    let steps = input.get("steps")?;
    let parsed;
    let arr: &[Value] = match steps {
        Value::Array(a) => a,
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).ok()?;
            parsed.as_array()?
        }
        _ => return None,
    };
    let items = plan_from(arr);
    if items.is_empty() {
        None
    } else {
        Some(items)
    }
}

fn parse_commands(u: &Value) -> Vec<(String, String)> {
    u.get("availableCommands")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| Some((str_of(c, "name")?.trim_start_matches('/').to_string(), one_line(str_of(c, "description").unwrap_or(""), 160))))
        .collect()
}

/// «Gemini 4 Neon (High)» → модель «Gemini 4 Neon», уровень «high».
fn parse_models(res: &Value) -> (Vec<ModelInfo>, HashMap<(String, String), String>) {
    let mut order: Vec<String> = Vec::new();
    let mut by_base: HashMap<String, ModelInfo> = HashMap::new();
    let mut variants = HashMap::new();
    let current = res.pointer("/models/currentModelId").and_then(Value::as_str).unwrap_or("");
    for m in res.pointer("/models/availableModels").and_then(Value::as_array).into_iter().flatten() {
        let Some(mid) = str_of(m, "modelId") else { continue };
        let name = str_of(m, "name").unwrap_or(mid);
        const LEVELS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
        let (base_name, effort) = match (name.rfind(" ("), name.ends_with(')')) {
            (Some(i), true) => {
                let e = name[i + 2..name.len() - 1].to_lowercase();
                if LEVELS.contains(&e.as_str()) && mid.ends_with(&format!("-{e}")) {
                    (name[..i].to_string(), Some(e))
                } else {
                    (name.to_string(), None)
                }
            }
            _ => (name.to_string(), None),
        };
        let base_id = match &effort {
            Some(e) => mid.strip_suffix(&format!("-{e}")).unwrap_or(mid).to_string(),
            None => mid.to_string(),
        };
        let entry = by_base.entry(base_id.clone()).or_insert_with(|| {
            order.push(base_id.clone());
            ModelInfo { id: base_id.clone(), name: base_name.clone(), ..Default::default() }
        });
        if let Some(e) = effort {
            if !entry.efforts.contains(&e) {
                entry.efforts.push(e.clone());
            }
            if mid == current {
                entry.default_effort = Some(e.clone());
            }
            variants.insert((base_id.clone(), e), mid.to_string());
        }
    }
    let rank = |e: &str| ["none", "minimal", "low", "medium", "high", "xhigh", "max"].iter().position(|x| *x == e).unwrap_or(9);
    let mut out = Vec::new();
    for id in order {
        let mut m = by_base.remove(&id).unwrap();
        m.efforts.sort_by_key(|e| rank(e));
        if m.default_effort.is_none() {
            m.default_effort = m.efforts.iter().find(|e| *e == "high").cloned().or_else(|| m.efforts.last().cloned());
        }
        out.push(m);
    }
    (out, variants)
}

impl Agent for AgyAgent {
    fn prompt(&mut self, text: &str, files: &[std::path::PathBuf]) {
        prompt_now(&self.proc, &self.st, text, files);
    }

    fn answer(&mut self, req: &ApprovalReq, option_id: &str) {
        self.proc.send(&json!({"jsonrpc": "2.0", "id": req.id, "result": {"outcome": {"outcome": "selected", "optionId": option_id}}}));
    }

    fn answer_ask(&mut self, _req: &AskReq, _answers: Option<&[Vec<String>]>) {
        // В ACP у agy нет вопросов пользователю, кроме разрешений: сюда ничего не приходит.
    }

    fn interrupt(&mut self) {
        if let Some(sid) = self.st.lock().unwrap().session_id.clone() {
            self.proc.send(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}));
        }
    }

    fn set_model(&mut self, model: &str, effort: Option<&str>) -> bool {
        {
            let mut s = self.st.lock().unwrap();
            s.model = Some(model.to_string());
            s.effort = effort.map(str::to_string);
        }
        apply_settings(&self.proc, &self.st);
        true
    }

    fn kill(&mut self) {
        self.proc.kill();
    }
}

/// Окружение для коротких команд agy (`login`, `usage`, `mcp`, `plugin`): у них
/// нет флага --gemini-dir, поэтому для отдельного профиля подставляем HOME,
/// где ~/.gemini ведёт в папку профиля (только для этих команд, не для агента).
pub fn short_cmd_env(acc: &Account) -> Vec<(String, String)> {
    let mut env = acc.env();
    if let Some(h) = &acc.home {
        let fake = crate::config::data_dir().join("homes").join(&acc.id);
        let link = fake.join(".gemini");
        if std::fs::symlink_metadata(&link).is_err() {
            let _ = std::fs::create_dir_all(&fake);
            let _ = std::os::unix::fs::symlink(h, &link);
        }
        env.push(("HOME".into(), fake.to_string_lossy().into_owned()));
    }
    env
}

pub fn probe(acc: &Account, cmd: &Path, cwd: &Path, sink: &Sink) {
    // Вход и лимиты — родные команды agy. У них нет флага --gemini-dir, поэтому
    // для отдельного профиля подставляем HOME, где ~/.gemini ведёт в профиль.
    let env = short_cmd_env(acc);
    if let Some((ok, out, _)) = run(cmd, &["login".into(), "--status".into()], &env, cwd) {
        // «Signed in as name@gmail.com (Google OAuth).»
        let who = out.split_whitespace().find(|w| w.contains('@')).map(|w| w.trim_end_matches(['.', ',']).to_string());
        sink.send(AgentEvent::Status(AccountStatus { logged_in: Some(ok), who, plan: None }));
    }
    if let Some((true, out, _)) = run(cmd, &["usage".into(), "--json".into()], &env, cwd) {
        if let Ok(v) = serde_json::from_str::<Value>(out.trim()) {
            sink.send(AgentEvent::Limits(parse_usage(&v)));
        }
    }
    // Модели: открываем и сразу закрываем пустой разговор ACP.
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    let Ok(p) = Proc::spawn(cmd, &acp_args(acc, Mode::Ask), &acc.env(), cwd, move |v| {
        let _ = tx.send(v);
    }, |_| {}) else {
        return;
    };
    p.send(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": init_params()}));
    let mut deadline = Instant::now() + Duration::from_secs(30);
    let mut sid: Option<String> = None;
    while Instant::now() < deadline {
        let Ok(v) = rx.recv_timeout(Duration::from_millis(300)) else { continue };
        if v.pointer("/params/update/sessionUpdate").and_then(Value::as_str) == Some("available_commands_update") {
            let cmds = parse_commands(&v["params"]["update"]);
            if !cmds.is_empty() {
                sink.send(AgentEvent::Commands(cmds));
            }
            if sid.is_some() {
                break;
            }
        }
        match v.get("id").and_then(Value::as_u64) {
            Some(1) => p.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": cwd, "mcpServers": []}})),
            Some(2) => {
                let res = v.get("result").cloned().unwrap_or(Value::Null);
                let (catalog, _) = parse_models(&res);
                if !catalog.is_empty() {
                    sink.send(AgentEvent::Catalog(catalog));
                }
                if let Some(t) = res.pointer("/_meta/antigravity/tier/name").and_then(Value::as_str) {
                    sink.send(AgentEvent::Status(AccountStatus { logged_in: None, who: None, plan: Some(t.to_string()) }));
                }
                sid = str_of(&res, "sessionId").map(str::to_string);
                if sid.is_none() {
                    break;
                }
                // Список команд приходит уведомлением сразу после ответа: ждём его недолго.
                deadline = deadline.min(Instant::now() + Duration::from_secs(4));
            }
            _ => {}
        }
    }
    if let Some(sid) = sid {
        p.send(&json!({"jsonrpc": "2.0", "id": 3, "method": "session/close", "params": {"sessionId": sid}}));
        std::thread::sleep(Duration::from_millis(300));
    }
    p.kill();
}

fn one_line_trim(s: &str, max_chars: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max_chars {
        flat
    } else {
        format!("{}…", flat.chars().take(max_chars).collect::<String>())
    }
}

fn approval_title_and_detail(tc: &Value) -> (String, String) {
    let raw_title = str_of(tc, "title").unwrap_or("Действие").trim();
    let kind = str_of(tc, "kind").unwrap_or("");
    let raw_cmd = tc.get("rawInput").and_then(|v| str_of(v, "command").or_else(|| str_of(v, "cmd")));
    let detail = raw_cmd
        .map(str::to_string)
        .or_else(|| tc.get("rawInput").map(summarize))
        .unwrap_or_default();
    if raw_title.contains('\n') || raw_title.chars().count() > 80 {
        let short = if kind == "execute" || raw_cmd.is_some() {
            "Выполнить команду".to_string()
        } else {
            one_line_trim(raw_title, 72)
        };
        let full_detail = if raw_cmd.is_some() || detail.len() >= raw_title.len() {
            detail
        } else {
            raw_title.to_string()
        };
        (short, full_detail)
    } else {
        (raw_title.to_string(), detail)
    }
}

/// `agy usage --json`: группы моделей, у каждой недельный и 5-часовой лимит
/// с остатком (remaining_fraction), а не израсходованной долей.
fn parse_usage(v: &Value) -> Vec<Limit> {
    let mut out = Vec::new();
    for g in v.pointer("/command/data/groups").and_then(Value::as_array).into_iter().flatten() {
        let group = match str_of(g, "name").unwrap_or("") {
            n if n.starts_with("Gemini") => "Gemini".to_string(),
            n if n.contains("Claude") || n.contains("GPT") => "Claude и GPT".to_string(),
            n => n.to_string(),
        };
        for b in g.get("buckets").and_then(Value::as_array).into_iter().flatten() {
            let Some(rem) = b.get("remaining_fraction").and_then(Value::as_f64) else { continue };
            let window = match str_of(b, "window").unwrap_or("") {
                "5h" => "5 часов",
                "weekly" => "Неделя",
                "daily" => "Сутки",
                w => w,
            };
            let resets_at = str_of(b, "reset_time").and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.with_timezone(&chrono::Utc));
            out.push(Limit { label: format!("{group} · {window}"), used_pct: ((1.0 - rem) * 100.0).clamp(0.0, 100.0) as f32, resets_at });
        }
    }
    if out.is_empty() {
        out = find_limits(v);
    }
    out
}

pub fn login(acc: &Account, cmd: &Path, sink: Sink) -> Option<Proc> {
    let args = if acc.home.is_some() {
        let mut a = acp_args(acc, Mode::Ask);
        a.push("--login".into());
        a
    } else {
        vec!["login".into()]
    };
    text_login(cmd, args, acc.env(), sink)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acp_args_and_mode_id_match_native_antigravity_modes() {
        let acc = Account { id: "agy-1".into(), provider: Provider::Gemini, label: "Gemini".into(), home: None };
        let auto_args = acp_args(&acc, Mode::Auto);
        assert!(auto_args.contains(&"--sandbox".to_string()));
        assert!(!auto_args.contains(&"--dangerously-skip-permissions".to_string()));
        assert_eq!(mode_id(Mode::Auto), Some("auto"));

        let bypass_args = acp_args(&acc, Mode::Bypass);
        assert!(bypass_args.contains(&"--dangerously-skip-permissions".to_string()));
        assert_eq!(mode_id(Mode::Bypass), None);

        let ask_args = acp_args(&acc, Mode::Ask);
        assert_eq!(ask_args, vec!["acp"]);
        assert_eq!(mode_id(Mode::Ask), Some("default"));
    }

    #[test]
    fn parses_available_commands() {
        let u = json!({"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "goal", "description": "Run\nuntil done"}, {"name": "/plan"}]});
        assert_eq!(parse_commands(&u), vec![("goal".to_string(), "Run until done".to_string()), ("plan".to_string(), String::new())]);
    }

    #[test]
    fn groups_variants_by_effort() {
        let res = json!({"models": {"currentModelId": "gemini-4-neon-high", "availableModels": [
            {"modelId": "gemini-4-neon-high", "name": "Gemini 4 Neon (High)"},
            {"modelId": "gemini-4-neon-low", "name": "Gemini 4 Neon (Low)"},
            {"modelId": "gemini-4-neon-xhigh", "name": "Gemini 4 Neon (XHigh)"},
            {"modelId": "gemini-pro-orchestrator", "name": "Orchestrator (Carbon)"},
            {"modelId": "gemini-pro-orchestrator-neon", "name": "Orchestrator (Neon)"}
        ]}});
        let (m, v) = parse_models(&res);
        assert_eq!(m.len(), 3);
        assert_eq!(m[2].name, "Orchestrator (Neon)");
        assert!(m[1].efforts.is_empty());
        assert_eq!(m[0].id, "gemini-4-neon");
        assert_eq!(m[0].name, "Gemini 4 Neon");
        assert_eq!(m[0].efforts, vec!["low", "high", "xhigh"]);
        assert_eq!(m[0].default_effort.as_deref(), Some("high"));
        assert_eq!(v.get(&("gemini-4-neon".into(), "xhigh".into())).map(String::as_str), Some("gemini-4-neon-xhigh"));
        // «(Carbon)» — не уровень, а вариант модели; id не совпадает с суффиксом
        assert_eq!(m[1].id, "gemini-pro-orchestrator");
    }
}

#[cfg(test)]
mod usage_tests {
    use super::*;

    #[test]
    fn parses_agy_usage_groups() {
        let v = json!({"command": {"data": {"groups": [
            {"name": "Gemini Models", "buckets": [
                {"window": "weekly", "remaining_fraction": 0.5134939551353455, "reset_time": "2026-12-13T21:04:53Z"},
                {"window": "5h", "remaining_fraction": 1, "reset_time": "2026-12-13T01:07:53Z"}]},
            {"name": "Claude and GPT models", "buckets": [{"window": "weekly", "remaining_fraction": 1}]}
        ]}}});
        let l = parse_usage(&v);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].label, "Gemini · Неделя");
        assert!((l[0].used_pct - 48.65).abs() < 0.1);
        assert!(l[0].resets_at.is_some());
        assert_eq!(l[1].label, "Gemini · 5 часов");
        assert_eq!(l[1].used_pct, 0.0);
        assert_eq!(l[2].label, "Claude и GPT · Неделя");
    }
    #[test]
    fn update_steps_tool_becomes_plan() {
        // steps как JSON-строка (так приходит у agy) и как массив
        let a = json!({"title": "Run update_steps", "rawInput": {"steps": "[{\"status\":\"done\",\"title\":\"Один\"},{\"status\":\"in_progress\",\"title\":\"Два\"},{\"status\":\"pending\",\"title\":\"Три\"}]"}});
        let p = plan_from_steps_tool(&a).unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].status, PlanStatus::Done);
        assert_eq!(p[1].status, PlanStatus::InProgress);
        assert_eq!(p[2].text, "Три");
        let b = json!({"title": "x", "rawInput": {"steps": [{"status": "pending", "title": "А"}]}});
        assert_eq!(plan_from_steps_tool(&b).unwrap().len(), 1);
        assert!(plan_from_steps_tool(&json!({"title": "ls", "rawInput": {"command": "ls"}})).is_none());
    }
}
