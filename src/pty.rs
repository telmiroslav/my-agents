//! Интерактивный запуск shell-команд в настоящем Linux PTY (`posix_openpt`).
//! Поддерживает потоковый вывод, ввод текста/паролей (автоопределение скрытого ввода
//! через флаг `ECHO` в `termios` — для `sudo`, `ssh`, `pacman` и др.) и Ctrl+C.

use std::ffi::CStr;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Default)]
struct State {
    output: String,
    finished: bool,
    exit_code: Option<i32>,
}

pub struct PtyRun {
    master: Arc<Mutex<File>>,
    pid: u32,
    st: Arc<Mutex<State>>,
}

impl PtyRun {
    /// Запускает `cmd` в новом PTY с рабочей папкой `cwd`.
    pub fn spawn(cmd: &str, cwd: &Path, ctx: Option<egui::Context>) -> Result<Self, String> {
        let (master_fd, slave_fd) = open_pty_pair()?;

        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty() && Path::new(s).is_file())
            .unwrap_or_else(|| if Path::new("/bin/bash").is_file() { "/bin/bash".into() } else { "/bin/sh".into() });

        let mut command = Command::new(&shell);
        command
            .arg("-c")
            .arg(cmd)
            .current_dir(cwd)
            .env("TERM", "xterm-256color")
            .env("COLUMNS", "100")
            .env("LINES", "24")
            .env("PAGER", "cat");

        // SAFETY: в pre_exec вызываем только async-signal-safe системные вызовы.
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::dup2(slave_fd, 0) == -1 || libc::dup2(slave_fd, 1) == -1 || libc::dup2(slave_fd, 2) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if slave_fd > 2 {
                    libc::close(slave_fd);
                }
                Ok(())
            });
        }

        let spawn_res = command.spawn();
        // Закрываем slave в родителе, чтобы после выхода дочернего процесса master получил EOF/EIO.
        unsafe {
            libc::close(slave_fd);
        }
        let mut child = match spawn_res {
            Ok(c) => c,
            Err(e) => {
                unsafe {
                    libc::close(master_fd);
                }
                return Err(format!("не удалось запустить команду: {e}"));
            }
        };

        let pid = child.id();
        let master_file = unsafe { File::from_raw_fd(master_fd) };
        let mut reader = master_file.try_clone().map_err(|e| format!("clone pty master: {e}"))?;
        let master = Arc::new(Mutex::new(master_file));
        let st = Arc::new(Mutex::new(State::default()));
        let st_bg = Arc::clone(&st);

        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut pending_utf8: Vec<u8> = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        pending_utf8.extend_from_slice(&buf[..n]);
                        let text = take_valid_utf8(&mut pending_utf8);
                        if !text.is_empty() {
                            let mut s = st_bg.lock().unwrap();
                            append_terminal_text(&mut s.output, &text);
                            if let Some(c) = ctx.as_ref() {
                                c.request_repaint();
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // На Linux закрытие последнего slave-дескриптора PTY даёт EIO — это нормальный EOF.
                    Err(_) => break,
                }
            }
            if !pending_utf8.is_empty() {
                let tail = String::from_utf8_lossy(&pending_utf8);
                let mut s = st_bg.lock().unwrap();
                append_terminal_text(&mut s.output, &tail);
            }
            // Убита сигналом (Ctrl+C и т.п.) — код как в шелле: 128 + номер сигнала.
            let code = child
                .wait()
                .ok()
                .and_then(|w| {
                    use std::os::unix::process::ExitStatusExt;
                    w.code().or_else(|| w.signal().map(|sig| 128 + sig))
                })
                .unwrap_or(-1);
            {
                let mut s = st_bg.lock().unwrap();
                s.finished = true;
                s.exit_code = Some(code);
            }
            if let Some(c) = ctx.as_ref() {
                c.request_repaint();
            }
        });

        Ok(PtyRun { master, pid, st })
    }

    pub fn output(&self) -> String {
        self.st.lock().unwrap().output.clone()
    }

    pub fn is_finished(&self) -> bool {
        self.st.lock().unwrap().finished
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.st.lock().unwrap().exit_code
    }

    /// true, если запущенная программа отключила локальное эхо на PTY (например, `sudo` ждёт пароль).
    pub fn is_password_prompt(&self) -> bool {
        if self.is_finished() {
            return false;
        }
        let Ok(file) = self.master.lock() else { return false };
        let fd = file.as_raw_fd();
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut tio) } == 0 {
            (tio.c_lflag & libc::ECHO) == 0
        } else {
            false
        }
    }

    /// Отправляет «сырые» байты (нажатия клавиш) в PTY — как обычный терминал.
    pub fn send_bytes(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Ok(mut f) = self.master.lock() {
            let _ = f.write_all(bytes);
            let _ = f.flush();
        }
    }

    /// Отправляет строку ввода + перевод строки в PTY.
    #[allow(dead_code)]
    pub fn send_line(&self, line: &str) {
        if let Ok(mut f) = self.master.lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.write_all(b"\n");
            let _ = f.flush();
        }
    }

    /// Отправляет Ctrl+C (`\x03`) и SIGINT группе процесса.
    pub fn send_ctrl_c(&self) {
        if let Ok(mut f) = self.master.lock() {
            let _ = f.write_all(&[0x03]);
            let _ = f.flush();
        }
        unsafe {
            libc::kill(-(self.pid as libc::pid_t), libc::SIGINT);
        }
    }

    /// Принудительно завершает группу процесса.
    pub fn kill(&self) {
        unsafe {
            libc::kill(-(self.pid as libc::pid_t), libc::SIGKILL);
        }
    }
}

impl Drop for PtyRun {
    fn drop(&mut self) {
        if !self.is_finished() {
            self.kill();
        }
    }
}

