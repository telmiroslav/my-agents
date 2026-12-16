//! Одно зашифрованное соединение с телефоном.
//!
//! После рукопожатия (`e2e.rs`) по сокету ходят только зашифрованные записи. Каждый запрос
//! приложения — свой поток: телефон пишет в него обычный HTTP/1.1 запрос, ПК отвечает обычным
//! HTTP-ответом, и обе стороны закрывают поток записью `END`. Поэтому все обработчики API
//! работают как раньше, только пишут не в сокет, а в поток. Потоков может быть много сразу:
//! картинка грузится, пока отправляется сообщение.
//!
//! События (снимок, чат, уведомления) идут записями `EVENT`. Пока телефон не привязан,
//! событий он не получает, а из запросов ему доступна только привязка.

use super::e2e::{self, Cipher, REC_DATA, REC_END, REC_EVENT, REC_RESET};
use super::*;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::sync::Condvar;

const HANDSHAKE_TIMEOUT: StdDuration = StdDuration::from_secs(15);
/// Размер куска ответа: большой файл не задерживает события и другие потоки.
const CHUNK: usize = 64 * 1024;
/// Записи телефона не бывают больше куска; запас — на заголовок записи и тег.
const MAX_CLIENT_MESSAGE: usize = 1024 * 1024;
const MAX_STREAMS: usize = 64;
/// Сколько кусков тела запроса ждут своего обработчика (загрузка пишется на диск по мере прихода).
const STREAM_QUEUE: usize = 32;
/// Сколько байт ответов может ждать отправки, пока обработчики не притормозят.
const FLOW_LIMIT: usize = 4 * 1024 * 1024;

pub(super) struct Session {
    pub conn_id: u64,
    pub client_key: [u8; 32],
    /// Для ограничения попыток привязки. Через туннель все приходят с 127.0.0.1, поэтому
    /// берётся адрес, который передал Cloudflare.
    pub client_ip: IpAddr,
    tx: Sender<WsOut>,
    flow: Arc<Flow>,
    registered: AtomicBool,
}

impl Session {
    /// Подключает соединение к рассылке событий; повторный вызов ничего не делает.
    pub fn register(&self, state: &ServerState, device_id: &str) {
        if self.registered.swap(true, Ordering::SeqCst) {
            return;
        }
        state.ws_clients.lock().unwrap_or_else(|e| e.into_inner()).push(WsClient {
            conn_id: self.conn_id,
            device_id: device_id.to_string(),
            tx: self.tx.clone(),
            subscribed_chat: None,
        });
        if let Some(init) = state.current_snapshot_msg() {
            let _ = self.tx.send(WsOut::Text(init));
        }
        let _ = self.tx.send(WsOut::Text(state.endpoints_msg()));
    }

    fn registered(&self) -> bool {
        self.registered.load(Ordering::SeqCst)
    }
}

/// Ограничение памяти под ответы: обработчик ждёт, пока сокет не заберёт уже отданное.
#[derive(Default)]
struct Flow {
    inflight: Mutex<usize>,
    cv: Condvar,
    closed: AtomicBool,
}

impl Flow {
    fn acquire(&self, n: usize) -> std::io::Result<()> {
        let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return Err(std::io::Error::new(ErrorKind::BrokenPipe, "connection closed"));
            }
            if *inflight < FLOW_LIMIT {
                *inflight += n;
                return Ok(());
            }
            inflight = self
                .cv
                .wait_timeout(inflight, StdDuration::from_secs(1))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn release(&self, n: usize) {
        let mut inflight = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        *inflight = inflight.saturating_sub(n);
        self.cv.notify_all();
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.cv.notify_all();
    }
}

