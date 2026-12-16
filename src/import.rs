//! Импорт разговоров Claude Code (в том числе из Claude Desktop) в чаты оболочки.
//! Переписка переносится в наш формат, а id разговора сохраняется, чтобы Claude
//! мог продолжить его родным `--resume`.

use crate::config::Provider;
use crate::proto::{summarize, text_of};
use crate::store::{Msg, Part, Segment, Session, ToolStatus};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ClaudeSession {
    pub id: String,
    pub path: PathBuf,
    pub title: String,
    pub modified: DateTime<Utc>,
    pub size: u64,
    /// Аккаунт оболочки, в чьём профиле лежит разговор.
    pub account: String,
}

/// Имя папки проекта Claude Code: все символы, кроме букв и цифр, заменяются на «-».
pub fn project_slug(folder: &Path) -> String {
    folder.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Названия сессий, которые дал им Claude Desktop (cliSessionId → title).
fn desktop_titles() -> HashMap<String, String> {
    let mut out = HashMap::new();
    let base = crate::config::home().join(".config/Claude/claude-code-sessions");
    let mut stack = vec![base];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "json") {
                if let Ok(v) = fs::read(&p).map(|b| serde_json::from_slice::<Value>(&b).unwrap_or(Value::Null)) {
                    if let (Some(id), Some(t)) = (v.get("cliSessionId").and_then(Value::as_str), v.get("title").and_then(Value::as_str)) {
                        out.insert(id.to_string(), t.to_string());
                    }
                }
            }
        }
    }
    out
}

/// Первое сообщение пользователя — запасное название.
fn first_prompt(path: &Path) -> Option<String> {
    let f = fs::File::open(path).ok()?;
    for line in BufReader::new(f).lines().map_while(Result::ok).take(400) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v.get("type").and_then(Value::as_str) != Some("user") || v.get("isMeta").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let t = match v.pointer("/message/content") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(a)) => a.iter().filter(|b| b.get("type").and_then(Value::as_str) == Some("text")).filter_map(|b| b.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join(" "),
            _ => continue,
        };
        let t = t.trim();
        if !t.is_empty() && !t.starts_with('<') {
            return Some(t.chars().take(70).collect());
        }
    }
    None
}

/// Разговоры Claude Code в этой папке (из профиля `claude_dir`), новые сверху.
pub fn list_claude_sessions(folder: &Path, claude_dir: &Path) -> Vec<ClaudeSession> {
    let dir = claude_dir.join("projects").join(project_slug(folder));
    let Ok(rd) = fs::read_dir(&dir) else { return vec![] };
    let titles = desktop_titles();
    let mut v: Vec<ClaudeSession> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let path = e.path();
            let id = path.file_stem()?.to_string_lossy().into_owned();
            let meta = e.metadata().ok()?;
            let title = titles.get(&id).cloned().or_else(|| first_prompt(&path)).unwrap_or_else(|| "Без названия".into());
            Some(ClaudeSession { id, title, modified: meta.modified().ok().map(DateTime::<Utc>::from).unwrap_or_else(Utc::now), size: meta.len(), path, account: String::new() })
        })
        .collect();
    v.sort_by_key(|s| std::cmp::Reverse(s.modified));
    v
}

fn pretty_model(m: &str) -> String {
    crate::proto::claude::pretty_model(m)
}

