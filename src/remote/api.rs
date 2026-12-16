//! Маршруты, нужные телефону для паритета с ПК: пины, очередь, повтор и правка сообщения,
//! команды, папки на диске, файлы и большие загрузки, настройки, плагины и навыки.

use super::*;
use std::fs::File;
use std::io::{Seek, SeekFrom};

/// Предохранитель от случайного заполнения диска; тело пишется потоком и в память не копится.
const MAX_RAW_UPLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const APP_TIMEOUT: StdDuration = StdDuration::from_secs(3);

pub(super) fn body_msg_id(req: &HttpRequest) -> Option<String> {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        id: Option<String>,
    }
    serde_json::from_slice::<Body>(&req.body).ok().and_then(|b| b.id).filter(|s| !s.is_empty())
}

fn parse<T: serde::de::DeserializeOwned>(w: &mut TcpStream, req: &HttpRequest) -> Option<T> {
    match serde_json::from_slice::<T>(&req.body) {
        Ok(b) => Some(b),
        Err(_) => {
            send_json_err(w, 400, "Bad Request", "invalid json");
            None
        }
    }
}

/// Команда приложению с ответом; при молчании приложения клиент получает 504.
fn ask_app<T>(w: &mut TcpStream, state: &ServerState, make: impl FnOnce(Sender<T>) -> RemoteCmd) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    state.send_cmd(make(tx));
    match rx.recv_timeout(APP_TIMEOUT) {
        Ok(v) => Some(v),
        Err(_) => {
            send_json_err(w, 504, "Gateway Timeout", "timeout waiting for app");
            None
        }
    }
}

pub(super) fn route(w: &mut TcpStream, req: &HttpRequest, segs: &[&str], state: &ServerState) {
    if require_auth(req, state, w).is_none() {
        return;
    }
    match (req.method.as_str(), segs) {
        ("POST", ["api", "chats", chat_id, "pin"]) => handle_pin(w, req, chat_id, state),
        ("POST", ["api", "chats", chat_id, "queue", idx, "take"]) => handle_take_queued(w, req, chat_id, idx, state),
        ("POST", ["api", "chats", chat_id, "resend"]) => handle_resend(w, req, chat_id, state),
        ("GET", ["api", "commands"]) => handle_commands(w, req, state),
        ("GET", ["api", "fs"]) => handle_list_dirs(w, req),
        ("POST", ["api", "fs", "mkdir"]) => handle_mkdir(w, req),
        ("POST", ["api", "folders"]) => handle_add_folder(w, req, state),
        ("POST", ["api", "settings"]) => handle_settings(w, req, state),
        ("POST", ["api", "limits", "refresh"]) => {
            state.send_cmd(RemoteCmd::RefreshLimits);
            send_ok(w);
        }
        ("GET", ["api", "about"]) => handle_about(w),
        ("GET", ["api", "plugins"]) => handle_plugins(w, state),
        _ => send_json_err(w, 404, "Not Found", "not found"),
    }
}

// ---------- чаты ----------

fn handle_pin(w: &mut TcpStream, req: &HttpRequest, chat_id: &str, state: &ServerState) {
    #[derive(Deserialize)]
    struct Body {
        pinned: bool,
        #[serde(default)]
        folder: Option<String>,
    }
    let Some(body) = parse::<Body>(w, req) else { return };
    let folder = body.folder.filter(|s| !s.is_empty()).map(PathBuf::from).or_else(|| resolve_folder(req, chat_id, state));
    let Some(folder) = folder else {
        send_json_err(w, 400, "Bad Request", "missing folder");
        return;
    };
    state.send_cmd(RemoteCmd::SetPinned { chat_id: chat_id.to_string(), folder, pinned: body.pinned });
    send_ok(w);
}

fn handle_take_queued(w: &mut TcpStream, req: &HttpRequest, chat_id: &str, idx: &str, state: &ServerState) {
    let Ok(idx) = idx.parse::<usize>() else {
        send_json_err(w, 400, "Bad Request", "invalid queue index");
        return;
    };
    let msg_id = body_msg_id(req);
    let Some(item) = ask_app(w, state, |reply| RemoteCmd::TakeQueued { chat_id: chat_id.to_string(), idx, msg_id, reply }) else { return };
    match item {
        Some((text, files)) => send_json(w, 200, "OK", &serde_json::json!({ "text": text, "files": files })),
        None => send_json_err(w, 404, "Not Found", "message already left the queue"),
    }
}

