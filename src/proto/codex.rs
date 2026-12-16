//! Codex через `codex app-server`: JSON-RPC по stdio (тот же протокол,
//! на котором работает расширение Codex для редакторов).

use super::proc::{open_url, Proc};
use super::*;
use crate::config::Account;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct St {
    next_id: u64,
    pending: HashMap<u64, &'static str>,
    thread_id: Option<String>,
    turn_id: Option<String>,
    streamed: HashSet<String>,
    model: Option<String>,
    effort: Option<String>,
    fast: bool,
    queued: Vec<(String, Vec<std::path::PathBuf>)>,
    /// Активные запросы `turn/steer`: id запроса → (msg_id, текст, файлы) для отката в очередь при ошибке.
    pending_steers: HashMap<u64, (String, String, Vec<std::path::PathBuf>)>,
    /// Навыки: имя → путь к SKILL.md (для `/имя` в сообщении).
    skills: HashMap<String, String>,
}

pub struct CodexAgent {
    proc: Proc,
    st: Arc<Mutex<St>>,
}

fn policy(m: Mode) -> (&'static str, &'static str, &'static str) {
    match m.normalize_for(Provider::Codex) {
        Mode::CodexWorkspace => ("on-request", "workspace-write", "user"),
        Mode::CodexApproveForMe => ("on-request", "workspace-write", "auto_review"),
        Mode::CodexFullAccess => ("on-request", "danger-full-access", "auto_review"),
        Mode::CodexReadOnly => ("on-request", "read-only", "user"),
        _ => ("on-request", "workspace-write", "user"),
    }
}

fn request(proc: &Proc, st: &Arc<Mutex<St>>, kind: &'static str, method: &str, params: Value) -> u64 {
    let id = {
        let mut s = st.lock().unwrap();
        s.next_id += 1;
        let n = s.next_id;
        s.pending.insert(n, kind);
        n
    };
    proc.send(&json!({"id": id, "method": method, "params": params}));
    id
}

fn init_params() -> Value {
    json!({"clientInfo": {"name": "my-agents", "title": "my-agents", "version": env!("CARGO_PKG_VERSION")}})
}

pub fn start(acc: &Account, cmd: &Path, opts: StartOpts, sink: Sink) -> Result<CodexAgent, String> {
    let st = Arc::new(Mutex::new(St { model: opts.model.clone(), effort: opts.effort.clone(), fast: opts.fast, ..Default::default() }));
    let proc_cell: Arc<Mutex<Option<Proc>>> = Arc::new(Mutex::new(None));
    let (cell_r, st_r, s_line, s_exit) = (proc_cell.clone(), st.clone(), sink.clone(), sink.clone());
    let cwd = opts.cwd.clone();
    let resume = opts.resume.clone();
    let mode = opts.mode;

    let mut env = acc.env();
    env.extend(opts.chat_env());
    let proc = Proc::spawn(
        cmd,
        &["app-server".to_string()],
        &env,
        &opts.cwd,
        move |v| {
            let Some(p) = cell_r.lock().unwrap().clone() else { return };
            handle_line(&v, &p, &st_r, &s_line, &cwd, resume.as_deref(), mode);
        },
        move |err| s_exit.send(AgentEvent::Exited(err)),
    )
    .map_err(|e| format!("Не удалось запустить Codex: {e}"))?;
    *proc_cell.lock().unwrap() = Some(proc.clone());
    request(&proc, &st, "init", "initialize", init_params());
    Ok(CodexAgent { proc, st })
}

fn thread_params(cwd: &Path, mode: Mode, model: Option<&str>) -> Value {
    let (approval, sandbox, reviewer) = policy(mode);
    let mut p = json!({
        "cwd": cwd,
        "approvalPolicy": approval,
        "sandbox": sandbox,
        "approvalsReviewer": reviewer,
        "developerInstructions": system_prompt(),
    });
    if let Some(m) = model {
        p["model"] = json!(m);
    }
    p
}

fn build_input(skills: &HashMap<String, String>, text: &str, files: &[std::path::PathBuf]) -> Vec<Value> {
    let mut input = vec![];
    for f in files.iter().filter(|f| is_image(&f.to_string_lossy())) {
        input.push(json!({"type": "localImage", "path": f}));
    }
    // «/навык» (в начале или в любом месте текста) → «$навык» и элементы skill, как в приложении Codex.
    let (text, matched_skills) = skill_call(text, skills);
    input.push(json!({"type": "text", "text": format!("{text}{}", files_note(files))}));
    for (name, path) in matched_skills {
        input.push(json!({"type": "skill", "name": name, "path": path}));
    }
    input
}

