//! Диктовка голосом в реальном времени. Постоянный процесс `dictation_worker.py` держит модель
//! распознавания (Parakeet v3, русский и английский, с пунктуацией) в памяти, сам пишет микрофон
//! и пока вы говорите присылает текст: в поле ввода он растёт по ходу фразы. После остановки
//! остаётся досчитать только последний кусок, поэтому результат готов почти сразу.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::proto::{AgentEvent, Sink};

const WORKER: &str = include_str!("dictation_worker.py");
/// Через сколько простоя выгружаем модель из памяти (около 1 ГБ).
const IDLE_UNLOAD: Duration = Duration::from_secs(30 * 60);
/// Ключ событий, под которым приходят сообщения воркера.
pub const SINK_KEY: &str = "dictation:";
const PIP_PACKAGES: [&str; 3] = ["sherpa-onnx", "numpy", "soundfile"];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Idle,
    /// Нажали микрофон, а модель ещё грузится: запись начнётся сама, как только она готова.
    Loading,
    Recording { started: Instant },
    /// Остановили запись, ждём досчитанный последний кусок.
    Finishing,
}

#[derive(Default)]
struct Shared {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<Option<Child>>,
}

pub struct Dictation {
    pub phase: Phase,
    /// Чат (или `None` — новый чат), для которого диктуем.
    pub target: Option<String>,
    /// Текст в поле ввода на момент начала диктовки: к нему дописывается распознанное.
    pub base: String,
    /// Поле ввода изменено диктовкой: каретку нужно поставить в конец.
    pub cursor_dirty: bool,
    shared: Arc<Shared>,
    spawning: Arc<AtomicBool>,
    ready: bool,
    /// Запись отменили, пока шёл расчёт последнего куска: этот «final» уже никому не нужен.
    discard_final: bool,
    /// Номер запуска воркера: сообщения от старых процессов игнорируются.
    gen: u64,
    last_used: Instant,
}

impl Default for Dictation {
    fn default() -> Self {
        Dictation {
            phase: Phase::Idle,
            target: None,
            base: String::new(),
            cursor_dirty: false,
            shared: Arc::new(Shared::default()),
            spawning: Arc::new(AtomicBool::new(false)),
            ready: false,
            discard_final: false,
            gen: 0,
            last_used: Instant::now(),
        }
    }
}

/// Событие от воркера.
#[derive(Debug, PartialEq)]
pub enum Event {
    Ready,
    Partial(String),
    /// Итог; `None` — запись отменена.
    Final(Option<String>),
    Error(String),
    Status(String),
    Exit,
}

impl Dictation {
    pub fn is_recording(&self) -> bool {
        matches!(self.phase, Phase::Recording { .. })
    }

    pub fn is_busy(&self) -> bool {
        self.phase != Phase::Idle
    }

    fn alive(&self) -> bool {
        self.shared.stdin.lock().map(|s| s.is_some()).unwrap_or(false)
    }

    /// Заранее поднять распознаватель, чтобы к первому нажатию модель уже была в памяти.
    pub fn warmup(&mut self, sink: &Sink) {
        if self.alive() || self.spawning.swap(true, Ordering::SeqCst) {
            return;
        }
        self.gen += 1;
        self.ready = false;
        let (gen, shared, spawning, sink) = (self.gen, self.shared.clone(), self.spawning.clone(), sink.clone());
        std::thread::spawn(move || {
            let res = spawn_worker(gen, &shared, &sink);
            spawning.store(false, Ordering::SeqCst);
            if let Err(e) = res {
                sink.send(AgentEvent::Notice(format!("{gen}|{}", serde_json::json!({ "error": e, "fatal": true }))));
            }
        });
    }

    /// Нажатие на микрофон. `base` — текущий текст поля ввода.
    pub fn toggle(&mut self, target: Option<String>, base: String, sink: &Sink) {
        self.last_used = Instant::now();
        match self.phase {
            Phase::Idle => {
                self.discard_final = false;
                self.target = target;
                self.base = base;
                if self.ready && self.alive() {
                    self.send("start");
                    self.phase = Phase::Recording { started: Instant::now() };
                } else {
                    self.phase = Phase::Loading;
                    self.warmup(sink);
                }
            }
            Phase::Recording { .. } => {
                self.send("stop");
                self.phase = Phase::Finishing;
            }
            Phase::Loading => self.phase = Phase::Idle,
            Phase::Finishing => {}
        }
    }

    /// Esc: бросить запись.
    pub fn cancel(&mut self) {
        if matches!(self.phase, Phase::Recording { .. } | Phase::Finishing) {
            // После «stop» воркер всё равно пришлёт итог, а на «cancel» ответит пустым.
            self.discard_final = self.phase == Phase::Finishing;
            self.send("cancel");
        }
        self.phase = Phase::Idle;
    }