fn handle_resend(w: &mut TcpStream, req: &HttpRequest, chat_id: &str, state: &ServerState) {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        folder: Option<String>,
        index: usize,
        #[serde(default)]
        uuid: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        rollback: bool,
    }
    let Some(body) = parse::<Body>(w, req) else { return };
    let folder = body.folder.filter(|s| !s.is_empty()).map(PathBuf::from).or_else(|| resolve_folder(req, chat_id, state));
    let Some(folder) = folder else {
        send_json_err(w, 400, "Bad Request", "missing folder");
        return;
    };
    let cmd = |reply| RemoteCmd::Resend {
        chat_id: chat_id.to_string(),
        folder,
        index: body.index,
        uuid: body.uuid,
        text: body.text,
        rollback: body.rollback,
        reply,
    };
    match ask_app(w, state, cmd) {
        Some(Ok(())) => send_ok(w),
        Some(Err(e)) => send_json_err(w, 400, "Bad Request", &e),
        None => {}
    }
}

fn handle_commands(w: &mut TcpStream, req: &HttpRequest, state: &ServerState) {
    let provider = query_param(&req.query, "provider").and_then(|p| serde_json::from_value::<Provider>(serde_json::Value::String(p)).ok());
    let Some(provider) = provider else {
        send_json_err(w, 400, "Bad Request", "invalid provider");
        return;
    };
    let Some(list) = ask_app(w, state, |reply| RemoteCmd::Commands { provider, reply }) else { return };
    let commands: Vec<_> = list.into_iter().map(|(name, description)| serde_json::json!({ "name": name, "description": description })).collect();
    send_json(w, 200, "OK", &serde_json::json!({ "commands": commands }));
}

// ---------- папки на диске ----------

/// Настоящий путь внутри домашней папки: дальше неё телефон по диску не ходит.
fn inside_home(path: &Path) -> Option<PathBuf> {
    let home = std::fs::canonicalize(crate::config::home()).ok()?;
    let canon = std::fs::canonicalize(path).ok()?;
    canon.starts_with(&home).then_some(canon)
}

fn handle_list_dirs(w: &mut TcpStream, req: &HttpRequest) {
    let start = query_param(&req.query, "path").filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(crate::config::home);
    let Some(dir) = inside_home(&start).filter(|d| d.is_dir()) else {
        send_json_err(w, 403, "Forbidden", "folder is outside the home directory");
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        send_json_err(w, 403, "Forbidden", "folder cannot be read");
        return;
    };
    let mut dirs: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            (!name.starts_with('.') && path.is_dir()).then_some((name, path))
        })
        .collect();
    dirs.sort_by_key(|(n, _)| n.to_lowercase());
    let dirs: Vec<_> = dirs.into_iter().map(|(name, path)| serde_json::json!({ "name": name, "path": path.to_string_lossy() })).collect();
    let parent = dir.parent().and_then(inside_home).map(|p| p.to_string_lossy().into_owned());
    send_json(w, 200, "OK", &serde_json::json!({ "path": dir.to_string_lossy(), "parent": parent, "dirs": dirs }));
}

fn handle_mkdir(w: &mut TcpStream, req: &HttpRequest) {
    #[derive(Deserialize)]
    struct Body {
        path: String,
        name: String,
    }
    let Some(body) = parse::<Body>(w, req) else { return };
    let name = body.name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        send_json_err(w, 400, "Bad Request", "invalid folder name");
        return;
    }
    let Some(parent) = inside_home(Path::new(&body.path)) else {
        send_json_err(w, 403, "Forbidden", "folder is outside the home directory");
        return;
    };
    let new = parent.join(name);
    match std::fs::create_dir(&new) {
        Ok(()) => send_json(w, 200, "OK", &serde_json::json!({ "path": new.to_string_lossy() })),
        Err(e) => send_json_err(w, 400, "Bad Request", &e.to_string()),
    }
}

