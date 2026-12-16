//! Claude Code в режиме `claude -p` с потоками stream-json.
//! Разрешения на инструменты приходят как control_request can_use_tool
//! (флаг `--permission-prompt-tool stdio`), лимиты — ответом на get_usage.

use super::proc::Proc;
use super::*;
use crate::config::Account;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct St {
    session_id: String,
    cur_msg: String,
    streamed: HashSet<String>,
    req_n: u64,
    /// Кто ждёт ответа на rewind_files.
    rewind: Option<std::sync::mpsc::Sender<Value>>,
    /// Список дел из TaskCreate/TaskUpdate (в новых CLI вместо TodoWrite).
    tasks: TaskList,
}

/// Список задач сессии. id выдаёт CLI в результате TaskCreate, поэтому
/// созданные задачи ждут своего tool_result.
#[derive(Default)]
struct TaskList {
    items: Vec<(String, PlanItem)>,
    creating: HashMap<String, String>,
}

impl TaskList {
    fn plan(&self) -> Option<Vec<PlanItem>> {
        (!self.items.is_empty()).then(|| self.items.iter().map(|(_, i)| i.clone()).collect())
    }

    /// tool_use: TaskCreate запоминаем до результата, TaskUpdate применяем сразу.
    fn on_use(&mut self, use_id: &str, name: &str, input: &Value) -> Option<Vec<PlanItem>> {
        match name {
            "TaskCreate" => {
                let subject = str_of(input, "subject").or_else(|| str_of(input, "title")).unwrap_or("").trim();
                if !subject.is_empty() {
                    self.creating.insert(use_id.to_string(), subject.to_string());
                }
                None
            }
            "TaskUpdate" => {
                let id = input.get("taskId").map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))?;
                let pos = self.items.iter().position(|(i, _)| *i == id)?;
                if let Some(st) = str_of(input, "status") {
                    if st == "deleted" {
                        self.items.remove(pos);
                        return self.plan();
                    }
                    self.items[pos].1.status = PlanStatus::parse(st);
                }
                if let Some(sub) = str_of(input, "subject").map(str::trim).filter(|x| !x.is_empty()) {
                    self.items[pos].1.text = sub.to_string();
                }
                self.plan()
            }
            _ => None,
        }
    }

    /// tool_result: из «Task #3 created…» берём id новой задачи.
    fn on_result(&mut self, use_id: &str, text: &str) -> Option<Vec<PlanItem>> {
        let subject = self.creating.remove(use_id)?;
        let id: String = text.split('#').nth(1)?.chars().take_while(|c| c.is_ascii_digit()).collect();
        if id.is_empty() {
            return None;
        }
        // Новый список после полностью выполненного прежнего.
        if !self.items.is_empty() && self.items.iter().all(|(_, i)| i.status == PlanStatus::Done) {
            self.items.clear();
        }
        self.items.push((id, PlanItem { text: subject, status: PlanStatus::Pending }));
        self.plan()
    }
}

fn is_task_tool(name: &str) -> bool {
    matches!(name, "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet")
}

pub struct ClaudeAgent {
    proc: Proc,
    st: Arc<Mutex<St>>,
}

fn mode_arg(m: Mode) -> &'static str {
    match m.normalize_for(Provider::Claude) {
        Mode::Ask => "default",
        Mode::Edits => "acceptEdits",
        Mode::Auto => "auto",
        Mode::Plan => "plan",
        Mode::Bypass => "bypassPermissions",
        _ => "default",
    }
}