fn turn_start(proc: &Proc, st: &Arc<Mutex<St>>, text: &str, files: &[std::path::PathBuf]) {
    let (tid, model, effort, fast, input) = {
        let mut s = st.lock().unwrap();
        let Some(tid) = s.thread_id.clone() else {
            s.queued.push((text.to_string(), files.to_vec()));
            return;
        };
        (tid, s.model.clone(), s.effort.clone(), s.fast, build_input(&s.skills, text, files))
    };
    let mut params = json!({"threadId": tid, "input": input});
    if let Some(m) = model {
        params["model"] = json!(m);
    }
    if let Some(e) = effort {
        params["effort"] = json!(e);
    }
    if fast {
        params["serviceTier"] = json!("priority");
    }
    request(proc, st, "turn", "turn/start", params);
}

fn steer_params(tid: &str, turn_id: &str, input: Vec<Value>, msg_id: &str) -> Value {
    let mut params = json!({
        "threadId": tid,
        "expectedTurnId": turn_id,
        "input": input,
    });
    if !msg_id.is_empty() {
        params["clientUserMessageId"] = json!(msg_id);
    }
    params
}

#[allow(clippy::too_many_arguments)]
fn handle_line(v: &Value, proc: &Proc, st: &Arc<Mutex<St>>, sink: &Sink, cwd: &Path, resume: Option<&str>, mode: Mode) {
    let method = str_of(v, "method");
    let id = v.get("id");

    // Ответ на наш запрос.
    if method.is_none() {
        let Some(n) = id.and_then(Value::as_u64) else { return };
        let kind = st.lock().unwrap().pending.remove(&n).unwrap_or("");
        let res = v.get("result").cloned().unwrap_or(Value::Null);
        let err = v.pointer("/error/message").and_then(Value::as_str).map(str::to_string);
        match kind {
            "init" => {
                proc.send(&json!({"method": "initialized"}));
                request(proc, st, "models", "model/list", json!({}));
                request(proc, st, "limits", "account/rateLimits/read", Value::Null);
                request(proc, st, "skills", "skills/list", json!({"cwds": [cwd]}));
                let model = st.lock().unwrap().model.clone();
                match resume {
                    Some(tid) => {
                        let mut p = thread_params(cwd, mode, model.as_deref());
                        p["threadId"] = json!(tid);
                        request(proc, st, "thread", "thread/resume", p);
                    }
                    None => {
                        request(proc, st, "thread", "thread/start", thread_params(cwd, mode, model.as_deref()));
                    }
                }
            }
            "thread" => match res.pointer("/thread/id").and_then(Value::as_str) {
                Some(tid) => {
                    let queued = {
                        let mut s = st.lock().unwrap();
                        s.thread_id = Some(tid.to_string());
                        std::mem::take(&mut s.queued)
                    };
                    sink.send(AgentEvent::Started { native_id: tid.to_string(), model: str_of(&res, "model").map(str::to_string) });
                    for (q, f) in queued {
                        turn_start(proc, st, &q, &f);
                    }
                }
                None => {
                    sink.send(AgentEvent::TurnDone { error: Some(err.unwrap_or_else(|| "Codex не открыл разговор".into())) });
                }
            },
            "turn" => {
                if let Some(t) = res.pointer("/turn/id").and_then(Value::as_str) {
                    st.lock().unwrap().turn_id = Some(t.to_string());
                } else if let Some(e) = err {
                    sink.send(AgentEvent::TurnDone { error: Some(e) });
                }
            }
            "steer" => {
                let pending = st.lock().unwrap().pending_steers.remove(&n);
                if err.is_some() {
                    if let Some((msg_id, text, files)) = pending {
                        sink.send(AgentEvent::SteerFailed { id: msg_id, text, files });
                    }
                }
            }
            "models" => {
                let m = parse_models(&res);
                if !m.is_empty() {
                    sink.send(AgentEvent::Catalog(m));
                }
            }
            "limits" => {
                let l = find_limits(&res);
                if !l.is_empty() {
                    sink.send(AgentEvent::Limits(l));
                }
            }
            "skills" => {
                let (cmds, paths) = parse_skills(&res);
                st.lock().unwrap().skills = paths;
                if !cmds.is_empty() {
                    sink.send(AgentEvent::Commands(cmds));
                }
            }
            _ => {}
        }
        return;
    }

    let method = method.unwrap_or("");
    let params = v.get("params").cloned().unwrap_or(Value::Null);

    // Запрос от Codex к нам (у него есть id): разрешения.
    if let Some(rid) = id {
        let approval = |title: &str, detail: String, session_label: &str| ApprovalReq {
            id: rid.clone(),
            title: title.to_string(),
            detail,
            options: vec![
                ApprovalOption { id: "accept".into(), label: "Разрешить".into(), kind: OptKind::Allow },
                ApprovalOption { id: "acceptForSession".into(), label: session_label.into(), kind: OptKind::AllowAlways },
                ApprovalOption { id: "decline".into(), label: "Отклонить".into(), kind: OptKind::Deny },
            ],
            raw: params.clone(),
        };
        match method {
            "item/commandExecution/requestApproval" | "execCommandApproval" => {
                let mut d = str_of(&params, "command").map(str::to_string).unwrap_or_else(|| summarize(params.get("command").unwrap_or(&Value::Null)));
                if let Some(r) = str_of(&params, "reason") {
                    d = format!("{d}\n\n{r}");
                }
                sink.send(AgentEvent::Approval(approval("Команда", d, "Разрешать в этом чате")));
            }
            "item/fileChange/requestApproval" | "applyPatchApproval" => {
                let d = str_of(&params, "reason").or_else(|| str_of(&params, "grantRoot")).unwrap_or("Изменение файлов в рабочей папке").to_string();
                sink.send(AgentEvent::Approval(approval("Правка файлов", d, "Разрешать в этом чате")));
            }
            "item/permissions/requestApproval" => {
                let d = str_of(&params, "reason")
                    .map(str::to_string)
                    .unwrap_or_else(|| summarize(params.get("permissions").unwrap_or(&Value::Null)));
                let mut raw = params.clone();
                if let Some(obj) = raw.as_object_mut() {
                    obj.insert("__kind".into(), json!("permissions"));
                }
                sink.send(AgentEvent::Approval(ApprovalReq {
                    id: rid.clone(),
                    title: "Дополнительные права".into(),
                    detail: d,
                    options: vec![
                        ApprovalOption { id: "turn".into(), label: "Разрешить".into(), kind: OptKind::Allow },
                        ApprovalOption { id: "session".into(), label: "Разрешать в этом чате".into(), kind: OptKind::AllowAlways },
                        ApprovalOption { id: "decline".into(), label: "Отклонить".into(), kind: OptKind::Deny },
                    ],
                    raw,
                }));
            }
            "item/tool/requestUserInput" => {
                sink.send(AgentEvent::Ask(AskReq { id: rid.clone(), title: "Вопрос".into(), detail: String::new(), questions: input_questions(&params), raw: params.clone() }));
            }
            "mcpServer/elicitation/request" => {
                let server = str_of(&params, "serverName").unwrap_or("MCP");
                let mut detail = str_of(&params, "message").unwrap_or("").to_string();
                if let Some(u) = str_of(&params, "url") {
                    detail = format!("{detail}\n{u}");
                }
                sink.send(AgentEvent::Ask(AskReq { id: rid.clone(), title: server.to_string(), detail, questions: elicit_questions(&params), raw: params.clone() }));
            }
            _ => proc.send(&json!({"id": rid, "error": {"code": -32601, "message": "not supported by my-agents"}})),
        }
        return;
    }

    match method {
        "turn/started" => {
            if let Some(t) = params.pointer("/turn/id").and_then(Value::as_str) {
                st.lock().unwrap().turn_id = Some(t.to_string());
            }
        }
        "item/agentMessage/delta" => {
            let key = str_of(&params, "itemId").unwrap_or("").to_string();
            st.lock().unwrap().streamed.insert(key.clone());
            sink.send(AgentEvent::TextDelta { key, text: str_of(&params, "delta").unwrap_or("").into() });
        }
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
            let d = str_of(&params, "delta").unwrap_or("");
            if !d.is_empty() {
                sink.send(AgentEvent::ThinkingDelta(d.into()));
            }
        }
        "turn/plan/updated" => {
            let items = plan_from(params.get("plan").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]));
            if !items.is_empty() {
                sink.send(AgentEvent::Plan(items));
            }
        }
        "item/started" => {
            let item = params.get("item").cloned().unwrap_or(Value::Null);
            if let Some((title, detail)) = tool_of(&item) {
                let files = match str_of(&item, "type") {
                    Some("imageView") => str_of(&item, "path").map(|p| vec![p.to_string()]).unwrap_or_default(),
                    _ => vec![],
                };
                sink.send(AgentEvent::ToolStart { id: str_of(&item, "id").unwrap_or("").into(), title, detail, files });
            }
        }
        "item/completed" => {
            let item = params.get("item").cloned().unwrap_or(Value::Null);
            let iid = str_of(&item, "id").unwrap_or("").to_string();
            match str_of(&item, "type") {
                Some("agentMessage") => {
                    if !st.lock().unwrap().streamed.contains(&iid) {
                        sink.send(AgentEvent::TextFull { key: iid, text: str_of(&item, "text").unwrap_or("").into() });
                    }
                }
                // Предложенный план в режиме планирования — обычный текст markdown.
                Some("plan") => {
                    if let Some(t) = str_of(&item, "text").filter(|t| !t.trim().is_empty()) {
                        sink.send(AgentEvent::TextFull { key: iid, text: t.to_string() });
                    }
                }
                Some("commandExecution") => {
                    let ok = item.get("exitCode").and_then(Value::as_i64).map(|c| c == 0).unwrap_or(str_of(&item, "status") == Some("completed"));
                    sink.send(AgentEvent::ToolEnd { id: iid, ok, output: str_of(&item, "aggregatedOutput").unwrap_or("").into() });
                }
                Some(_) if tool_of(&item).is_some() => {
                    let ok = !matches!(str_of(&item, "status"), Some("failed") | Some("declined"));
                    let output = item.get("result").or(item.get("error")).map(text_of).unwrap_or_default();
                    sink.send(AgentEvent::ToolEnd { id: iid, ok, output });
                }
                _ => {}
            }
        }
        "turn/completed" => {
            let turn = params.get("turn").cloned().unwrap_or(Value::Null);
            let error = turn.pointer("/error/message").and_then(Value::as_str).map(str::to_string);
            st.lock().unwrap().turn_id = None;
            sink.send(AgentEvent::TurnDone { error });
            request(proc, st, "limits", "account/rateLimits/read", Value::Null);
        }
        "account/rateLimits/updated" => {
            let l = find_limits(&params);
            if !l.is_empty() {
                sink.send(AgentEvent::Limits(l));
            }
        }
        "thread/tokenUsage/updated" => {
            let u = params.get("tokenUsage").cloned().unwrap_or(Value::Null);
            let used = u.pointer("/last/inputTokens").and_then(Value::as_u64).unwrap_or(0);
            let size = u.get("modelContextWindow").and_then(Value::as_u64).unwrap_or(0);
            if used > 0 && size > 0 {
                sink.send(AgentEvent::Context { used, size });
            }
        }
        "error" => {
            if let Some(m) = params.pointer("/error/message").and_then(Value::as_str) {
                sink.send(AgentEvent::Notice(m.to_string()));
            }
        }
        _ => {}
    }
}