/// Тело запроса из потока: куски приходят из читающего сокет потока.
struct PipeReader {
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv_timeout(HTTP_TIMEOUT) {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(0),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(std::io::Error::new(ErrorKind::TimedOut, "request body timeout"));
                }
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// HTTP-ответ обработчика уходит кусками в поток.
struct StreamWriter {
    id: u32,
    tx: Sender<WsOut>,
    flow: Arc<Flow>,
    buf: Vec<u8>,
}

impl StreamWriter {
    fn send(&mut self, chunk: Vec<u8>) -> std::io::Result<()> {
        self.flow.acquire(chunk.len())?;
        self.tx
            .send(WsOut::Data(self.id, chunk))
            .map_err(|_| std::io::Error::new(ErrorKind::BrokenPipe, "connection closed"))
    }
}

impl Write for StreamWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        while self.buf.len() >= CHUNK {
            let rest = self.buf.split_off(CHUNK);
            let chunk = std::mem::replace(&mut self.buf, rest);
            self.send(chunk)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            let chunk = std::mem::take(&mut self.buf);
            self.send(chunk)?;
        }
        Ok(())
    }
}

/// Адрес телефона для ограничения попыток привязки.
fn client_ip(peer: SocketAddr, req: &HttpRequest) -> IpAddr {
    if peer.ip().is_loopback() {
        if let Some(ip) = req.headers.get("cf-connecting-ip").and_then(|v| v.trim().parse().ok()) {
            return ip;
        }
    }
    peer.ip()
}

/// Читает одно сообщение WebSocket целиком (с продолжениями). Пинги отвечаются сразу.
fn read_message<R: Read>(reader: &mut R, pong: Option<&Sender<WsOut>>) -> std::io::Result<Vec<u8>> {
    let bad = |m: &str| std::io::Error::new(ErrorKind::InvalidData, m.to_string());
    let mut message: Option<Vec<u8>> = None;
    loop {
        let frame = ws_read_frame(reader, MAX_CLIENT_MESSAGE)?;
        match frame.opcode {
            0x8 => return Err(std::io::Error::new(ErrorKind::ConnectionAborted, "closed")),
            0x9 => {
                if let Some(tx) = pong {
                    let _ = tx.send(WsOut::Pong(frame.payload));
                }
            }
            0xA => {}
            0x2 if message.is_none() => {
                if frame.fin {
                    return Ok(frame.payload);
                }
                message = Some(frame.payload);
            }
            0x0 => {
                let Some(buf) = message.as_mut() else {
                    return Err(bad("unexpected continuation"));
                };
                if buf.len() + frame.payload.len() > MAX_CLIENT_MESSAGE {
                    return Err(bad("message too large"));
                }
                buf.extend_from_slice(&frame.payload);
                if frame.fin {
                    return Ok(message.take().unwrap_or_default());
                }
            }
            _ => return Err(bad("unexpected frame")),
        }
    }
}