/// Перенести разговор Claude Code в новый чат оболочки.
pub fn import_claude(folder: &Path, src: &ClaudeSession, account: &str) -> std::io::Result<Session> {
    let mut s = Session::new(folder, account, Provider::Claude, None, None, Default::default());
    s.title = src.title.clone();
    s.imported_from = Some(src.id.clone());
    let f = fs::File::open(&src.path)?;
    let mut first_at: Option<DateTime<Utc>> = None;
    // Последний ответ ассистента, в который складываем части до следующего сообщения пользователя.
    let mut cur: Option<usize> = None;
    let mut tool_pos: HashMap<String, (usize, usize)> = HashMap::new();
    // Последняя модель разговора (полный id, например claude-opus-5-5).
    let mut last_model: Option<String> = None;
    let mut img_seq = 0usize;

    for line in BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) || v.get("isMeta").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let at = v.get("timestamp").and_then(Value::as_str).and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|d| d.with_timezone(&Utc)).unwrap_or_else(Utc::now);
        match v.get("type").and_then(Value::as_str) {
            Some("user") => {
                if v.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
                    s.messages.push(Msg::Notice { text: "Здесь Claude сжал контекст разговора".into(), at });
                    cur = None;
                    continue;
                }
                let content = v.pointer("/message/content").cloned().unwrap_or(Value::Null);
                let mut texts = vec![];
                let mut files = vec![];
                match &content {
                    Value::String(t) => texts.push(t.clone()),
                    Value::Array(blocks) => {
                        for b in blocks {
                            match b.get("type").and_then(Value::as_str) {
                                Some("text") => texts.push(b.get("text").and_then(Value::as_str).unwrap_or("").to_string()),
                                Some("image") => {
                                    if let Some(src_obj) = b.get("source") {
                                        if src_obj.get("type").and_then(Value::as_str) == Some("base64") {
                                            if let Some(b64) = src_obj.get("data").and_then(Value::as_str) {
                                                if let Some(bytes) = decode_base64(b64) {
                                                    let ext = match src_obj.get("media_type").and_then(Value::as_str).unwrap_or("") {
                                                        "image/jpeg" | "image/jpg" => "jpg",
                                                        "image/webp" => "webp",
                                                        "image/gif" => "gif",
                                                        _ => "png",
                                                    };
                                                    img_seq += 1;
                                                    let dir = s.dir().join("files");
                                                    if fs::create_dir_all(&dir).is_ok() {
                                                        let dst = dir.join(format!("img-{img_seq:03}.{ext}"));
                                                        if fs::write(&dst, &bytes).is_ok() {
                                                            files.push(dst.to_string_lossy().into_owned());
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                Some("tool_result") => {
                                    let tid = b.get("tool_use_id").and_then(Value::as_str).unwrap_or("");
                                    if let Some((mi, pi)) = tool_pos.get(tid).copied() {
                                        if let Some(Msg::Assistant { parts, .. }) = s.messages.get_mut(mi) {
                                            if let Some(Part::Tool { status, output, .. }) = parts.get_mut(pi) {
                                                let err = b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                                                *status = if err { ToolStatus::Failed } else { ToolStatus::Ok };
                                                *output = text_of(b.get("content").unwrap_or(&Value::Null)).chars().take(3000).collect();
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                let text = texts.join("\n");
                let t = text.trim_start();
                if (t.is_empty() && files.is_empty()) || t.starts_with("<system-reminder") || t.starts_with("<local-command") || t.starts_with("<command-") || t.starts_with("Caveat:") {
                    continue;
                }
                first_at.get_or_insert(at);
                let uuid = v.get("uuid").and_then(Value::as_str).map(String::from);
                s.messages.push(Msg::User { text, files, at, uuid, steered: false });
                cur = None;
            }
            Some("assistant") => {
                let msg = v.get("message").cloned().unwrap_or(Value::Null);
                let model = msg.get("model").and_then(Value::as_str).unwrap_or("");
                if model == "<synthetic>" {
                    continue;
                }
                if !model.is_empty() {
                    last_model = Some(model.to_string());
                }
                if let Some(u) = msg.get("usage") {
                    let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
                    let used = n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens");
                    if used > 0 {
                        s.context = Some((used, 0));
                    }
                }
                let idx = match cur {
                    Some(i) => i,
                    None => {
                        s.messages.push(Msg::Assistant {
                            account: account.to_string(),
                            provider: Provider::Claude,
                            model: if model.is_empty() { "Claude".into() } else { pretty_model(model) },
                            effort: None,
                            parts: vec![],
                            at,
                            done: true,
                            error: None,
                        });
                        let i = s.messages.len() - 1;
                        cur = Some(i);
                        i
                    }
                };
                let Some(Msg::Assistant { parts, .. }) = s.messages.get_mut(idx) else { continue };
                for b in msg.get("content").and_then(Value::as_array).into_iter().flatten() {
                    match b.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let t = b.get("text").and_then(Value::as_str).unwrap_or("");
                            if !t.trim().is_empty() {
                                parts.push(Part::Text { key: msg.get("id").and_then(Value::as_str).unwrap_or("").to_string(), text: t.to_string() });
                            }
                        }
                        Some("tool_use") => {
                            let name = b.get("name").and_then(Value::as_str).unwrap_or("");
                            // Служебные инструменты интерфейса Claude Desktop в чате не нужны.
                            if name.starts_with("mcp__ccd_") || name == "ToolSearch" {
                                continue;
                            }
                            if name == "TodoWrite" {
                                let todos = b.pointer("/input/todos").and_then(Value::as_array).cloned().unwrap_or_default();
                                let items = crate::proto::plan_from(&todos);
                                if !items.is_empty() {
                                    parts.push(Part::Plan { items });
                                }
                                continue;
                            }
                            let tid = b.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                            parts.push(Part::Tool {
                                id: tid.clone(),
                                title: b.get("name").and_then(Value::as_str).unwrap_or("Инструмент").to_string(),
                                detail: summarize(b.get("input").unwrap_or(&Value::Null)),
                                status: ToolStatus::Ok,
                                output: String::new(),
                                files: crate::proto::files_in(b.get("input").unwrap_or(&Value::Null)),
                            });
                            tool_pos.insert(tid, (idx, parts.len() - 1));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(m) = last_model {
        s.model = Some(m);
    }
    // Пустые ответы (только служебное) не нужны.
    s.messages.retain(|m| !matches!(m, Msg::Assistant { parts, .. } if parts.is_empty()));
    s.created_at = first_at.unwrap_or(src.modified);
    s.segments.push(Segment { account: account.to_string(), provider: Provider::Claude, native_id: Some(src.id.clone()), started_at: s.created_at });
    s.save()?;
    Ok(s)
}

fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (v as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn slug_matches_claude_code() {
        assert_eq!(project_slug(Path::new("/home/user/my_projects/trip")), "-home-user-my-projects-trip");
    }

    #[test]
    fn imports_turns_tools_and_results() {
        let dir = std::env::temp_dir().join(format!("my-agents-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("abc.jsonl");
        let mut f = fs::File::create(&src).unwrap();
        for l in [
            r#"{"type":"user","timestamp":"2026-12-01T10:00:00Z","message":{"role":"user","content":"Собери план поездки"}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-01T10:00:05Z","message":{"id":"m1","model":"claude-opus-5-5","content":[{"type":"text","text":"Смотрю файлы."},{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/x/plan.md"}}]}}"#,
            r#"{"type":"user","timestamp":"2026-12-01T10:00:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"План поездки"}]}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-01T10:00:09Z","message":{"id":"m2","model":"claude-opus-5-5","content":[{"type":"text","text":"Готово."}]}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"служебное"}}"#,
            r#"{"type":"user","timestamp":"2026-12-01T10:01:00Z","message":{"role":"user","content":"Спасибо"}}"#,
        ] {
            writeln!(f, "{l}").unwrap();
        }
        let info = ClaudeSession { id: "abc".into(), path: src, title: "Китай".into(), modified: Utc::now(), size: 1, account: "claude-1".into() };
        let s = import_claude(&dir, &info, "claude-1").unwrap();
        assert_eq!(s.title, "Китай");
        assert_eq!(s.messages.len(), 3);
        match &s.messages[1] {
            Msg::Assistant { model, parts, .. } => {
                assert_eq!(model, "Opus 5.5");
                assert_eq!(parts.len(), 3);
                assert!(matches!(&parts[1], Part::Tool { output, status: ToolStatus::Ok, .. } if output == "План поездки"));
            }
            _ => panic!("ожидался ответ"),
        }
        assert_eq!(s.segments[0].native_id.as_deref(), Some("abc"));
        assert_eq!(s.imported_from.as_deref(), Some("abc"));
    }
}