/// Как показать элемент Codex в чате, если это действие (команда, правка, инструмент).
fn tool_of(item: &Value) -> Option<(String, String)> {
    match str_of(item, "type")? {
        "commandExecution" => Some(("Команда".into(), one_line(str_of(item, "command").unwrap_or(""), 200))),
        "fileChange" => {
            let paths: Vec<String> = item.get("changes").and_then(Value::as_array).into_iter().flatten().filter_map(|c| str_of(c, "path").map(str::to_string)).collect();
            Some(("Правка файлов".into(), paths.join(", ")))
        }
        "mcpToolCall" => Some((format!("{}.{}", str_of(item, "server").unwrap_or("mcp"), str_of(item, "tool").unwrap_or("?")), summarize(item.get("arguments").unwrap_or(&Value::Null)))),
        "dynamicToolCall" => Some((str_of(item, "tool").unwrap_or("Инструмент").into(), summarize(item.get("arguments").unwrap_or(&Value::Null)))),
        "webSearch" => Some(("Поиск в сети".into(), str_of(item, "query").unwrap_or("").into())),
        "imageView" => Some(("Картинка".into(), str_of(item, "path").unwrap_or("").into())),
        _ => None,
    }
}

fn parse_models(res: &Value) -> Vec<ModelInfo> {
    res.get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| !m.get("hidden").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|m| {
            let id = str_of(m, "model").or_else(|| str_of(m, "id"))?.to_string();
            let efforts: Vec<String> = m
                .get("supportedReasoningEfforts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| str_of(e, "reasoningEffort").map(str::to_string))
                .collect();
            let fast = m.get("additionalSpeedTiers").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x.as_str() == Some("fast")));
            Some(ModelInfo {
                fast,
                name: str_of(m, "displayName").unwrap_or(&id).to_string(),
                description: str_of(m, "description").unwrap_or("").to_string(),
                default_effort: str_of(m, "defaultReasoningEffort").map(str::to_string),
                efforts,
                id,
            })
        })
        .collect()
}