pub(super) fn handle_e2e(mut reader: BufReader<TcpStream>, req: &HttpRequest, peer: SocketAddr, state: Arc<ServerState>) {
    let upgrade_ok = req
        .headers
        .get("upgrade")
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    let ws_key = req
        .headers
        .get("sec-websocket-key")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let Some(key) = ws_key.filter(|_| upgrade_ok) else {
        send_json_err(reader.get_mut(), 400, "Bad Request", "invalid websocket upgrade");
        return;
    };
    let resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        ws_accept(key)
    );
    if reader.get_mut().write_all(resp.as_bytes()).is_err() || reader.get_mut().flush().is_err() {
        return;
    }

    // Рукопожатие.
    let _ = reader.get_mut().set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let Ok(mut out) = reader.get_ref().try_clone() else {
        return;
    };
    let Ok(hello) = read_message(&mut reader, None) else {
        return;
    };
    let info = serde_json::json!({ "v": 1 }).to_string();
    let accepted = match e2e::server_accept(&state.server_key, &hello, info.as_bytes()) {
        Ok(a) => a,
        Err(_) => {
            let _ = out.write_all(&ws_encode_frame(true, 0x8, &[], None));
            return;
        }
    };
    if out.write_all(&ws_encode_frame(true, 0x2, &accepted.reply, None)).is_err() || out.flush().is_err() {
        return;
    }
    let _ = reader.get_mut().set_read_timeout(Some(WS_READ_TIMEOUT));

    let (tx, rx) = mpsc::channel::<WsOut>();
    let flow = Arc::new(Flow::default());
    let session = Arc::new(Session {
        conn_id: state.next_conn_id.fetch_add(1, Ordering::Relaxed),
        client_key: accepted.client_key,
        client_ip: client_ip(peer, req),
        tx: tx.clone(),
        flow: Arc::clone(&flow),
        registered: AtomicBool::new(false),
    });

    let send_cipher = accepted.send;
    let writer_flow = Arc::clone(&flow);
    let writer = std::thread::Builder::new()
        .name("remote-e2e-writer".into())
        .spawn(move || writer_loop(rx, out, send_cipher, writer_flow));

    if let Some(dev) = state.device_by_key(&session.client_key) {
        session.register(&state, &dev.id);
    }

    let mut recv = accepted.recv;
    let mut streams: HashMap<u32, SyncSender<Vec<u8>>> = HashMap::new();
    let mut last_stream = 0u32;
    while !state.shutdown.load(Ordering::SeqCst) {
        let Ok(sealed) = read_message(&mut reader, Some(&tx)) else {
            break;
        };
        // Неверная запись — подмена или сбой по дороге; продолжать с таким соединением нельзя.
        let Some(plain) = recv.open(&sealed, &[]) else {
            break;
        };
        let Some((kind, id, payload)) = e2e::parse_record(&plain) else {
            break;
        };
        match kind {
            REC_DATA => {
                if !streams.contains_key(&id) {
                    // Номера потоков только растут: запоздалые куски закрытого потока отбрасываются.
                    if id <= last_stream || streams.len() >= MAX_STREAMS {
                        let _ = tx.send(WsOut::Reset(id));
                        continue;
                    }
                    last_stream = id;
                    let (stx, srx) = mpsc::sync_channel(STREAM_QUEUE);
                    let s = Arc::clone(&session);
                    let st = Arc::clone(&state);
                    if std::thread::Builder::new()
                        .name("remote-e2e-stream".into())
                        .spawn(move || serve_stream(id, srx, &s, &st))
                        .is_err()
                    {
                        let _ = tx.send(WsOut::Reset(id));
                        continue;
                    }
                    streams.insert(id, stx);
                }
                if let Some(stx) = streams.get(&id) {
                    if stx.send(payload.to_vec()).is_err() {
                        streams.remove(&id);
                    }
                }
            }
            REC_END | REC_RESET => {
                // Закрытый канал — конец тела запроса для обработчика.
                streams.remove(&id);
            }
            REC_EVENT => {
                if session.registered() {
                    if let Ok(text) = std::str::from_utf8(payload) {
                        handle_ws_text(session.conn_id, text, &tx, &state);
                    }
                }
            }
            _ => {}
        }
    }

    drop(streams);
    {
        let mut clients = state.ws_clients.lock().unwrap_or_else(|e| e.into_inner());
        clients.retain(|c| c.conn_id != session.conn_id);
    }
    flow.close();
    let _ = tx.send(WsOut::Close);
    if let Ok(h) = writer {
        let _ = h.join();
    }
}

/// Один запрос: читает HTTP из потока, отдаёт его обработчику и закрывает поток.
fn serve_stream(id: u32, rx: Receiver<Vec<u8>>, session: &Session, state: &ServerState) {
    let mut reader = BufReader::new(PipeReader { rx, buf: Vec::new(), pos: 0 });
    let mut w = StreamWriter {
        id,
        tx: session.tx.clone(),
        flow: Arc::clone(&session.flow),
        buf: Vec::new(),
    };
    match read_http_head(&mut reader) {
        Ok((mut req, len)) => {
            req.client_key = session.client_key;
            if req.method == "POST" && req.path == "/api/upload/raw" {
                api::handle_upload_raw(&mut reader, &mut w, &req, len, state);
            } else {
                match read_http_body(&mut reader, &mut req, len) {
                    Ok(()) => {
                        let segments: Vec<String> = req
                            .path
                            .trim_start_matches('/')
                            .split('/')
                            .filter(|s| !s.is_empty())
                            .map(url_decode)
                            .collect();
                        let segs: Vec<&str> = segments.iter().map(String::as_str).collect();
                        route_http(&mut w, &req, &segs, session, state);
                    }
                    Err(ParseHttpError::TooLarge) => {
                        send_json_err(&mut w, 413, "Payload Too Large", "payload exceeds 28 MB limit");
                    }
                    Err(ParseHttpError::BadRequest(msg)) => send_json_err(&mut w, 400, "Bad Request", msg),
                    Err(ParseHttpError::Io) => {}
                }
            }
        }
        Err(ParseHttpError::BadRequest(msg)) => send_json_err(&mut w, 400, "Bad Request", msg),
        Err(_) => {}
    }
    let _ = w.flush();
    let _ = session.tx.send(WsOut::End(id));
}