fn handle_add_folder(w: &mut TcpStream, req: &HttpRequest, state: &ServerState) {
    #[derive(Deserialize)]
    struct Body {
        path: String,
        #[serde(default)]
        parent: Option<String>,
    }
    let Some(body) = parse::<Body>(w, req) else { return };
    let Some(path) = inside_home(Path::new(&body.path)).filter(|p| p.is_dir()) else {
        send_json_err(w, 403, "Forbidden", "folder is outside the home directory");
        return;
    };
    let parent = body.parent.filter(|p| !p.is_empty());
    match ask_app(w, state, |reply| RemoteCmd::AddFolder { path, parent, reply }) {
        Some(Ok(node_id)) => send_json(w, 200, "OK", &serde_json::json!({ "ok": true, "node_id": node_id })),
        Some(Err(e)) => send_json_err(w, 400, "Bad Request", &e),
        None => {}
    }
}

// ---------- настройки, о программе, плагины ----------

fn handle_settings(w: &mut TcpStream, req: &HttpRequest, state: &ServerState) {
    #[derive(Deserialize)]
    struct Body {
        #[serde(default)]
        prompt_suggestions: Option<bool>,
    }
    let Some(body) = parse::<Body>(w, req) else { return };
    if let Some(on) = body.prompt_suggestions {
        state.send_cmd(RemoteCmd::SetSuggestions { on });
    }
    send_ok(w);
}

fn handle_about(w: &mut TcpStream) {
    let clis: Vec<_> = Provider::ALL
        .iter()
        .map(|p| serde_json::json!({ "provider": p, "name": p.cli(), "path": p.command().map(|c| c.to_string_lossy().into_owned()) }))
        .collect();
    send_json(
        w,
        200,
        "OK",
        &serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "config_file": crate::config::config_file().to_string_lossy(),
            "data_dir": crate::config::data_dir().to_string_lossy(),
            "scratch_dir": crate::app::scratch_root().to_string_lossy(),
            "clis": clis,
        }),
    );
}

/// Списки берутся из самих CLI и идут несколько секунд: всё происходит в потоке соединения, окно ПК не ждёт.
fn handle_plugins(w: &mut TcpStream, state: &ServerState) {
    let Some(accounts) = ask_app(w, state, |reply| RemoteCmd::Accounts { reply }) else { return };
    let rows: Vec<serde_json::Value> = std::thread::scope(|scope| {
        let jobs: Vec<_> = accounts
            .iter()
            .map(|a| scope.spawn(move || crate::mcp::list_plugins(a)))
            .collect();
        accounts
            .iter()
            .zip(jobs)
            .map(|(a, job)| {
                let (plugins, skills, error) = match job.join() {
                    Ok(Ok(set)) => (set.plugins, set.skills, None),
                    Ok(Err(e)) => (vec![], None, Some(e)),
                    Err(_) => (vec![], None, Some("failed to list plugins".to_string())),
                };
                let plugins: Vec<_> = plugins
                    .into_iter()
                    .map(|p| serde_json::json!({ "id": p.id, "name": p.name, "version": p.version, "enabled": p.enabled, "note": p.note, "builtin": p.builtin }))
                    .collect();
                serde_json::json!({ "id": a.id, "provider": a.provider, "label": a.label, "plugins": plugins, "skills": skills, "error": error })
            })
            .collect()
    });
    send_json(w, 200, "OK", &serde_json::json!({ "accounts": rows }));
}

// ---------- загрузка и отдача файлов ----------

/// `POST /api/upload/raw?filename=…` — тело запроса и есть файл (Content-Length или chunked).
pub(super) fn handle_upload_raw(mut reader: BufReader<TcpStream>, req: &HttpRequest, len: usize, state: &ServerState) {
    if let Err((status, reason, msg)) = receive_upload(&mut reader, req, len, state) {
        // Дочитываем немного тела, иначе закрытие сокета оборвёт сам ответ с ошибкой.
        if !is_chunked(req) {
            let _ = std::io::copy(&mut (&mut reader).take((len as u64).min(8 * 1024 * 1024)), &mut std::io::sink());
        }
        send_json_err(reader.get_mut(), status, reason, &msg);
    }
    let _ = reader.get_mut().flush();
    let _ = reader.get_mut().shutdown(Shutdown::Write);
}

fn is_chunked(req: &HttpRequest) -> bool {
    req.headers
        .get("transfer-encoding")
        .is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
}