/// Заменяет упоминания «/навык» (или «$навык») в начале или после пробела на «$навык»
/// и возвращает список всех найденных навыков `(имя, путь)` без дубликатов.
fn skill_call(text: &str, skills: &HashMap<String, String>) -> (String, Vec<(String, String)>) {
    if skills.is_empty() {
        return (text.to_string(), vec![]);
    }
    let mut out = String::with_capacity(text.len());
    let mut matched: Vec<(String, String)> = vec![];
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch.is_whitespace() {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() {
            let c = text[i..].chars().next().unwrap();
            if c.is_whitespace() {
                break;
            }
            i += c.len_utf8();
        }
        let tok = &text[start..i];
        if let Some(rest) = tok.strip_prefix('/').or_else(|| tok.strip_prefix('$')) {
            let clean = rest.trim_end_matches([',', '.', ';', ':', '!', '?', ')']);
            let suffix = &rest[clean.len()..];
            if let Some(path) = skills.get(clean) {
                out.push('$');
                out.push_str(clean);
                out.push_str(suffix);
                if !matched.iter().any(|(n, _)| n == clean) {
                    matched.push((clean.to_string(), path.clone()));
                }
                continue;
            }
        }
        out.push_str(tok);
    }
    (out, matched)
}

/// Ответ skills/list → (команды для подсказки, имя → путь).
fn parse_skills(res: &Value) -> (Vec<(String, String)>, HashMap<String, String>) {
    let mut cmds = vec![];
    let mut paths = HashMap::new();
    for e in res.get("data").and_then(Value::as_array).into_iter().flatten() {
        for s in e.get("skills").and_then(Value::as_array).into_iter().flatten() {
            if !s.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
                continue;
            }
            let (Some(name), Some(path)) = (str_of(s, "name"), str_of(s, "path")) else { continue };
            if paths.insert(name.to_string(), path.to_string()).is_none() {
                let d = s.pointer("/interface/shortDescription").and_then(Value::as_str).or_else(|| str_of(s, "shortDescription")).or_else(|| str_of(s, "description")).unwrap_or("");
                cmds.push((name.to_string(), one_line(d, 160)));
            }
        }
    }
    (cmds, paths)
}