/// Единственное место, где данные уходят в сокет: здесь они шифруются по порядку счётчика.
fn writer_loop(rx: Receiver<WsOut>, mut out: TcpStream, mut cipher: Cipher, flow: Arc<Flow>) {
    while let Ok(first) = rx.recv() {
        // Устаревшие снимки и чаты из очереди не отправляем: телефону важно последнее состояние.
        let mut batch = vec![first];
        while let Ok(more) = rx.try_recv() {
            batch.push(more);
        }
        let last_chat = batch.iter().rposition(|m| matches!(m, WsOut::Chat(_)));
        let last_state = batch.iter().rposition(|m| matches!(m, WsOut::State(_)));
        let mut closed = false;
        for (i, msg) in batch.into_iter().enumerate() {
            let (plain, release) = match msg {
                WsOut::Chat(_) if Some(i) != last_chat => continue,
                WsOut::State(_) if Some(i) != last_state => continue,
                WsOut::Text(s) | WsOut::Chat(s) | WsOut::State(s) => (e2e::record(REC_EVENT, 0, s.as_bytes()), 0),
                WsOut::Data(id, data) => (e2e::record(REC_DATA, id, &data), data.len()),
                WsOut::End(id) => (e2e::record(REC_END, id, &[]), 0),
                WsOut::Reset(id) => (e2e::record(REC_RESET, id, &[]), 0),
                WsOut::Pong(payload) => {
                    if out.write_all(&ws_encode_frame(true, 0xA, &payload, None)).is_err() {
                        closed = true;
                        break;
                    }
                    continue;
                }
                WsOut::Close => {
                    let _ = out.write_all(&ws_encode_frame(true, 0x8, &[], None));
                    let _ = out.flush();
                    closed = true;
                    break;
                }
            };
            let frame = ws_encode_frame(true, 0x2, &cipher.seal(&plain, &[]), None);
            let ok = out.write_all(&frame).is_ok();
            if release > 0 {
                flow.release(release);
            }
            if !ok {
                closed = true;
                break;
            }
        }
        if closed || out.flush().is_err() {
            break;
        }
    }
    let _ = out.shutdown(Shutdown::Both);
    flow.close();
}

/// Клиент с тем же протоколом, что у телефона, — для тестов сервера и тестового ПК.
#[cfg(test)]
pub(super) mod client {
    use super::*;

    pub struct Response {
        pub status: u16,
        pub head: String,
        pub body: Vec<u8>,
    }

    impl Response {
        pub fn text(&self) -> String {
            String::from_utf8_lossy(&self.body).into_owned()
        }
    }

    pub struct Client {
        reader: BufReader<TcpStream>,
        out: TcpStream,
        send: Cipher,
        recv: Cipher,
        next_stream: u32,
        /// События, пришедшие, пока ждали ответа.
        pub events: Vec<serde_json::Value>,
    }

    impl Client {
        pub fn connect(addr: SocketAddr, server_key: &[u8; 32], phone: &e2e::KeyPair) -> std::io::Result<Self> {
            Self::connect_with_headers(addr, server_key, phone, "")
        }

        pub fn connect_with_headers(addr: SocketAddr, server_key: &[u8; 32], phone: &e2e::KeyPair, extra: &str) -> std::io::Result<Self> {
            let stream = TcpStream::connect(addr)?;
            stream.set_read_timeout(Some(StdDuration::from_secs(10)))?;
            let mut out = stream.try_clone()?;
            let upgrade = format!(
                "GET /e2e HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n"
            );
            out.write_all(upgrade.as_bytes())?;
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line)?;
            if !line.contains(" 101 ") {
                return Err(std::io::Error::other(format!("upgrade refused: {line}")));
            }
            loop {
                line.clear();
                reader.read_line(&mut line)?;
                if line.trim().is_empty() {
                    break;
                }
            }
            let (hs, hello) = e2e::client_hello(phone, server_key);
            out.write_all(&ws_encode_frame(true, 0x2, &hello, Some(rand::random())))?;
            let reply = ws_read_frame(&mut reader, MAX_WS_FRAME_BYTES)?;
            if reply.opcode != 0x2 {
                return Err(std::io::Error::other("handshake refused"));
            }
            let (send, recv, _) = e2e::client_finish(hs, phone, &reply.payload).map_err(std::io::Error::other)?;
            Ok(Self { reader, out, send, recv, next_stream: 1, events: Vec::new() })
        }