fn open_pty_pair() -> Result<(RawFd, RawFd), String> {
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if master < 0 {
            return Err(format!("posix_openpt: {}", std::io::Error::last_os_error()));
        }
        if libc::grantpt(master) != 0 || libc::unlockpt(master) != 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            return Err(format!("grantpt/unlockpt: {err}"));
        }
        let mut name_buf = [0 as libc::c_char; 256];
        if libc::ptsname_r(master, name_buf.as_mut_ptr(), name_buf.len()) != 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            return Err(format!("ptsname_r: {err}"));
        }
        let slave = libc::open(name_buf.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        if slave < 0 {
            let err = std::io::Error::last_os_error();
            libc::close(master);
            let sname = CStr::from_ptr(name_buf.as_ptr()).to_string_lossy();
            return Err(format!("open {sname}: {err}"));
        }
        let ws = libc::winsize { ws_row: 24, ws_col: 100, ws_xpixel: 0, ws_ypixel: 0 };
        let _ = libc::ioctl(slave, libc::TIOCSWINSZ, &ws);
        Ok((master, slave))
    }
}

fn take_valid_utf8(buf: &mut Vec<u8>) -> String {
    match std::str::from_utf8(buf) {
        Ok(s) => {
            let out = s.to_string();
            buf.clear();
            out
        }
        Err(e) => {
            let valid_up_to = e.valid_up_to();
            let mut out = String::from_utf8_lossy(&buf[..valid_up_to]).into_owned();
            if let Some(err_len) = e.error_len() {
                out.push('\u{FFFD}');
                buf.drain(..valid_up_to + err_len);
            } else {
                // Неполная многобайтовая последовательность в конце буфера — ждём следующий read.
                buf.drain(..valid_up_to);
            }
            out
        }
    }
}

/// Убирает ANSI/OSC escape-последовательности и аккуратно применяет `\r` и backspace,
/// чтобы прогресс-бары и приглашения `sudo` выглядели чисто.
pub fn append_terminal_text(dst: &mut String, chunk: &str) {
    let clean = strip_osc_and_ansi(chunk);
    let mut chars = clean.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    dst.push('\n');
                } else {
                    // Возврат каретки: перезаписываем текущую строку (прогресс-бары pacman/curl).
                    let cut = dst.rfind('\n').map(|i| i + 1).unwrap_or(0);
                    dst.truncate(cut);
                }
            }
            '\x08' => {
                if !dst.ends_with('\n') {
                    dst.pop();
                }
            }
            '\x07' => {}
            c => dst.push(c),
        }
    }
    if dst.len() > MAX_OUTPUT_BYTES {
        let mut cut = dst.len() - MAX_OUTPUT_BYTES;
        while cut < dst.len() && !dst.is_char_boundary(cut) {
            cut += 1;
        }
        if let Some(nl) = dst[cut..].find('\n') {
            cut += nl + 1;
        }
        dst.drain(..cut);
    }
}

fn strip_osc_and_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\x1b' {
            match it.peek().copied() {
                Some('[') => {
                    it.next();
                    for x in it.by_ref() {
                        if ('@'..='~').contains(&x) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    it.next();
                    while let Some(x) = it.next() {
                        if x == '\x07' || (x == '\x1b' && it.peek() == Some(&'\\')) {
                            if x == '\x1b' {
                                it.next();
                            }
                            break;
                        }
                    }
                }
                Some(_) => {
                    it.next();
                }
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_done(r: &PtyRun, timeout: Duration) {
        let dl = Instant::now() + timeout;
        while !r.is_finished() && Instant::now() < dl {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn runs_command_in_pty_and_captures_output_and_exit_code() {
        let r = PtyRun::spawn("echo hello-pty && exit 0", Path::new("/tmp"), None).unwrap();
        wait_done(&r, Duration::from_secs(5));
        assert!(r.is_finished());
        assert_eq!(r.exit_code(), Some(0));
        assert!(r.output().contains("hello-pty"), "got: {:?}", r.output());

        let r2 = PtyRun::spawn("echo fail-msg && exit 7", Path::new("/tmp"), None).unwrap();
        wait_done(&r2, Duration::from_secs(5));
        assert_eq!(r2.exit_code(), Some(7));
        assert!(r2.output().contains("fail-msg"));
    }

    #[test]
    fn interactive_input_and_password_echo_detection() {
        // Симулируем sudo: выключаем ECHO, просим пароль, включаем ECHO обратно и проверяем ввод.
        let cmd = "stty -echo; printf 'Password: '; read -r pwd; stty echo; printf '\\nLEN=%d\\n' ${#pwd}";
        let r = PtyRun::spawn(cmd, Path::new("/tmp"), None).unwrap();
        let dl = Instant::now() + Duration::from_secs(5);
        while !r.output().contains("Password:") && Instant::now() < dl {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(r.output().contains("Password:"), "prompt missing: {:?}", r.output());
        assert!(r.is_password_prompt(), "ECHO should be off during password prompt");
        r.send_line("secret42");
        wait_done(&r, Duration::from_secs(5));
        assert_eq!(r.exit_code(), Some(0));
        let out = r.output();
        assert!(out.contains("LEN=8"), "got: {out:?}");
        // Пароль не должен был отобразиться в выводе PTY.
        assert!(!out.contains("secret42"), "password leaked to output: {out:?}");
    }

    #[test]
    fn normalizes_ansi_and_carriage_returns() {
        let mut s = String::new();
        append_terminal_text(&mut s, "\x1b[32mprogress 10%\x1b[0m\rprogress 100%\r\ndone\x1b]0;title\x07\n");
        assert_eq!(s, "progress 100%\ndone\n");
    }
}