fn copy_chunked(reader: &mut BufReader<TcpStream>, file: &mut File) -> Result<u64, (u16, &'static str, String)> {
    let mut total: u64 = 0;
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| (500, "Internal Server Error", format!("read failed: {e}")))?;
        if n == 0 {
            return Err((400, "Bad Request", "incomplete chunked body".into()));
        }
        let hex = line.trim().split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex, 16)
            .map_err(|_| (400, "Bad Request", "invalid chunk size".into()))?;
        if chunk_len == 0 {
            loop {
                let mut trailer = String::new();
                if reader.read_line(&mut trailer).unwrap_or(0) == 0 || trailer.trim().is_empty() {
                    break;
                }
            }
            return Ok(total);
        }
        if total.saturating_add(chunk_len as u64) > MAX_RAW_UPLOAD_BYTES {
            return Err((413, "Payload Too Large", "file exceeds 4 GB".into()));
        }
        let copied = std::io::copy(&mut reader.take(chunk_len as u64), file)
            .map_err(|e| (500, "Internal Server Error", format!("write failed: {e}")))?;
        if copied != chunk_len as u64 {
            return Err((400, "Bad Request", "incomplete chunk".into()));
        }
        let mut crlf = [0u8; 2];
        reader
            .read_exact(&mut crlf)
            .map_err(|_| (400, "Bad Request", "incomplete chunk terminator".into()))?;
        total += copied;
    }
}