        pub fn send_record(&mut self, kind: u8, stream: u32, payload: &[u8]) -> std::io::Result<()> {
            let sealed = self.send.seal(&e2e::record(kind, stream, payload), &[]);
            self.out.write_all(&ws_encode_frame(true, 0x2, &sealed, Some(rand::random())))
        }

        pub fn send_raw_frame(&mut self, payload: &[u8]) -> std::io::Result<()> {
            self.out.write_all(&ws_encode_frame(true, 0x2, payload, Some(rand::random())))
        }

        /// Следующая запись от ПК: (тип, поток, данные).
        pub fn recv_record(&mut self) -> std::io::Result<(u8, u32, Vec<u8>)> {
            loop {
                let frame = ws_read_frame(&mut self.reader, MAX_WS_FRAME_BYTES)?;
                match frame.opcode {
                    0x2 => {
                        let plain = self.recv.open(&frame.payload, &[]).ok_or_else(|| std::io::Error::other("decrypt"))?;
                        let (k, s, p) = e2e::parse_record(&plain).ok_or_else(|| std::io::Error::other("record"))?;
                        return Ok((k, s, p.to_vec()));
                    }
                    0x8 => return Err(std::io::Error::new(ErrorKind::ConnectionAborted, "closed")),
                    _ => {}
                }
            }
        }

        pub fn send_event(&mut self, json: &str) -> std::io::Result<()> {
            self.send_record(REC_EVENT, 0, json.as_bytes())
        }

        /// Ждёт событие нужного типа, остальные складывает в `events`.
        pub fn wait_event(&mut self, kind: &str) -> std::io::Result<serde_json::Value> {
            if let Some(pos) = self.events.iter().position(|e| e["type"] == kind) {
                return Ok(self.events.remove(pos));
            }
            loop {
                let (k, _, p) = self.recv_record()?;
                if k == REC_EVENT {
                    let v: serde_json::Value = serde_json::from_slice(&p).unwrap_or_default();
                    if v["type"] == kind {
                        return Ok(v);
                    }
                    self.events.push(v);
                }
            }
        }

        /// Отправляет сырой HTTP-запрос в новом потоке и собирает ответ.
        pub fn raw(&mut self, head: &str, body: &[u8]) -> std::io::Result<Response> {
            let id = self.next_stream;
            self.next_stream += 1;
            self.send_record(REC_DATA, id, head.as_bytes())?;
            for chunk in body.chunks(CHUNK) {
                self.send_record(REC_DATA, id, chunk)?;
            }
            self.send_record(REC_END, id, &[])?;
            let mut raw = Vec::new();
            loop {
                let (k, s, p) = self.recv_record()?;
                match (k, s) {
                    (REC_EVENT, _) => self.events.push(serde_json::from_slice(&p).unwrap_or_default()),
                    (REC_DATA, s) if s == id => raw.extend_from_slice(&p),
                    (REC_END, s) | (REC_RESET, s) if s == id => break,
                    _ => {}
                }
            }
            let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
            let head = String::from_utf8_lossy(&raw[..split]).into_owned();
            let body = raw.get(split + 4..).unwrap_or_default().to_vec();
            let status = head
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Ok(Response { status, head, body })
        }

        pub fn request(&mut self, method: &str, path: &str, body: Option<&str>) -> Response {
            let bytes = body.unwrap_or("").as_bytes();
            let mut head = format!("{method} {path} HTTP/1.1\r\nHost: my-agents\r\nContent-Length: {}\r\n", bytes.len());
            if body.is_some() {
                head.push_str("Content-Type: application/json\r\n");
            }
            head.push_str("\r\n");
            self.raw(&head, bytes).expect("e2e request")
        }
    }
}