    fn send(&self, cmd: &str) {
        if let Ok(mut g) = self.shared.stdin.lock() {
            if let Some(w) = g.as_mut() {
                if writeln!(w, "{cmd}").and_then(|_| w.flush()).is_err() {
                    *g = None;
                }
            }
        }
    }

    /// Разобрать сообщение воркера (`"{gen}|{json}"`) и обновить состояние. Устаревшие игнорируются.
    pub fn handle(&mut self, raw: &str) -> Option<Event> {
        let (gen, json) = raw.split_once('|')?;
        if gen.parse::<u64>().ok()? != self.gen {
            return None;
        }
        let v: serde_json::Value = serde_json::from_str(json).ok()?;
        let ev = if v.get("ready").is_some() {
            self.ready = true;
            if self.phase == Phase::Loading {
                self.send("start");
                self.phase = Phase::Recording { started: Instant::now() };
            }
            Event::Ready
        } else if let Some(t) = v.get("partial").and_then(|t| t.as_str()) {
            Event::Partial(t.to_string())
        } else if v.get("final").is_some() {
            self.phase = Phase::Idle;
            self.last_used = Instant::now();
            if std::mem::take(&mut self.discard_final) {
                Event::Final(None)
            } else {
                Event::Final(v.get("final").and_then(|t| t.as_str()).map(str::to_string))
            }
        } else if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
            self.phase = Phase::Idle;
            if v.get("fatal").is_some() || !self.alive() {
                self.shutdown();
            }
            Event::Error(e.to_string())
        } else if let Some(s) = v.get("status").and_then(|s| s.as_str()) {
            Event::Status(s.to_string())
        } else if v.get("exit").is_some() {
            self.ready = false;
            self.phase = Phase::Idle;
            if let Ok(mut g) = self.shared.stdin.lock() {
                *g = None;
            }
            Event::Exit
        } else {
            return None;
        };
        Some(ev)
    }

    /// Выгрузить модель, если давно не диктовали (вызывается на каждом кадре, дёшево).
    pub fn unload_if_idle(&mut self) {
        if self.phase == Phase::Idle && self.ready && self.last_used.elapsed() > IDLE_UNLOAD {
            self.shutdown();
        }
    }

    pub fn shutdown(&mut self) {
        self.ready = false;
        self.gen += 1;
        if let Ok(mut g) = self.shared.stdin.lock() {
            if let Some(w) = g.as_mut() {
                let _ = writeln!(w, "quit");
            }
            *g = None;
        }
        if let Ok(mut c) = self.shared.child.lock() {
            if let Some(mut ch) = c.take() {
                let _ = ch.kill();
                let _ = ch.wait();
            }
        }
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Текст поля ввода: исходный текст + распознанное через пробел.
pub fn compose(base: &str, text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return base.to_string();
    }
    if base.is_empty() || base.ends_with(char::is_whitespace) {
        format!("{base}{text}")
    } else {
        format!("{base} {text}")
    }
}

fn venv_dir() -> PathBuf {
    crate::config::data_dir().join("stt-venv")
}