/// item/tool/requestUserInput → вопросы.
fn input_questions(params: &Value) -> Vec<AskQuestion> {
    params
        .get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|q| {
            let options: Vec<(String, String)> = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| Some((str_of(o, "label")?.to_string(), str_of(o, "description").unwrap_or("").to_string())))
                .collect();
            AskQuestion {
                id: str_of(q, "id").unwrap_or("").to_string(),
                header: str_of(q, "header").unwrap_or("").to_string(),
                question: str_of(q, "question").unwrap_or("").to_string(),
                other: q.get("isOther").and_then(Value::as_bool).unwrap_or(false) || options.is_empty(),
                secret: q.get("isSecret").and_then(Value::as_bool).unwrap_or(false),
                multi: false,
                options,
            }
        })
        .collect()
}

fn input_answers(qs: &[AskQuestion], answers: &[Vec<String>]) -> Value {
    let mut map = serde_json::Map::new();
    for (q, a) in qs.iter().zip(answers) {
        map.insert(q.id.clone(), json!({"answers": a}));
    }
    json!({"answers": map})
}

/// Форма MCP (mcpServer/elicitation/request, режим form) → вопросы, по одному на поле.
fn elicit_questions(params: &Value) -> Vec<AskQuestion> {
    let Some(props) = params.pointer("/requestedSchema/properties").and_then(Value::as_object) else { return vec![] };
    if str_of(params, "mode") != Some("form") {
        return vec![];
    }
    let titled = |arr: &Value| -> Vec<(String, String)> {
        arr.as_array().into_iter().flatten().filter_map(|o| Some((str_of(o, "const")?.to_string(), str_of(o, "title").unwrap_or("").to_string()))).collect()
    };
    props
        .iter()
        .map(|(key, sch)| {
            let mut q = AskQuestion {
                id: key.clone(),
                header: str_of(sch, "title").unwrap_or(key).to_string(),
                question: str_of(sch, "description").or_else(|| str_of(sch, "title")).unwrap_or(key).to_string(),
                ..Default::default()
            };
            let enum_names: Vec<String> = sch.get("enumNames").and_then(Value::as_array).into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect();
            if let Some(e) = sch.get("enum").and_then(Value::as_array) {
                q.options = e.iter().enumerate().filter_map(|(i, v)| v.as_str().map(|v| (v.to_string(), enum_names.get(i).cloned().unwrap_or_default()))).collect();
            } else if let Some(o) = sch.get("oneOf") {
                q.options = titled(o);
            } else if str_of(sch, "type") == Some("array") {
                q.multi = true;
                if let Some(e) = sch.pointer("/items/enum").and_then(Value::as_array) {
                    q.options = e.iter().filter_map(|v| v.as_str().map(|v| (v.to_string(), String::new()))).collect();
                } else if let Some(o) = sch.pointer("/items/anyOf") {
                    q.options = titled(o);
                }
            } else if str_of(sch, "type") == Some("boolean") {
                q.options = vec![("Да".into(), String::new()), ("Нет".into(), String::new())];
            }
            q.other = q.options.is_empty();
            q
        })
        .collect()
}