fn receive_upload(reader: &mut BufReader<TcpStream>, req: &HttpRequest, len: usize, state: &ServerState) -> Result<(), (u16, &'static str, String)> {
    let token = bearer_token(&req.headers).unwrap_or("");
    if state.authenticate(token).is_none() {
        return Err((401, "Unauthorized", "unauthorized".into()));
    }
    let chunked = is_chunked(req);
    if !chunked && len as u64 > MAX_RAW_UPLOAD_BYTES {
        return Err((413, "Payload Too Large", "file exceeds 4 GB".into()));
    }
    let fail = |e: std::io::Error| (500, "Internal Server Error", format!("write failed: {e}"));
    let safe_name = sanitize_filename(&query_param(&req.query, "filename").unwrap_or_default());
    let dir = crate::config::data_dir().join("remote-uploads");
    std::fs::create_dir_all(&dir).map_err(fail)?;
    let dest = dir.join(format!("{}_{}", uuid::Uuid::new_v4(), safe_name));
    let part = dest.with_extension("part");

    send_continue_if_asked(reader, req);
    let written_bytes: Result<u64, (u16, &'static str, String)> = File::create(&part)
        .map_err(fail)
        .and_then(|mut file| {
            if chunked {
                copy_chunked(reader, &mut file)
            } else {
                match std::io::copy(&mut reader.take(len as u64), &mut file) {
                    Ok(n) if n == len as u64 => Ok(n),
                    Ok(_) => Err((400, "Bad Request", "incomplete body".into())),
                    Err(e) => Err(fail(e)),
                }
            }
        });
    let size = match written_bytes {
        Ok(n) => n,
        Err(err) => {
            let _ = std::fs::remove_file(&part);
            return Err(err);
        }
    };
    std::fs::rename(&part, &dest).map_err(fail)?;
    send_json(reader.get_mut(), 200, "OK", &serde_json::json!({ "path": dest.to_string_lossy(), "name": safe_name, "size": size }));
    Ok(())
}

/// Файлы, на которые ссылается переписка: ПК их уже показывает, значит и телефону их можно открыть,
/// даже если они лежат вне папок проектов (снимок экрана во временной папке и т. п.).
fn referenced_in_chats(canon: &Path, state: &ServerState) -> bool {
    let chats = state.chats.lock().unwrap_or_else(|e| e.into_inner());
    let same = |f: &str| std::fs::canonicalize(f).is_ok_and(|p| p == canon);
    chats.values().any(|c| {
        c.detail.messages.iter().any(|m| match m {
            Msg::User { files, .. } => files.iter().any(|f| same(f)),
            Msg::Assistant { parts, .. } => parts.iter().any(|p| match p {
                crate::store::Part::Tool { files, .. } => files.iter().any(|f| same(f)),
                crate::store::Part::Text { text, .. } => crate::ui::media::split_media(text).iter().any(|seg| match seg {
                    crate::ui::media::Seg::Files { paths, .. } => paths.iter().any(|f| same(f)),
                    crate::ui::media::Seg::Md(_) => false,
                }),
                _ => false,
            }),
            _ => false,
        })
    })
}

pub(super) fn handle_get_file(w: &mut TcpStream, req: &HttpRequest, state: &ServerState) {
    let Some(path_str) = query_param(&req.query, "path").filter(|s| !s.is_empty()) else {
        send_json_err(w, 400, "Bad Request", "missing path");
        return;
    };
    let requested = match path_str.strip_prefix("~/") {
        Some(rest) => crate::config::home().join(rest),
        None => PathBuf::from(&path_str),
    };
    let Ok(canon) = std::fs::canonicalize(&requested) else {
        send_json_err(w, 403, "Forbidden", "path outside allowed roots");
        return;
    };
    let in_roots = {
        let roots = state.allowed_roots.lock().unwrap_or_else(|e| e.into_inner());
        is_path_allowed(&canon, &roots)
    };
    if !in_roots && !referenced_in_chats(&canon, state) {
        send_json_err(w, 403, "Forbidden", "path outside allowed roots");
        return;
    }
    if !canon.is_file() {
        send_json_err(w, 404, "Not Found", "not a regular file");
        return;
    }
    if send_file(w, &canon, req.headers.get("range").map(String::as_str)).is_err() {
        // Заголовки могли уже уйти: клиент увидит оборванный ответ и повторит запрос.
    }
}

/// `bytes=a-b`, `bytes=a-`, `bytes=-n` → (начало, конец включительно).
fn parse_range(header: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let range = match (a.trim(), b.trim()) {
        ("", suffix) => {
            let n: u64 = suffix.parse().ok()?;
            if n == 0 || len == 0 {
                return Some(Err(()));
            }
            (len.saturating_sub(n), len - 1)
        }
        (start, end) => {
            let start: u64 = start.parse().ok()?;
            let end: u64 = if end.is_empty() { u64::MAX } else { end.parse().ok()? };
            if start >= len || end < start {
                return Some(Err(()));
            }
            (start, end.min(len - 1))
        }
    };
    Some(Ok(range))
}

fn send_file(w: &mut TcpStream, path: &Path, range: Option<&str>) -> std::io::Result<()> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let content_type = content_type_for(path);
    let common = "Accept-Ranges: bytes\r\nConnection: close\r\nCache-Control: no-store";
    let (start, count) = match range.and_then(|r| parse_range(r, len)) {
        Some(Ok((a, b))) => {
            write!(w, "HTTP/1.1 206 Partial Content\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{b}/{len}\r\n{common}\r\n\r\n", b - a + 1)?;
            (a, b - a + 1)
        }
        Some(Err(())) => {
            write!(w, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nContent-Range: bytes */{len}\r\n{common}\r\n\r\n")?;
            return Ok(());
        }
        None => {
            write!(w, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\n{common}\r\n\r\n")?;
            (0, len)
        }
    };
    file.seek(SeekFrom::Start(start))?;
    std::io::copy(&mut file.take(count), w)?;
    Ok(())
}

fn content_type_for(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("heic") => "image/heic",
        Some("svg") => "image/svg+xml",
        Some("mp4") | Some("m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("wav") => "audio/wav",
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "log" | "csv" | "json" | "yaml" | "yml" | "toml" | "rs" | "py" | "js" | "ts" | "swift" | "css" | "html" | "sh") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_header_forms() {
        assert_eq!(parse_range("bytes=0-3", 10), Some(Ok((0, 3))));
        assert_eq!(parse_range("bytes=4-", 10), Some(Ok((4, 9))));
        assert_eq!(parse_range("bytes=-3", 10), Some(Ok((7, 9))));
        assert_eq!(parse_range("bytes=-30", 10), Some(Ok((0, 9))));
        assert_eq!(parse_range("bytes=5-500", 10), Some(Ok((5, 9))));
        assert_eq!(parse_range("bytes=10-", 10), Some(Err(())));
        assert_eq!(parse_range("bytes=0-1,4-5", 10), None);
        assert_eq!(parse_range("items=0-1", 10), None);
    }
}