fn python_ok(py: &str) -> bool {
    Command::new(py)
        .args(["-I", "-c", "import sherpa_onnx, numpy, soundfile"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn run_ok(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

/// Интерпретатор Python с sherpa-onnx; при первом запуске создаёт для него свой venv.
fn ensure_python(gen: u64, sink: &Sink) -> Result<String, String> {
    if let Ok(p) = std::env::var("MY_AGENTS_STT_PYTHON") {
        if python_ok(&p) {
            return Ok(p);
        }
    }
    let venv = venv_dir();
    let py = venv.join("bin/python").to_string_lossy().into_owned();
    if python_ok(&py) {
        return Ok(py);
    }
    sink.send(AgentEvent::Notice(format!("{gen}|{}", serde_json::json!({ "status": "Устанавливаю компоненты распознавания речи (один раз)…" }))));
    let venv_s = venv.to_string_lossy().into_owned();
    let made = if run_ok("uv", &["venv", "--python", "3.12", &venv_s]) || run_ok("uv", &["venv", &venv_s]) {
        let mut args = vec!["pip", "install", "-q", "--python", py.as_str()];
        args.extend(PIP_PACKAGES);
        run_ok("uv", &args)
    } else if run_ok("python3", &["-m", "venv", &venv_s]) {
        let mut args = vec!["-m", "pip", "install", "-q"];
        args.extend(PIP_PACKAGES);
        run_ok(&py, &args)
    } else {
        false
    };
    if made && python_ok(&py) {
        Ok(py)
    } else {
        Err("не удалось установить sherpa-onnx (нужны uv или python3 с venv и интернет)".into())
    }
}

fn spawn_worker(gen: u64, shared: &Arc<Shared>, sink: &Sink) -> Result<(), String> {
    let py = ensure_python(gen, sink)?;
    let dir = crate::config::data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let script = dir.join("dictation_worker.py");
    std::fs::write(&script, WORKER).map_err(|e| e.to_string())?;
    let mut child = Command::new(py)
        .arg("-I")
        .arg(&script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("не удалось запустить распознавание: {e}"))?;
    let stdin = child.stdin.take().ok_or("нет stdin у распознавателя")?;
    let stdout = child.stdout.take().ok_or("нет stdout у распознавателя")?;
    *shared.stdin.lock().map_err(|e| e.to_string())? = Some(stdin);
    *shared.child.lock().map_err(|e| e.to_string())? = Some(child);
    let sink = sink.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            sink.send(AgentEvent::Notice(format!("{gen}|{line}")));
        }
        sink.send(AgentEvent::Notice(format!("{gen}|{}", serde_json::json!({ "exit": true }))));
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d() -> Dictation {
        Dictation::default()
    }

    #[test]
    fn worker_script_is_embedded_and_speaks_the_protocol() {
        for k in ["\"ready\"", "\"partial\"", "\"final\""] {
            assert!(WORKER.contains(k), "missing {k}");
        }
    }

    #[test]
    fn compose_joins_with_single_space() {
        assert_eq!(compose("", "привет"), "привет");
        assert_eq!(compose("раз", "два"), "раз два");
        assert_eq!(compose("раз ", "два"), "раз два");
        assert_eq!(compose("раз", "  "), "раз");
    }

    #[test]
    fn events_follow_generation_and_phase() {
        let mut dict = d();
        dict.gen = 3;
        assert_eq!(dict.handle("2|{\"partial\":\"старое\"}"), None, "old worker is ignored");
        assert_eq!(dict.handle("3|{\"partial\":\"привет\"}"), Some(Event::Partial("привет".into())));
        dict.phase = Phase::Finishing;
        assert_eq!(dict.handle("3|{\"final\":\"привет мир\"}"), Some(Event::Final(Some("привет мир".into()))));
        assert_eq!(dict.phase, Phase::Idle);
        dict.phase = Phase::Loading;
        assert_eq!(dict.handle("3|{\"final\":null}"), Some(Event::Final(None)));
    }

    #[test]
    fn ready_while_loading_starts_recording() {
        let mut dict = d();
        dict.phase = Phase::Loading;
        assert_eq!(dict.handle("0|{\"ready\":true}"), Some(Event::Ready));
        assert!(dict.is_recording());
    }

    /// Сквозной тест с настоящим воркером, но «микрофон» — WAV-файл, звучащий в реальном времени:
    /// `MY_AGENTS_STT_PYTHON=... cargo test dictation_e2e -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn dictation_e2e_streams_partials_then_final() {
        use std::sync::mpsc;
        let wav = std::env::var("STT_TEST_WAV").unwrap_or_else(|_| "/tmp/stt-test/s.wav".into());
        std::env::set_var("MY_AGENTS_STT_FAKE_WAV", wav);
        let (tx, rx) = mpsc::channel();
        let sink = Sink { tx, ctx: egui::Context::default(), key: SINK_KEY.into() };
        let mut dict = d();
        dict.toggle(None, "".into(), &sink); // модель ещё не готова: Loading, запись начнётся сама
        assert_eq!(dict.phase, Phase::Loading);
        let mut partials = vec![];
        let mut recording_since: Option<Instant> = None;
        let deadline = Instant::now() + Duration::from_secs(90);
        let mut fin = None;
        while Instant::now() < deadline && fin.is_none() {
            if let Ok((_, AgentEvent::Notice(raw))) = rx.recv_timeout(Duration::from_millis(200)) {
                match dict.handle(&raw) {
                    Some(Event::Partial(t)) => partials.push(t),
                    Some(Event::Final(t)) => fin = Some(t),
                    Some(Event::Error(e)) => panic!("{e}"),
                    _ => {}
                }
            }
            if dict.is_recording() {
                let since = *recording_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_secs(3) {
                    dict.toggle(None, "".into(), &sink); // стоп
                    recording_since = None;
                }
            }
        }
        println!("partials: {partials:?}\nfinal: {fin:?}");
        assert!(partials.len() >= 3, "text must stream while speaking");
        assert!(fin.flatten().is_some_and(|t| t.to_lowercase().contains("wurst")));
    }

    #[test]
    fn late_final_after_cancel_is_dropped() {
        let mut dict = d();
        dict.phase = Phase::Finishing;
        dict.cancel();
        let raw = format!("{}|{}", dict.gen, r#"{"final":"привет"}"#);
        assert_eq!(dict.handle(&raw), Some(Event::Final(None)));
        // Следующая диктовка получает свой итог как обычно.
        dict.phase = Phase::Finishing;
        assert_eq!(dict.handle(&raw), Some(Event::Final(Some("привет".into()))));
    }

    #[test]
    fn cancel_returns_to_idle() {
        let mut dict = d();
        dict.phase = Phase::Recording { started: Instant::now() };
        dict.cancel();
        assert!(!dict.is_busy());
    }
}