fn elicit_content(params: &Value, qs: &[AskQuestion], answers: &[Vec<String>]) -> Value {
    let mut map = serde_json::Map::new();
    for (q, a) in qs.iter().zip(answers) {
        let sch = params.pointer(&format!("/requestedSchema/properties/{}", q.id.replace('~', "~0").replace('/', "~1"))).cloned().unwrap_or(Value::Null);
        let first = a.first().cloned().unwrap_or_default();
        let v = match str_of(&sch, "type") {
            Some("boolean") => json!(first == "Да"),
            Some("number") | Some("integer") => first.trim().parse::<f64>().map(|n| json!(n)).unwrap_or(json!(first)),
            Some("array") => json!(a),
            _ => json!(first),
        };
        map.insert(q.id.clone(), v);
    }
    Value::Object(map)
}

impl Agent for CodexAgent {
    fn prompt(&mut self, text: &str, files: &[std::path::PathBuf]) {
        turn_start(&self.proc, &self.st, text, files);
    }

    fn can_steer(&self) -> bool {
        let s = self.st.lock().unwrap();
        s.thread_id.is_some() && s.turn_id.is_some()
    }

    fn steer(&mut self, text: &str, files: &[std::path::PathBuf], msg_id: &str) -> bool {
        let (tid, turn_id, input) = {
            let s = self.st.lock().unwrap();
            let (Some(tid), Some(turn_id)) = (s.thread_id.clone(), s.turn_id.clone()) else {
                return false;
            };
            (tid, turn_id, build_input(&s.skills, text, files))
        };
        let params = steer_params(&tid, &turn_id, input, msg_id);
        let req_id = request(&self.proc, &self.st, "steer", "turn/steer", params);
        self.st.lock().unwrap().pending_steers.insert(req_id, (msg_id.to_string(), text.to_string(), files.to_vec()));
        true
    }

    fn answer(&mut self, req: &ApprovalReq, option_id: &str) {
        if str_of(&req.raw, "__kind") == Some("permissions") {
            let result = match option_id {
                "turn" | "session" => json!({
                    "permissions": req.raw.get("permissions").cloned().unwrap_or_else(|| json!({})),
                    "scope": option_id,
                }),
                _ => json!({"permissions": {}}),
            };
            self.proc.send(&json!({"id": req.id, "result": result}));
        } else {
            self.proc.send(&json!({"id": req.id, "result": {"decision": option_id}}));
        }
    }

    fn answer_ask(&mut self, req: &AskReq, answers: Option<&[Vec<String>]>) {
        let is_form = str_of(&req.raw, "serverName").is_some() || req.raw.get("requestedSchema").is_some();
        let msg = match (answers, is_form) {
            (Some(a), true) => json!({"id": req.id, "result": {"action": "accept", "content": elicit_content(&req.raw, &req.questions, a)}}),
            (None, true) => json!({"id": req.id, "result": {"action": "decline", "content": null}}),
            (Some(a), false) => json!({"id": req.id, "result": input_answers(&req.questions, a)}),
            (None, false) => json!({"id": req.id, "error": {"code": -32000, "message": "Пользователь отказался отвечать"}}),
        };
        self.proc.send(&msg);
    }

    fn interrupt(&mut self) {
        let (tid, turn) = {
            let s = self.st.lock().unwrap();
            (s.thread_id.clone(), s.turn_id.clone())
        };
        if let (Some(t), Some(u)) = (tid, turn) {
            request(&self.proc, &self.st, "interrupt", "turn/interrupt", json!({"threadId": t, "turnId": u}));
        }
    }

    fn set_model(&mut self, model: &str, effort: Option<&str>) -> bool {
        // Codex принимает модель и уровень в каждом turn/start.
        let mut s = self.st.lock().unwrap();
        s.model = Some(model.to_string());
        s.effort = effort.map(str::to_string);
        true
    }

    fn kill(&mut self) {
        self.proc.kill();
    }
}