fn base_args() -> Vec<String> {
    ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub fn start(acc: &Account, cmd: &Path, opts: StartOpts, sink: Sink) -> Result<ClaudeAgent, String> {
    let mut args = base_args();
    let session_id = match &opts.resume {
        Some(id) => {
            args.extend(["--resume".into(), id.clone()]);
            id.clone()
        }
        None => {
            let id = uuid::Uuid::new_v4().to_string();
            args.extend(["--session-id".into(), id.clone()]);
            id
        }
    };
    if let Some(m) = &opts.model {
        args.extend(["--model".into(), m.clone()]);
    }
    if let Some(e) = &opts.effort {
        args.extend(["--effort".into(), e.clone()]);
    }
    args.extend(["--permission-mode".into(), mode_arg(opts.mode).into()]);
    // Настройки одним объектом: краткое изложение размышлений (иначе Claude отдаёт
    // пустые блоки) и, при желании, Ultracode.
    let mut settings = json!({"showThinkingSummaries": true});
    if opts.ultracode {
        settings["ultracode"] = json!(true);
    }
    args.extend(["--settings".into(), settings.to_string()]);
    args.extend(["--append-system-prompt".into(), system_prompt()]);

    let st = Arc::new(Mutex::new(St { session_id: session_id.clone(), ..Default::default() }));
    let st_r = st.clone();
    let s_line = sink.clone();
    let s_exit = sink.clone();
    let proc_cell: Arc<Mutex<Option<Proc>>> = Arc::new(Mutex::new(None));
    let proc_for_reader = proc_cell.clone();

    // Снимки файлов перед каждым сообщением: на них держится откат файлов.
    let mut env = acc.env();
    env.extend(opts.chat_env());
    env.push(("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING".into(), "1".into()));
    // Без этого в режиме -p у CLI нет ни TodoWrite, ни TaskCreate/TaskUpdate.
    env.push(("CLAUDE_CODE_ENABLE_TODO_TOOLS".into(), "1".into()));
    let proc = Proc::spawn(
        cmd,
        &args,
        &env,
        &opts.cwd,
        move |v| {
            let reply = handle_line(&v, &st_r, &s_line);
            if let Some(r) = reply {
                if let Some(p) = proc_for_reader.lock().unwrap().as_ref() {
                    p.send(&r);
                }
            }
        },
        move |err| s_exit.send(AgentEvent::Exited(err)),
    )
    .map_err(|e| format!("Не удалось запустить Claude Code: {e}"))?;
    *proc_cell.lock().unwrap() = Some(proc.clone());

    proc.send(&json!({"type": "control_request", "request_id": "init", "request": {"subtype": "initialize", "hooks": null}}));
    sink.send(AgentEvent::Started { native_id: session_id, model: opts.model.clone() });
    Ok(ClaudeAgent { proc, st })
}

/// Разбирает строку от Claude Code. Возвращает ответ, если CLI ждёт его немедленно.
fn handle_line(v: &Value, st: &Arc<Mutex<St>>, sink: &Sink) -> Option<Value> {
    let ty = str_of(v, "type").unwrap_or("");
    // Сообщения сабагентов в чат не выводим.
    let sub = v.get("parent_tool_use_id").is_some_and(|p| !p.is_null());
    match ty {
        "system" if str_of(v, "subtype") == Some("init") => {
            if let Some(id) = str_of(v, "session_id") {
                st.lock().unwrap().session_id = id.to_string();
                sink.send(AgentEvent::Started { native_id: id.to_string(), model: str_of(v, "model").map(str::to_string) });
            }
        }
        "stream_event" if !sub => {
            let ev = v.get("event").cloned().unwrap_or(Value::Null);
            match str_of(&ev, "type") {
                Some("message_start") => {
                    if let Some(id) = ev.pointer("/message/id").and_then(Value::as_str) {
                        st.lock().unwrap().cur_msg = id.to_string();
                    }
                    // Заполненность контекста — сразу, не дожидаясь конца ответа.
                    if let Some(u) = ev.pointer("/message/usage") {
                        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                        let used = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
                        if used > 0 {
                            sink.send(AgentEvent::Context { used, size: 0 });
                        }
                    }
                }
                Some("content_block_delta") => {
                    let d = ev.get("delta").cloned().unwrap_or(Value::Null);
                    match str_of(&d, "type") {
                        Some("text_delta") => {
                            let key = {
                                let mut s = st.lock().unwrap();
                                let k = s.cur_msg.clone();
                                s.streamed.insert(k.clone());
                                k
                            };
                            sink.send(AgentEvent::TextDelta { key, text: str_of(&d, "text").unwrap_or("").to_string() });
                        }
                        // Claude шлёт и пустые thinking_delta (только счётчик токенов): их пропускаем.
                        Some("thinking_delta") => {
                            let t = str_of(&d, "thinking").unwrap_or("");
                            if !t.is_empty() {
                                sink.send(AgentEvent::ThinkingDelta(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        "assistant" if !sub => {
            let msg = v.get("message").cloned().unwrap_or(Value::Null);
            let id = str_of(&msg, "id").unwrap_or("").to_string();
            let streamed = st.lock().unwrap().streamed.contains(&id);
            for b in msg.get("content").and_then(Value::as_array).into_iter().flatten() {
                match str_of(b, "type") {
                    Some("text") if !streamed => sink.send(AgentEvent::TextFull { key: id.clone(), text: str_of(b, "text").unwrap_or("").into() }),
                    // Служебные инструменты Claude Desktop в чате не показываем.
                    Some("tool_use") if str_of(b, "name").is_some_and(|n| n.starts_with("mcp__ccd_")) => {}
                    // Список дел — чек-лист в сообщении; вопрос — карточка с кнопками.
                    Some("tool_use") if str_of(b, "name") == Some("TodoWrite") => {
                        let todos = b.pointer("/input/todos").and_then(Value::as_array).cloned().unwrap_or_default();
                        let items = plan_from(&todos);
                        if !items.is_empty() {
                            sink.send(AgentEvent::Plan(items));
                        }
                    }
                    Some("tool_use") if str_of(b, "name").is_some_and(is_task_tool) => {
                        let plan = st.lock().unwrap().tasks.on_use(str_of(b, "id").unwrap_or(""), str_of(b, "name").unwrap_or(""), b.get("input").unwrap_or(&Value::Null));
                        if let Some(items) = plan {
                            sink.send(AgentEvent::Plan(items));
                        }
                    }
                    Some("tool_use") if str_of(b, "name") == Some("AskUserQuestion") => {}
                    // План из режима планирования показываем текстом.
                    Some("tool_use") if str_of(b, "name") == Some("ExitPlanMode") => {
                        if let Some(plan) = b.pointer("/input/plan").and_then(Value::as_str).filter(|p| !p.trim().is_empty()) {
                            sink.send(AgentEvent::TextFull { key: str_of(b, "id").unwrap_or("plan").into(), text: plan.to_string() });
                        }
                    }
                    Some("tool_use") => sink.send(AgentEvent::ToolStart {
                        id: str_of(b, "id").unwrap_or("").into(),
                        title: str_of(b, "name").unwrap_or("Инструмент").into(),
                        detail: summarize(b.get("input").unwrap_or(&Value::Null)),
                        files: files_in(b.get("input").unwrap_or(&Value::Null)),
                    }),
                    _ => {}
                }
            }
        }
        "user" if !sub => {
            for b in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                if str_of(b, "type") == Some("tool_result") {
                    let use_id = str_of(b, "tool_use_id").unwrap_or("");
                    let ok = !b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    let created = if ok { st.lock().unwrap().tasks.on_result(use_id, &text_of(b.get("content").unwrap_or(&Value::Null))) } else { None };
                    if let Some(items) = created {
                        sink.send(AgentEvent::Plan(items));
                    }
                    sink.send(AgentEvent::ToolEnd {
                        id: str_of(b, "tool_use_id").unwrap_or("").into(),
                        ok: !b.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                        output: text_of(b.get("content").unwrap_or(&Value::Null)),
                    });
                }
            }
        }
        "result" => {
            let is_err = v.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            let error = is_err.then(|| str_of(v, "result").map(str::to_string).unwrap_or_else(|| str_of(v, "subtype").unwrap_or("ошибка").to_string()));
            if let Some(u) = v.get("usage") {
                let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                let used = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
                let size = v
                    .get("modelUsage")
                    .and_then(Value::as_object)
                    .and_then(|m| m.values().filter_map(|x| x.get("contextWindow").and_then(Value::as_u64)).max())
                    .unwrap_or(0);
                if used > 0 && size > 0 {
                    sink.send(AgentEvent::Context { used, size });
                }
            }
            sink.send(AgentEvent::TurnDone { error });
            // Свежие лимиты после каждого ответа.
            let mut s = st.lock().unwrap();
            s.req_n += 1;
            return Some(json!({"type": "control_request", "request_id": format!("usage-{}", s.req_n), "request": {"subtype": "get_usage"}}));
        }
        "rate_limit_event" => {
            let l = find_limits(v);
            if !l.is_empty() {
                sink.send(AgentEvent::Limits(l));
            }
        }
        "control_request" => {
            let rid = v.get("request_id").cloned().unwrap_or(Value::Null);
            let req = v.get("request").cloned().unwrap_or(Value::Null);
            if str_of(&req, "subtype") == Some("can_use_tool") {
                let tool = str_of(&req, "tool_name").unwrap_or("инструмент").to_string();
                if tool == "AskUserQuestion" {
                    sink.send(AgentEvent::Ask(AskReq {
                        id: rid,
                        title: "Вопрос".into(),
                        detail: String::new(),
                        questions: parse_questions(req.get("input").unwrap_or(&Value::Null)),
                        raw: req,
                    }));
                    return None;
                }
                if tool == "ExitPlanMode" {
                    sink.send(AgentEvent::Approval(ApprovalReq {
                        id: rid,
                        title: "Начать выполнение плана".into(),
                        detail: "План выше. Одобрить и перейти к работе?".into(),
                        options: vec![
                            ApprovalOption { id: "allow".into(), label: "Одобрить план".into(), kind: OptKind::Allow },
                            ApprovalOption { id: "deny".into(), label: "Доработать".into(), kind: OptKind::Deny },
                        ],
                        raw: req,
                    }));
                    return None;
                }
                let mut options = vec![ApprovalOption { id: "allow".into(), label: "Разрешить".into(), kind: OptKind::Allow }];
                if req.get("permission_suggestions").is_some_and(|p| p.as_array().is_some_and(|a| !a.is_empty())) {
                    options.push(ApprovalOption { id: "always".into(), label: "Разрешать всегда".into(), kind: OptKind::AllowAlways });
                }
                options.push(ApprovalOption { id: "deny".into(), label: "Отклонить".into(), kind: OptKind::Deny });
                sink.send(AgentEvent::Approval(ApprovalReq {
                    id: rid,
                    title: tool,
                    detail: approval_detail(req.get("input").unwrap_or(&Value::Null)),
                    options,
                    raw: req,
                }));
            } else {
                // Хуки и прочие запросы оболочке не нужны: отвечаем, чтобы CLI не ждал.
                return Some(json!({"type": "control_response", "response": {"subtype": "error", "request_id": rid, "error": "not supported by my-agents"}}));
            }
        }
        "control_response" => {
            let r = v.get("response").cloned().unwrap_or(Value::Null);
            let rid = str_of(&r, "request_id").unwrap_or("");
            let body = r.get("response").cloned().unwrap_or(Value::Null);
            if rid == "init" {
                let models = parse_models(&body);
                if !models.is_empty() {
                    sink.send(AgentEvent::Catalog(models));
                }
                let cmds = parse_commands(&body);
                if !cmds.is_empty() {
                    sink.send(AgentEvent::Commands(cmds));
                }
            } else if rid == "rewind" {
                if let Some(tx) = st.lock().unwrap().rewind.take() {
                    let _ = tx.send(r.clone());
                }
            } else if rid.starts_with("usage") {
                let l = body.get("rate_limits").map(find_limits).unwrap_or_default();
                if !l.is_empty() {
                    sink.send(AgentEvent::Limits(l));
                }
            }
        }
        _ => {}
    }
    None
}

/// Входные данные AskUserQuestion с ответами: {текст вопроса: выбранное}.
fn ask_input(input: &Value, qs: &[AskQuestion], answers: &[Vec<String>]) -> Value {
    let mut map = serde_json::Map::new();
    for (q, a) in qs.iter().zip(answers) {
        map.insert(q.question.clone(), json!(a.join(", ")));
    }
    let mut out = input.clone();
    out["answers"] = Value::Object(map);
    out
}

/// Для команд показываем команду целиком, для правок — путь.
fn approval_detail(input: &Value) -> String {
    if let Some(c) = str_of(input, "command") {
        return c.to_string();
    }
    if let Some(p) = str_of(input, "file_path").or_else(|| str_of(input, "path")) {
        return p.to_string();
    }
    let s = serde_json::to_string_pretty(input).unwrap_or_default();
    s.chars().take(1500).collect()
}

/// Навыки и команды из ответа на initialize: (имя, описание).
fn parse_commands(init: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for c in init.get("commands").and_then(Value::as_array).into_iter().flatten() {
        let Some(name) = str_of(c, "name").filter(|n| !n.is_empty() && useful_command(n)) else { continue };
        if out.iter().any(|(n, _)| n == name) {
            continue;
        }
        let mut d = one_line(str_of(c, "description").unwrap_or(""), 160);
        if let Some(h) = str_of(c, "argumentHint").filter(|h| !h.is_empty()) {
            d = format!("{h} · {d}");
        }
        out.push((name.to_string(), d));
    }
    out
}

/// Вопросы инструмента AskUserQuestion.
fn parse_questions(input: &Value) -> Vec<AskQuestion> {
    input
        .get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let question = str_of(q, "question")?.to_string();
            Some(AskQuestion {
                id: question.clone(),
                header: str_of(q, "header").unwrap_or("").to_string(),
                options: q
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|o| Some((str_of(o, "label")?.to_string(), str_of(o, "description").unwrap_or("").to_string())))
                    .collect(),
                multi: q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
                other: true,
                secret: false,
                question,
            })
        })
        .collect()
}

fn parse_models(init: &Value) -> Vec<ModelInfo> {
    init.get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = str_of(m, "value")?.to_string();
            let efforts: Vec<String> = m.get("supportedEffortLevels").and_then(Value::as_array).into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect();
            let resolved = str_of(m, "resolvedModel").unwrap_or("");
            let mut name = str_of(m, "displayName").unwrap_or(&id).to_string();
            if id == "default" {
                name = format!("По умолчанию ({})", pretty_model(resolved));
            } else if !resolved.is_empty() && !name.chars().any(|c| c.is_ascii_digit()) {
                name = pretty_model(resolved);
            }
            Some(ModelInfo {
                fast: false,
                default_effort: efforts.iter().find(|e| *e == "high").cloned().or_else(|| efforts.first().cloned()),
                efforts,
                description: str_of(m, "description").unwrap_or("").to_string(),
                id,
                name,
            })
        })
        .collect()
}

/// claude-opus-5-5 → Opus 5.5
pub fn pretty_model(id: &str) -> String {
    let core = id.trim_start_matches("claude-");
    let mut parts = core.split('-');
    let Some(fam) = parts.next() else { return id.to_string() };
    let ver: Vec<&str> = parts.take_while(|p| p.chars().all(|c| c.is_ascii_digit()) && p.len() <= 2).collect();
    let fam = fam[..1].to_uppercase() + &fam[1..];
    if ver.is_empty() {
        fam
    } else {
        format!("{fam} {}", ver.join("."))
    }
}

impl Agent for ClaudeAgent {
    fn prompt(&mut self, text: &str, files: &[std::path::PathBuf]) {
        self.prompt_as(text, files, "");
    }

    fn prompt_as(&mut self, text: &str, files: &[std::path::PathBuf], msg_id: &str) {
        let sid = self.st.lock().unwrap().session_id.clone();
        let mut content = vec![];
        for f in files.iter().filter(|f| is_image(&f.to_string_lossy())) {
            if let Ok(b) = std::fs::read(f) {
                content.push(json!({"type": "image", "source": {"type": "base64", "media_type": mime_of(f), "data": base64(&b)}}));
            }
        }
        content.push(json!({"type": "text", "text": format!("{text}{}", files_note(files))}));
        let mut msg = json!({
            "type": "user",
            "message": {"role": "user", "content": content},
            "parent_tool_use_id": null,
            "session_id": sid,
        });
        if !msg_id.is_empty() {
            msg["uuid"] = json!(msg_id);
        }
        self.proc.send(&msg);
    }

    fn rewind_files(&mut self, msg_id: &str) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.st.lock().unwrap().rewind = Some(tx);
        self.proc.send(&json!({"type": "control_request", "request_id": "rewind", "request": {"subtype": "rewind_files", "user_message_id": msg_id}}));
        let r = rx.recv_timeout(Duration::from_secs(30)).map_err(|_| "Claude Code не ответил на откат файлов".to_string())?;
        rewind_result(&r)
    }

    fn answer(&mut self, req: &ApprovalReq, option_id: &str) {
        let input = req.raw.get("input").cloned().unwrap_or(json!({}));
        let response = match option_id {
            "allow" => json!({"behavior": "allow", "updatedInput": input}),
            "always" => json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": req.raw.get("permission_suggestions").cloned().unwrap_or(json!([]))}),
            _ => json!({"behavior": "deny", "message": "Пользователь отклонил это действие."}),
        };
        self.proc.send(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": req.id, "response": response}}));
    }

    fn answer_ask(&mut self, req: &AskReq, answers: Option<&[Vec<String>]>) {
        let response = match answers {
            Some(a) => {
                let input = req.raw.get("input").cloned().unwrap_or(json!({}));
                json!({"behavior": "allow", "updatedInput": ask_input(&input, &req.questions, a)})
            }
            None => json!({"behavior": "deny", "message": "Пользователь не выбрал вариант: он отказался или ответил отдельным сообщением в чате. Учти его следующее сообщение."}),
        };
        self.proc.send(&json!({"type": "control_response", "response": {"subtype": "success", "request_id": req.id, "response": response}}));
    }

    fn interrupt(&mut self) {
        let n = {
            let mut s = self.st.lock().unwrap();
            s.req_n += 1;
            s.req_n
        };
        self.proc.send(&json!({"type": "control_request", "request_id": format!("int-{n}"), "request": {"subtype": "interrupt"}}));
    }

    fn set_model(&mut self, _model: &str, _effort: Option<&str>) -> bool {
        // Уровень рассуждения задаётся флагом при запуске: перезапускаем с --resume.
        false
    }

    fn kill(&mut self) {
        self.proc.kill();
    }
}

/// Итог rewind_files: `canRewind` или текст ошибки из ответа CLI.
fn rewind_result(r: &Value) -> Result<(), String> {
    if str_of(r, "subtype") == Some("error") {
        return Err(str_of(r, "error").unwrap_or("ошибка").to_string());
    }
    let body = r.get("response").cloned().unwrap_or(Value::Null);
    if body.get("canRewind").and_then(Value::as_bool) == Some(false) {
        return Err(str_of(&body, "error").unwrap_or("для этого сообщения нет снимка файлов").to_string());
    }
    Ok(())
}

/// Список моделей, вход и лимиты без запуска разговора.
pub fn probe(acc: &Account, cmd: &Path, cwd: &Path, sink: &Sink) {
    // Статус входа: родная команда.
    if let Some((_, out, _)) = super::proc::run(cmd, &["auth".into(), "status".into(), "--json".into()], &acc.env(), cwd) {
        if let Ok(v) = serde_json::from_str::<Value>(out.trim()) {
            let logged = v.get("loggedIn").and_then(Value::as_bool);
            let who = str_of(&v, "email").map(str::to_string);
            let plan = str_of(&v, "subscriptionType").or_else(|| str_of(&v, "authMethod")).filter(|p| *p != "none").map(str::to_string);
            sink.send(AgentEvent::Status(AccountStatus { logged_in: logged, who, plan }));
        }
    }
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    let Ok(p) = Proc::spawn(cmd, &base_args(), &acc.env(), cwd, move |v| {
        if str_of(&v, "type") == Some("control_response") {
            let _ = tx.send(v);
        }
    }, |_| {}) else {
        return;
    };
    p.send(&json!({"type": "control_request", "request_id": "init", "request": {"subtype": "initialize", "hooks": null}}));
    p.send(&json!({"type": "control_request", "request_id": "usage", "request": {"subtype": "get_usage"}}));
    let deadline = Instant::now() + Duration::from_secs(25);
    let mut got = 0;
    while got < 2 && Instant::now() < deadline {
        let Ok(v) = rx.recv_timeout(Duration::from_millis(500)) else { continue };
        got += 1;
        let r = v.get("response").cloned().unwrap_or(Value::Null);
        let body = r.get("response").cloned().unwrap_or(Value::Null);
        match str_of(&r, "request_id") {
            Some("init") => {
                let models = parse_models(&body);
                if !models.is_empty() {
                    sink.send(AgentEvent::Catalog(models));
                }
                let cmds = parse_commands(&body);
                if !cmds.is_empty() {
                    sink.send(AgentEvent::Commands(cmds));
                }
            }
            Some("usage") => {
                let l = body.get("rate_limits").map(find_limits).unwrap_or_default();
                sink.send(AgentEvent::Limits(l));
                if let Some(plan) = str_of(&body, "subscription_type") {
                    sink.send(AgentEvent::Status(AccountStatus { logged_in: Some(true), who: None, plan: Some(plan.into()) }));
                }
            }
            _ => {}
        }
    }
    p.kill();
}

pub fn login(acc: &Account, cmd: &Path, sink: Sink) -> Option<Proc> {
    text_login(cmd, vec!["auth".into(), "login".into(), "--claudeai".into()], acc.env(), sink)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_and_commands() {
        let input = json!({"questions": [{"question": "Какой цвет?", "header": "Цвет", "multiSelect": false, "options": [{"label": "Красный", "description": "r"}, {"label": "Синий"}]}]});
        let qs = parse_questions(&input);
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0].options.len(), 2);
        assert!(qs[0].other && !qs[0].multi);
        let out = ask_input(&input, &qs, &[vec!["Красный".into(), "Синий".into()]]);
        assert_eq!(out["answers"]["Какой цвет?"], "Красный, Синий");
        assert!(out["questions"].is_array());
        let init = json!({"commands": [
            {"name": "telegram", "description": "Работа с Telegram", "argumentHint": ""},
            {"name": "heapdump", "description": "x"},
            {"name": "loop", "description": "Run", "argumentHint": "[interval] [prompt]"},
            {"name": "telegram", "description": "dup"}]});
        let c = parse_commands(&init);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], ("telegram".to_string(), "Работа с Telegram".to_string()));
        assert!(c[1].1.starts_with("[interval] [prompt] · "));
    }

    #[test]
    fn rewind_responses() {
        assert!(rewind_result(&json!({"subtype": "success", "request_id": "rewind", "response": {"canRewind": true, "skippedLinks": 0}})).is_ok());
        let e = rewind_result(&json!({"subtype": "success", "response": {"canRewind": false, "error": "No file checkpoint found for this message."}})).unwrap_err();
        assert!(e.contains("checkpoint"));
        assert!(rewind_result(&json!({"subtype": "error", "error": "boom"})).is_err());
    }

    #[test]
    fn pretty_names() {
        assert_eq!(pretty_model("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(pretty_model("claude-fable-5-2"), "Fable 5.2");
        assert_eq!(pretty_model("claude-haiku-5-5"), "Haiku 5.5");
    }

    #[test]
    fn parses_init_models() {
        let init = json!({"models": [
            {"value": "default", "resolvedModel": "claude-opus-5-5", "displayName": "Default (recommended)", "supportedEffortLevels": ["low","medium","high","xhigh","max"]},
            {"value": "sonnet", "resolvedModel": "claude-sonnet-5-5", "displayName": "Sonnet", "supportedEffortLevels": ["low","high"]}
        ]});
        let m = parse_models(&init);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].name, "По умолчанию (Opus 5.5)");
        assert_eq!(m[1].name, "Sonnet 5.5");
        assert_eq!(m[1].efforts, vec!["low", "high"]);
        assert_eq!(m[1].default_effort.as_deref(), Some("high"));
    }

    #[test]
    fn task_tools_build_plan() {
        let mut t = TaskList::default();
        for (u, n) in [("u1", "Шаг один"), ("u2", "Шаг два")] {
            assert!(t.on_use(u, "TaskCreate", &json!({"subject": n, "description": "x"})).is_none());
        }
        // Результат без запомненного create игнорируется.
        assert!(t.on_result("zzz", "Task #9 created successfully: x").is_none());
        assert_eq!(t.on_result("u1", "Task #1 created successfully: Шаг один").unwrap().len(), 1);
        let p = t.on_result("u2", "Task #2 created successfully: Шаг два").unwrap();
        assert_eq!(p.len(), 2);
        let p = t.on_use("u3", "TaskUpdate", &json!({"taskId": "1", "status": "in_progress"})).unwrap();
        assert_eq!(p[0].status, PlanStatus::InProgress);
        let p = t.on_use("u4", "TaskUpdate", &json!({"taskId": "1", "status": "completed"})).unwrap();
        assert_eq!(p[0].status, PlanStatus::Done);
        // Неизвестный id не ломает список.
        assert!(t.on_use("u5", "TaskUpdate", &json!({"taskId": "42", "status": "completed"})).is_none());
        // Удаление.
        let p = t.on_use("u6", "TaskUpdate", &json!({"taskId": "2", "status": "deleted"})).unwrap();
        assert_eq!(p.len(), 1);
        // Все выполнены — новая задача начинает новый список.
        t.on_use("u7", "TaskCreate", &json!({"subject": "Новая"}));
        let p = t.on_result("u7", "Task #3 created successfully: Новая").unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].text, "Новая");
    }
}
