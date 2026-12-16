//! Процесс CLI, с которым говорим строками JSON через stdin/stdout.

use serde_json::Value;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Proc {
    child: Arc<Mutex<Child>>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
}

type LineFn = Arc<Mutex<dyn FnMut(Value) + Send>>;

impl Proc {
    /// Запускает CLI. `on_line` вызывается в отдельном потоке на каждую строку
    /// JSON из stdout; `on_exit` — когда процесс завершился (с хвостом stderr,
    /// если он упал).
    pub fn spawn(
        cmd: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        on_line: impl FnMut(Value) + Send + 'static,
        on_exit: impl FnOnce(Option<String>) + Send + 'static,
    ) -> std::io::Result<Proc> {
        Self::spawn_inner(cmd, args, env, cwd, false, Arc::new(Mutex::new(on_line)), on_exit)
    }

    /// То же для команд, которые печатают текст (вход в аккаунт): каждая строка
    /// stdout и stderr приходит как Value::String.
    pub fn spawn_text(
        cmd: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        on_line: impl FnMut(Value) + Send + 'static,
        on_exit: impl FnOnce(Option<String>) + Send + 'static,
    ) -> std::io::Result<Proc> {
        Self::spawn_inner(cmd, args, env, cwd, true, Arc::new(Mutex::new(on_line)), on_exit)
    }

    fn spawn_inner(
        cmd: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
        raw: bool,
        on_line: LineFn,
        on_exit: impl FnOnce(Option<String>) + Send + 'static,
    ) -> std::io::Result<Proc> {
        let mut c = Command::new(cmd);
        c.args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in env {
            c.env(k, v);
        }
        if raw {
            c.env("NO_COLOR", "1");
        }
        let mut child = c.spawn()?;
        let stdout = child.stdout.take().expect("stdout");
        let stderr = child.stderr.take().expect("stderr");
        let stdin = child.stdin.take();
        let tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));

        let tail_err = tail.clone();
        let on_err_line = on_line.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if raw {
                    (on_err_line.lock().unwrap())(Value::String(strip_ansi(&line)));
                }
                let mut t = tail_err.lock().unwrap();
                t.push_back(line);
                while t.len() > 40 {
                    t.pop_front();
                }
            }
        });

        let child = Arc::new(Mutex::new(child));
        let child_wait = child.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let s = String::from_utf8_lossy(&buf);
                        let s = s.trim_end();
                        if raw {
                            (on_line.lock().unwrap())(Value::String(strip_ansi(s)));
                        } else if s.trim_start().starts_with('{') {
                            if let Ok(v) = serde_json::from_str::<Value>(s.trim()) {
                                (on_line.lock().unwrap())(v);
                            }
                        }
                    }
                }
            }
            // Даём stderr дочитаться и забираем код выхода.
            let status = loop {
                match child_wait.lock().map(|mut c| c.try_wait()) {
                    Ok(Ok(Some(s))) => break Some(s),
                    Ok(Ok(None)) => std::thread::sleep(std::time::Duration::from_millis(50)),
                    _ => break None,
                }
            };
            std::thread::sleep(std::time::Duration::from_millis(100));
            let failed = status.map(|s| !s.success()).unwrap_or(true);
            let tail = tail.lock().map(|t| t.iter().cloned().collect::<Vec<_>>().join("\n")).unwrap_or_default();
            on_exit(if failed && !tail.trim().is_empty() { Some(last_lines(&tail, 6)) } else if failed { Some(String::new()) } else { None });
        });

        Ok(Proc { child, stdin: Arc::new(Mutex::new(stdin)) })
    }

    pub fn send(&self, v: &Value) {
        let mut line = v.to_string();
        line.push('\n');
        self.send_raw(&line);
    }

    pub fn send_raw(&self, line: &str) {
        if let Ok(mut g) = self.stdin.lock() {
            if let Some(w) = g.as_mut() {
                if w.write_all(line.as_bytes()).and_then(|_| w.flush()).is_err() {
                    *g = None;
                }
            }
        }
    }

    pub fn kill(&self) {
        if let Ok(mut g) = self.stdin.lock() {
            *g = None; // закрытый stdin — вежливый сигнал завершиться
        }
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

fn last_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(n);
    strip_ansi(&lines[start..].join("\n"))
}

pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            match it.peek() {
                Some('[') => {
                    it.next();
                    for d in it.by_ref() {
                        if d.is_ascii_alphabetic() || d == '~' {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // OSC: до BEL или ESC \
                    for d in it.by_ref() {
                        if d == '\x07' || d == '\\' {
                            break;
                        }
                    }
                }
                _ => {
                    it.next();
                }
            }
            continue;
        }
        if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Запустить команду и дождаться вывода целиком (короткие служебные вызовы).
pub fn run(cmd: &Path, args: &[String], env: &[(String, String)], cwd: &Path) -> Option<(bool, String, String)> {
    let mut c = Command::new(cmd);
    c.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).env("NO_COLOR", "1");
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().ok()?;
    Some((out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
}

/// Находит ссылки в строке (для входа в аккаунт).
pub fn urls_in(s: &str) -> Vec<String> {
    s.split_whitespace()
        .filter_map(|w| {
            let i = w.find("https://")?;
            Some(w[i..].trim_end_matches(|c: char| matches!(c, ')' | '.' | ',' | '"' | '\'' | '>')).to_string())
        })
        .collect()
}

pub fn open_url(url: &str) {
    let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