/// Одноразовый app-server: отправляет запросы после initialize и ждёт ответы.
pub(crate) fn session(acc: &Account, cmd: &Path, cwd: &Path, after_init: Vec<(&'static str, Value)>, mut on: impl FnMut(&str, &Value, &Proc) -> bool + Send + 'static) -> Option<Proc> {
    let (tx, rx) = std::sync::mpsc::channel::<Value>();
    let p = Proc::spawn(cmd, &["app-server".to_string()], &acc.env(), cwd, move |v| {
        let _ = tx.send(v);
    }, |_| {})
    .ok()?;
    let p2 = p.clone();
    std::thread::spawn(move || {
        p2.send(&json!({"id": 1, "method": "initialize", "params": init_params()}));
        let deadline = Instant::now() + Duration::from_secs(600);
        let mut sent = false;
        while Instant::now() < deadline {
            let Ok(v) = rx.recv_timeout(Duration::from_millis(500)) else { continue };
            if v.get("id").and_then(Value::as_u64) == Some(1) && !sent {
                sent = true;
                p2.send(&json!({"method": "initialized"}));
                for (i, (method, params)) in after_init.iter().enumerate() {
                    p2.send(&json!({"id": 10 + i as u64, "method": method, "params": params}));
                }
                continue;
            }
            let key = match (v.get("id").and_then(Value::as_u64), str_of(&v, "method")) {
                (Some(n), None) if n >= 10 => after_init.get((n - 10) as usize).map(|x| x.0).unwrap_or(""),
                (_, Some(m)) => m,
                _ => "",
            };
            if on(key, &v, &p2) {
                break;
            }
        }
        p2.kill();
    });
    Some(p)
}

pub fn probe(acc: &Account, cmd: &Path, cwd: &Path, sink: &Sink) {
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let s = sink.clone();
    let mut left = 4;
    let reqs = vec![("account/read", json!({})), ("model/list", json!({})), ("account/rateLimits/read", Value::Null), ("skills/list", json!({"cwds": [cwd]}))];
    let Some(_p) = session(acc, cmd, cwd, reqs, move |key, v, _| {
        let res = v.get("result").cloned().unwrap_or(Value::Null);
        match key {
            "account/read" => {
                let acc = res.get("account").cloned().unwrap_or(Value::Null);
                let logged = !acc.is_null() || !res.get("requiresOpenaiAuth").and_then(Value::as_bool).unwrap_or(true);
                s.send(AgentEvent::Status(AccountStatus {
                    logged_in: Some(logged && v.get("error").is_none()),
                    who: str_of(&acc, "email").map(str::to_string),
                    plan: str_of(&acc, "planType").map(str::to_string),
                }));
            }
            "model/list" => {
                let m = parse_models(&res);
                if !m.is_empty() {
                    s.send(AgentEvent::Catalog(m));
                }
            }
            "account/rateLimits/read" => s.send(AgentEvent::Limits(find_limits(&res))),
            "skills/list" => {
                let (cmds, _) = parse_skills(&res);
                if !cmds.is_empty() {
                    s.send(AgentEvent::Commands(cmds));
                }
            }
            _ => return false,
        }
        left -= 1;
        if left == 0 {
            let _ = done_tx.send(());
            return true;
        }
        false
    }) else {
        return;
    };
    let _ = done_rx.recv_timeout(Duration::from_secs(30));
}

pub fn login(acc: &Account, cmd: &Path, sink: Sink) -> Option<Proc> {
    let cwd = crate::config::home();
    let s = sink.clone();
    let p = session(acc, cmd, &cwd, vec![("account/login/start", json!({"type": "chatgpt"}))], move |key, v, _| {
        match key {
            "account/login/start" => {
                if let Some(url) = v.pointer("/result/authUrl").and_then(Value::as_str) {
                    s.send(AgentEvent::LoginLine("Открываю страницу входа ChatGPT в браузере…".into()));
                    s.send(AgentEvent::LoginUrl(url.to_string()));
                    open_url(url);
                } else {
                    let e = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("не удалось начать вход");
                    s.send(AgentEvent::LoginLine(e.to_string()));
                    s.send(AgentEvent::LoginDone(false));
                    return true;
                }
                false
            }
            "account/login/completed" => {
                let ok = v.pointer("/params/success").and_then(Value::as_bool).unwrap_or(false);
                if let Some(e) = v.pointer("/params/error").and_then(Value::as_str) {
                    s.send(AgentEvent::LoginLine(e.to_string()));
                }
                s.send(AgentEvent::LoginDone(ok));
                true
            }
            _ => false,
        }
    });
    if p.is_none() {
        sink.send(AgentEvent::LoginDone(false));
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_policies_never_hard_reject_mcp() {
        assert_eq!(policy(Mode::CodexWorkspace), ("on-request", "workspace-write", "user"));
        assert_eq!(policy(Mode::CodexApproveForMe), ("on-request", "workspace-write", "auto_review"));
        assert_eq!(policy(Mode::CodexFullAccess), ("on-request", "danger-full-access", "auto_review"));
        assert_eq!(policy(Mode::CodexReadOnly), ("on-request", "read-only", "user"));
        // Старое значение Mode::Auto нормализуется в auto_review, а не в "never".
        assert_eq!(policy(Mode::Auto), ("on-request", "workspace-write", "auto_review"));
        let tp = thread_params(Path::new("/tmp"), Mode::CodexApproveForMe, Some("gpt-6-luna"));
        assert_eq!(tp["approvalPolicy"], "on-request");
        assert_eq!(tp["sandbox"], "workspace-write");
        assert_eq!(tp["approvalsReviewer"], "auto_review");
    }

    #[test]
    fn skills_and_forms() {
        let res = json!({"data": [{"cwd": "/x", "errors": [], "skills": [
            {"name": "imagegen", "path": "/s/imagegen/SKILL.md", "enabled": true, "description": "Gen images", "scope": "user"},
            {"name": "off", "path": "/s/off/SKILL.md", "enabled": false, "description": "x", "scope": "user"}]}]});
        let (cmds, paths) = parse_skills(&res);
        assert_eq!(cmds, vec![("imagegen".to_string(), "Gen images".to_string())]);
        let (t, sk) = skill_call("/imagegen нарисуй кота", &paths);
        assert_eq!(t, "$imagegen нарисуй кота");
        assert_eq!(sk, vec![("imagegen".into(), "/s/imagegen/SKILL.md".into())]);
        let (t2, sk2) = skill_call("загрузи мне его /imagegen.", &paths);
        assert_eq!(t2, "загрузи мне его $imagegen.");
        assert_eq!(sk2, vec![("imagegen".into(), "/s/imagegen/SKILL.md".into())]);
        assert!(skill_call("/unknown hi", &paths).1.is_empty());

        let params = json!({"serverName": "srv", "mode": "form", "message": "m", "requestedSchema": {"type": "object", "properties": {
            "ok": {"type": "boolean", "title": "Ок?"}, "n": {"type": "integer"}, "color": {"type": "string", "enum": ["r", "b"], "enumNames": ["Красный", "Синий"]}}}});
        let qs = elicit_questions(&params);
        assert_eq!(qs.len(), 3);
        let ok = qs.iter().find(|q| q.id == "ok").unwrap();
        assert_eq!(ok.options.len(), 2);
        let c = elicit_content(&params, &qs, &qs.iter().map(|q| match q.id.as_str() { "ok" => vec!["Да".to_string()], "n" => vec!["5".to_string()], _ => vec!["b".to_string()] }).collect::<Vec<_>>());
        assert_eq!(c["ok"], true);
        assert_eq!(c["n"], 5.0);
        assert_eq!(c["color"], "b");
        assert!(elicit_questions(&json!({"mode": "url", "message": "m", "url": "https://x"})).is_empty());

        let p = json!({"questions": [{"id": "q1", "header": "H", "question": "Q?", "options": [{"label": "A", "description": "a"}]}, {"id": "q2", "header": "H", "question": "Free", "isSecret": true}]});
        let qs = input_questions(&p);
        assert!(!qs[0].other && qs[1].other && qs[1].secret);
        let a = input_answers(&qs, &[vec!["A".into()], vec!["txt".into()]]);
        assert_eq!(a["answers"]["q2"]["answers"][0], "txt");
    }

    #[test]
    fn parses_model_list() {
        let res = json!({"data": [
            {"id": "gpt-6.1-sol", "model": "gpt-6.1-sol", "displayName": "GPT-6.1-Sol", "hidden": false, "defaultReasoningEffort": "low",
             "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "ultra"}]},
            {"id": "x", "model": "x", "displayName": "Hidden", "hidden": true}
        ]});
        let m = parse_models(&res);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].name, "GPT-6.1-Sol");
        assert_eq!(m[0].efforts, vec!["low", "ultra"]);
        assert_eq!(m[0].default_effort.as_deref(), Some("low"));
    }

    #[test]
    fn builds_steer_params() {
        let input = build_input(&HashMap::new(), "добавь тесты", &[std::path::PathBuf::from("/tmp/a.png")]);
        let p = steer_params("thr-1", "turn-2", input, "msg-3");
        assert_eq!(p["threadId"], "thr-1");
        assert_eq!(p["expectedTurnId"], "turn-2");
        assert_eq!(p["clientUserMessageId"], "msg-3");
        let arr = p["input"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["type"], "localImage");
        assert_eq!(arr[1]["type"], "text");
        assert_eq!(arr[1]["text"], "добавь тесты");
    }
}
