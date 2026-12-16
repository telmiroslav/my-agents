//! Общие кусочки интерфейса: строки меню, переключатели, кнопки-«таблетки»,
//! правка названия на месте. Всё нажимаемое рисуется здесь с одинаковыми
//! размерами и рукой над ним, чтобы окна и меню выглядели одним целым.

use super::theme::{self, icon, *};
use crate::config::Provider;
use egui::{text::LayoutJob, Align, Color32, CornerRadius, FontId, Frame, Id, Layout, Rect, Response, Sense, Stroke, Ui, UiBuilder};
use std::sync::Arc;

/// Высота строки меню.
pub const ROW_H: f32 = 32.0;
/// Высота кнопок в поле ввода.
pub const PILL_H: f32 = 30.0;

/// Рука над тем, на что можно нажать (кроме перетаскивания).
pub fn hand(r: Response) -> Response {
    if r.hovered() && !egui::DragAndDrop::has_any_payload(&r.ctx) {
        r.ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

/// Одна строка текста с многоточием, если не влезает.
pub fn layout(ui: &Ui, text: &str, size: f32, color: Color32, max_w: f32) -> Arc<egui::Galley> {
    ui.fonts_mut(|f| {
        let mut job = LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(8.0));
        f.layout_job(job)
    })
}

/// Подпись, выровненная по вертикали по `cy`.
pub fn text_at(ui: &Ui, x: f32, cy: f32, text: &str, size: f32, color: Color32, max_w: f32) -> f32 {
    let g = layout(ui, text, size, color, max_w);
    let w = g.size().x;
    let h = g.size().y;
    ui.painter().galley(egui::pos2(x, cy - h / 2.0), g, color);
    w
}

fn glyph_pos(g: &egui::Galley, center: egui::Pos2) -> egui::Pos2 {
    let b = g.mesh_bounds;
    if b.is_finite() && b.width() > 0.0 && b.height() > 0.0 {
        center - b.center().to_vec2()
    } else {
        center - g.size() / 2.0
    }
}

/// Значок (глиф Nerd Font) по визуальному центру точки: выравниваем по реальным
/// границам глифа (`mesh_bounds`), а не по высоте строки основного шрифта, чтобы
/// стрелки (`>`, `v`), «+» и «⋯» не съезжали вниз относительно текста и логотипов.
pub fn glyph_on(painter: &egui::Painter, ui: &Ui, center: egui::Pos2, ic: &str, size: f32, color: Color32) {
    let g = ui.fonts_mut(|f| f.layout_no_wrap(ic.to_string(), FontId::proportional(size), color));
    let pos = glyph_pos(&g, center);
    painter.galley(pos, g, color);
}

/// Значок (глиф Nerd Font) по центру точки.
pub fn glyph(ui: &Ui, center: egui::Pos2, ic: &str, size: f32, color: Color32) {
    glyph_on(ui.painter(), ui, center, ic, size, color);
}

/// Сегмент Markdown: обычный текст или блок кода (отдельный заголовок с кнопкой
/// «Копировать», чтобы кнопка никогда не наезжала на код и не зависела от эмодзи-шрифта).
#[derive(Debug, PartialEq, Eq)]
enum MdChunk {
    Text(String),
    Code { lang: String, code: String },
}

fn fence_open(line: &str) -> Option<(char, usize, String)> {
    // Разбираем только верхнеуровневые блоки кода (без отступа), чтобы не ломать вложенные списки/цитаты.
    if line.starts_with([' ', '\t']) {
        return None;
    }
    let ch = line.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = line.chars().take_while(|&c| c == ch).count();
    if count < 3 {
        return None;
    }
    let rest = line[count..].trim();
    // По спецификации CommonMark строка открытия на «```» не может содержать «`» в info-string.
    if ch == '`' && rest.contains('`') {
        return None;
    }
    let lang = rest.split_whitespace().next().unwrap_or("").to_string();
    Some((ch, count, lang))
}

fn fence_close(line: &str, ch: char, min_count: usize) -> bool {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return false;
    }
    let count = t.chars().take_while(|&c| c == ch).count();
    count >= min_count && t[count..].trim().is_empty()
}

fn split_code_blocks(md: &str) -> Vec<MdChunk> {
    let mut out = Vec::new();
    let mut text_buf = String::new();
    let mut lines = md.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some((ch, count, lang)) = fence_open(line) {
            if !text_buf.trim().is_empty() {
                out.push(MdChunk::Text(std::mem::take(&mut text_buf)));
            } else {
                text_buf.clear();
            }
            let mut code = String::new();
            let mut first = true;
            for cl in lines.by_ref() {
                if fence_close(cl, ch, count) {
                    break;
                }
                if !first {
                    code.push('\n');
                }
                first = false;
                code.push_str(cl);
            }
            out.push(MdChunk::Code { lang, code });
        } else {
            if !text_buf.is_empty() {
                text_buf.push('\n');
            }
            text_buf.push_str(line);
        }
    }
    if !text_buf.trim().is_empty() {
        out.push(MdChunk::Text(text_buf));
    }
    out
}

/// Действие пользователя с блоком кода или встроенным мини-терминалом.
pub enum CodeAction {
    Run { block_key: String, cmd: String },
    Stop { full_key: String },
}

/// Контекст интерактивных блоков кода для сообщения ассистента.
pub struct CodeTermCtx<'a> {
    pub chat_id: &'a str,
    pub key_prefix: String,
    pub active: &'a mut std::collections::HashMap<String, crate::app::ActiveCmd>,
    pub saved: Option<&'a std::collections::HashMap<String, crate::store::CmdLog>>,
    pub actions: &'a mut Vec<CodeAction>,
}

/// Превращает голые URL (`http://...`, `https://...`) в автоссылки CommonMark `<url>`,
/// не трогая встроенный код (`` `...` ``), существующие ссылки `[...](...)` и `<...>`.
pub fn autolink_bare_urls(md: &str) -> String {
    if !md.contains("http://") && !md.contains("https://") {
        return md.to_string();
    }
    let bytes = md.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len + 16);
    let mut i = 0;
    while i < len {
        // 1. Встроенный код `...` (одинарные или множественные обратные кавычки) — копируем как есть.
        if bytes[i] == b'`' {
            let mut ticks = 0;
            while i + ticks < len && bytes[i + ticks] == b'`' {
                ticks += 1;
            }
            let start = i;
            i += ticks;
            while i < len {
                if bytes[i] == b'`' {
                    let mut close = 0;
                    while i + close < len && bytes[i + close] == b'`' {
                        close += 1;
                    }
                    i += close;
                    if close == ticks {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            out.push_str(&md[start..i]);
            continue;
        }
        // 2. Уже оформленная автоссылка <http://...> / <https://...>.
        if bytes[i] == b'<' && (md[i + 1..].starts_with("http://") || md[i + 1..].starts_with("https://")) {
            let start = i;
            i += 1;
            while i < len && bytes[i] != b'>' && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && bytes[i] == b'>' {
                i += 1;
            }
            out.push_str(&md[start..i]);
            continue;
        }
        // 3. Уже оформленная ссылка Markdown [текст](адрес) — копируем целиком, чтобы не поломать.
        if bytes[i] == b'[' {
            if let Some(end_link) = find_markdown_link_end(md, i) {
                out.push_str(&md[i..end_link]);
                i = end_link;
                continue;
            }
        }
        // 4. Голый URL http://... или https://...
        let scheme_len = if md[i..].starts_with("https://") {
            8
        } else if md[i..].starts_with("http://") {
            7
        } else {
            0
        };
        if scheme_len > 0 {
            let prev_ok = if i == 0 {
                true
            } else {
                let prev = md[..i].chars().next_back().unwrap_or(' ');
                let is_md_dest = prev == '(' && md[..i - 1].ends_with(']');
                !is_md_dest && !prev.is_alphanumeric() && !matches!(prev, '_' | '/' | '<' | '"' | '\'')
            };
            if prev_ok {
                let mut end = i + scheme_len;
                while end < len {
                    let ch = md[end..].chars().next().unwrap();
                    if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`' | '[' | ']' | '{' | '}') {
                        break;
                    }
                    end += ch.len_utf8();
                }
                // Снимаем хвостовую пунктуацию предложения, но сохраняем парные скобки внутри URL.
                let mut trimmed_end = end;
                while trimmed_end > i + scheme_len {
                    let last = md[..trimmed_end].chars().next_back().unwrap();
                    if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '»' | '”' | '’') {
                        trimmed_end -= last.len_utf8();
                    } else if last == ')' {
                        let slice = &md[i..trimmed_end];
                        let opens = slice.bytes().filter(|&b| b == b'(').count();
                        let closes = slice.bytes().filter(|&b| b == b')').count();
                        if closes > opens {
                            trimmed_end -= 1;
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                if trimmed_end > i + scheme_len {
                    out.push('<');
                    out.push_str(&md[i..trimmed_end]);
                    out.push('>');
                    i = trimmed_end;
                    continue;
                }
            }
        }
        let ch = md[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_markdown_link_end(md: &str, start: usize) -> Option<usize> {
    let bytes = md.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    let mut depth = 1usize;
    while i < len {
        match bytes[i] {
            b'\\' if i + 1 < len => i += 2,
            b'\n' => return None,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    break;
                }
            }
            _ => i += 1,
        }
    }
    if depth != 0 || i >= len || bytes[i] != b'(' {
        return None;
    }
    i += 1;
    let mut pdepth = 1usize;
    while i < len {
        match bytes[i] {
            b'\\' if i + 1 < len => i += 2,
            b'\n' => return None,
            b'(' => {
                pdepth += 1;
                i += 1;
            }
            b')' => {
                pdepth -= 1;
                i += 1;
                if pdepth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// Убирает декоративный префикс `$ ` в однострочной shell-команде (если модель оформила её как консоль).
pub fn clean_shell_cmd(code: &str) -> String {
    let trimmed = code.trim();
    let lines: Vec<&str> = trimmed.lines().collect();
    if !lines.is_empty() && lines.iter().all(|l| l.trim_start().starts_with("$ ")) {
        return lines
            .into_iter()
            .map(|l| l.trim_start().strip_prefix("$ ").unwrap_or(l))
            .collect::<Vec<_>>()
            .join("\n");
    }
    trimmed.to_string()
}

/// Можно ли запускать этот блок кода как shell-команду кнопкой «Запустить».
pub fn is_runnable_shell(lang: &str, code: &str) -> bool {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return false;
    }
    let l = lang.trim().to_ascii_lowercase();
    if !l.is_empty() {
        return matches!(l.as_str(), "sh" | "bash" | "zsh" | "shell" | "fish" | "console" | "terminal" | "cmd" | "shellsession");
    }
    // Язык не указан — эвристически распознаём короткие команды терминала.
    let non_empty: Vec<&str> = trimmed.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    if non_empty.is_empty() || non_empty.len() > 8 {
        return false;
    }
    let first = non_empty[0].strip_prefix("$ ").unwrap_or(non_empty[0]);
    if first.starts_with(['{', '[', '<'])
        || first.starts_with("//")
        || first.starts_with("/*")
        || first.starts_with("---")
        || first.starts_with("===")
        || ["fn ", "pub ", "struct ", "enum ", "impl ", "use ", "import ", "from ", "def ", "class ", "let ", "const ", "var ", "SELECT ", "INSERT ", "CREATE "]
            .iter()
            .any(|p| first.starts_with(p))
    {
        return false;
    }
    // Пропускаем префикс вида `FOO=bar cmd ...`.
    let mut words = first.split_whitespace();
    let cmd_word = loop {
        match words.next() {
            Some(w) if w.contains('=') && !w.starts_with('-') && !w.starts_with('/') && !w.starts_with('.') => continue,
            other => break other.unwrap_or(""),
        }
    };
    const KNOWN: &[&str] = &[
        "sudo", "doas", "pacman", "yay", "paru", "apt", "apt-get", "dnf", "brew", "systemctl", "journalctl",
        "git", "cargo", "rustup", "npm", "npx", "pnpm", "yarn", "bun", "uv", "pip", "pip3", "python", "python3",
        "node", "go", "make", "cmake", "docker", "docker-compose", "podman", "kubectl", "helm",
        "ssh", "scp", "rsync", "curl", "wget", "tailscale", "ideviceinstaller", "idevice_id", "ideviceinfo", "adb", "fastboot",
        "ls", "ll", "cd", "pwd", "cat", "head", "tail", "grep", "rg", "fd", "find", "mkdir", "rm", "cp", "mv", "ln", "chmod", "chown",
        "tar", "unzip", "zip", "uname", "uptime", "df", "du", "free", "ps", "top", "htop", "kill", "pkill", "ss", "ip", "ping", "dig", "nc",
        "echo", "printf", "export", "env", "which", "whereis", "file", "stat", "touch", "tee", "sed", "awk", "xargs", "jq",
        "xdg-open", "notify-send", "ffmpeg", "ffprobe", "claude", "codex", "agy", "flatpak", "snap", "nix",
        "uvx", "pipx", "pymobiledevice3", "gh", "deno", "swift", "swiftc", "xcrun", "xcodebuild", "gradle", "mvn", "java", "ruby", "gem",
        "bundle", "pod", "tmux", "screen", "nvim", "vim", "nano", "less", "man", "wc", "sort", "uniq", "diff", "date", "whoami", "id", "mount", "umount", "lsblk", "lsusb",
    ];
    if KNOWN.contains(&cmd_word) || cmd_word.starts_with("./") || cmd_word.starts_with("/usr/") || cmd_word.starts_with("/bin/") {
        return true;
    }
    first.contains(" && ") || first.contains(" || ") || first.contains(" | ")
}

fn render_code_block(ui: &mut Ui, idx: usize, lang: &str, code: &str, mut term: Option<&mut CodeTermCtx<'_>>) {
    let copy_id = ui.make_persistent_id(("md-code-copy", idx, lang, code.len()));
    let copied_until: Option<f64> = ui.ctx().data(|d| d.get_temp(copy_id));
    let now = ui.ctx().input(|i| i.time);
    let copied = copied_until.is_some_and(|t| now < t);
    if copied {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    let runnable = term.is_some() && is_runnable_shell(lang, code);
    let keys = term.as_ref().map(|t| {
        let block_key = format!("{}:{idx}", t.key_prefix);
        let full_key = format!("{}:{block_key}", t.chat_id);
        (block_key, full_key)
    });
    let is_running = keys
        .as_ref()
        .and_then(|(_, fk)| term.as_ref().map(|t| t.active.contains_key(fk)))
        .unwrap_or(false);
    let has_saved = keys
        .as_ref()
        .and_then(|(bk, _)| term.as_ref().and_then(|t| t.saved.map(|s| s.contains_key(bk))))
        .unwrap_or(false);

    Frame::NONE
        .fill(Color32::from_rgb(0x1b, 0x1b, 0x1a))
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            // Верхняя полоса с языком и кнопками («Запустить» + «Копировать») — никогда не перекрывает код.
            Frame::NONE
                .fill(Color32::from_rgb(0x23, 0x23, 0x21))
                .corner_radius(CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 })
                .inner_margin(egui::Margin::symmetric(10, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let lang_label = if !lang.is_empty() {
                            lang
                        } else if runnable {
                            "shell"
                        } else {
                            "code"
                        };
                        ui.label(egui::RichText::new(lang_label).monospace().size(11.5).color(FAINT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let (ic, txt, col) = if copied {
                                (icon::CHECK, crate::i18n::t("Скопировано", "Copied"), OK)
                            } else {
                                (icon::COPY, crate::i18n::t("Копировать", "Copy"), TEXT2)
                            };
                            let btn = egui::Button::new(egui::RichText::new(format!("{ic}  {txt}")).size(11.5).color(col))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::NONE)
                                .corner_radius(6)
                                .min_size(egui::vec2(0.0, 20.0));
                            if hand(ui.add(btn)).clicked() {
                                ui.ctx().copy_text(code.to_string());
                                ui.ctx().data_mut(|d| d.insert_temp(copy_id, now + 1.5));
                            }
                            if runnable {
                                if let (Some(t), Some((block_key, full_key))) = (term.as_deref_mut(), keys.as_ref()) {
                                    if is_running {
                                        let stop_btn = egui::Button::new(
                                            egui::RichText::new(format!("{}  {}", icon::STOP, crate::i18n::t("Стоп", "Stop")))
                                                .size(11.5)
                                                .color(BAD),
                                        )
                                        .fill(BAD.gamma_multiply(0.14))
                                        .stroke(Stroke::new(1.0, BAD.gamma_multiply(0.35)))
                                        .corner_radius(6)
                                        .min_size(egui::vec2(0.0, 20.0));
                                        if hand(ui.add(stop_btn)).clicked() {
                                            t.actions.push(CodeAction::Stop { full_key: full_key.clone() });
                                        }
                                    } else {
                                        let (ric, rtxt, fill, col) = if has_saved {
                                            (icon::REFRESH, crate::i18n::t("Повторить", "Re-run"), Color32::TRANSPARENT, TEXT2)
                                        } else {
                                            (icon::PLAY, crate::i18n::t("Запустить", "Run"), Color32::from_white_alpha(14), TEXT)
                                        };
                                        let run_btn = egui::Button::new(egui::RichText::new(format!("{ric}  {rtxt}")).size(11.5).color(col))
                                            .fill(fill)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(6)
                                            .min_size(egui::vec2(0.0, 20.0));
                                        if hand(ui.add(run_btn)).clicked() {
                                            t.actions.push(CodeAction::Run {
                                                block_key: block_key.clone(),
                                                cmd: clean_shell_cmd(code),
                                            });
                                        }
                                    }
                                }
                            }
                        });
                    });
                });
            ui.painter().hline(
                ui.available_rect_before_wrap().x_range(),
                ui.cursor().top(),
                Stroke::new(1.0, BORDER),
            );
            Frame::NONE.inner_margin(egui::Margin::symmetric(12, 9)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui_commonmark::chat_select::next_block(ui.ctx());
                egui_commonmark::chat_select::show_wrapped_label(ui, egui::RichText::new(code).monospace().size(13.0).color(TEXT));
            });
        });

    if let (Some(t), Some((block_key, full_key))) = (term, keys) {
        if let Some(active) = t.active.get_mut(&full_key) {
            ui.add_space(5.0);
            render_active_mini_terminal(ui, &full_key, active, t.actions);
        } else if let Some(saved) = t.saved.and_then(|s| s.get(&block_key)) {
            ui.add_space(5.0);
            render_saved_mini_terminal(ui, &full_key, saved);
        }
    }
}

/// Клавиши, нажатые в терминале, → байты для PTY (как у обычного эмулятора терминала).
fn terminal_key_bytes(events: &[egui::Event]) -> (Vec<u8>, bool) {
    let mut out: Vec<u8> = Vec::new();
    let mut interrupt = false;
    for e in events {
        match e {
            egui::Event::Text(t) => out.extend_from_slice(t.as_bytes()),
            egui::Event::Paste(t) => out.extend_from_slice(t.replace("\r\n", "\n").replace('\n', "\r").as_bytes()),
            // egui превращает Ctrl+C в Copy: для запущенной команды это Ctrl+C.
            egui::Event::Copy => interrupt = true,
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                use egui::Key as K;
                if modifiers.ctrl && !modifiers.alt {
                    if let Some(c) = key.name().chars().next().filter(|_| key.name().len() == 1) {
                        if c.is_ascii_alphabetic() {
                            let b = (c.to_ascii_uppercase() as u8) & 0x1f;
                            if b == 0x03 {
                                interrupt = true;
                            } else {
                                out.push(b);
                            }
                        }
                    }
                    continue;
                }
                match key {
                    K::Enter => out.push(b'\r'),
                    K::Backspace => out.push(0x7f),
                    K::Tab => out.push(b'\t'),
                    K::ArrowUp => out.extend_from_slice(b"\x1b[A"),
                    K::ArrowDown => out.extend_from_slice(b"\x1b[B"),
                    K::ArrowRight => out.extend_from_slice(b"\x1b[C"),
                    K::ArrowLeft => out.extend_from_slice(b"\x1b[D"),
                    K::Home => out.extend_from_slice(b"\x1b[H"),
                    K::End => out.extend_from_slice(b"\x1b[F"),
                    K::Delete => out.extend_from_slice(b"\x1b[3~"),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    (out, interrupt)
}

/// Максимальная высота мини-терминала: втрое выше того, что было на экране изначально (~95 px).
const MINI_TERM_MAX_H: f32 = 190.0;

fn render_active_mini_terminal(ui: &mut Ui, full_key: &str, active: &mut crate::app::ActiveCmd, actions: &mut Vec<CodeAction>) {
    // Вывод обновляется потоком из PTY.
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(120));
    let is_pwd = active.pty.is_password_prompt();
    let output = active.pty.output();
    let term_id = ui.make_persistent_id(("mini-term-in", full_key));
    if active.focus_pending || (is_pwd && !active.was_pwd) {
        ui.memory_mut(|m| m.request_focus(term_id));
        active.focus_pending = false;
    }
    active.was_pwd = is_pwd;
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            term_id,
            egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false },
        )
    });
    let focused = ui.memory(|m| m.has_focus(term_id));

    // Ввод идёт прямо в терминал: клавиши уходят в PTY, эхо рисует сам терминал.
    if focused {
        let (bytes, interrupt) = ui.input(|i| terminal_key_bytes(&i.events));
        active.pty.send_bytes(&bytes);
        if interrupt {
            actions.push(CodeAction::Stop { full_key: full_key.to_string() });
        }
    }

    let first_frame = !active.shown_once;
    active.shown_once = true;
    let resp = Frame::NONE
        .fill(Color32::from_rgb(0x0c, 0x0c, 0x0c))
        .stroke(Stroke::new(1.0, if focused { BORDER_HI } else { BORDER }))
        .corner_radius(6)
        .inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical()
                .id_salt(("mini-term-scroll", full_key))
                .max_height(MINI_TERM_MAX_H)
                .min_scrolled_height(MINI_TERM_MAX_H)
                .auto_shrink([false, true])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut shown = output.trim_end_matches('\n').to_string();
                    // Мигающий курсор: виден, пока терминал в фокусе (и при вводе пароля тоже).
                    if focused {
                        let on = ui.input(|i| (i.time * 1.8) as i64 % 2 == 0);
                        shown.push(if on { '\u{2588}' } else { ' ' });
                    }
                    ui.add(egui::Label::new(egui::RichText::new(shown).monospace().size(12.5).color(TEXT)).wrap());
                });
        })
        .response;
    if first_frame {
        // Терминал только что запущен: показать его целиком, не уезжая к концу чата.
        resp.scroll_to_me(Some(Align::Center));
    }
    let click = ui.interact(resp.rect, term_id, Sense::click());
    if click.clicked() {
        ui.memory_mut(|m| m.request_focus(term_id));
    }
}

fn render_saved_mini_terminal(ui: &mut Ui, full_key: &str, saved: &crate::store::CmdLog) {
    let ok = saved.exit_code == 0;
    Frame::NONE
        .fill(Color32::from_rgb(0x14, 0x14, 0x13))
        .stroke(Stroke::new(1.0, if ok { BORDER } else { BAD.gamma_multiply(0.45) }))
        .corner_radius(10)
        .inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 14 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                if ok {
                    ui.label(egui::RichText::new(icon::CHECK).size(11.0).color(OK));
                    ui.label(egui::RichText::new(crate::i18n::t("Выполнено", "Done")).size(11.5).color(FAINT));
                } else {
                    ui.label(egui::RichText::new(icon::CROSS).size(11.0).color(BAD));
                    ui.label(
                        egui::RichText::new(format!("{} {}", crate::i18n::t("Код выхода", "Exit code"), saved.exit_code))
                            .size(11.5)
                            .color(BAD),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(egui::RichText::new(icon::TERMINAL).size(12.0).color(FAINT));
                });
            });
            egui::ScrollArea::vertical()
                .id_salt(("mini-term-scroll", full_key))
                .max_height(MINI_TERM_MAX_H)
                .min_scrolled_height(MINI_TERM_MAX_H)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let shown = saved.output.trim_end_matches('\n');
                    let (txt, col) = if shown.is_empty() {
                        (crate::i18n::t("(вывод пуст)", "(no output)"), FAINT)
                    } else {
                        (shown, TEXT2)
                    };
                    egui_commonmark::chat_select::next_block(ui.ctx());
                    egui_commonmark::chat_select::show_wrapped_label(ui, egui::RichText::new(txt).monospace().size(12.5).color(col));
                });
        });
}

/// Показ Markdown через `CommonMarkViewer` с увеличенным межстрочным интервалом,
/// автоссылками для голых URL и собственным рендером блоков кода.
pub fn show_markdown(ui: &mut Ui, cache: &mut egui_commonmark::CommonMarkCache, text: &str) {
    show_markdown_inner(ui, cache, text, None);
}

/// То же, что `show_markdown`, но с поддержкой кнопки «Запустить» и встроенного мини-терминала.
pub fn show_markdown_interactive(ui: &mut Ui, cache: &mut egui_commonmark::CommonMarkCache, text: &str, term: &mut CodeTermCtx<'_>) {
    show_markdown_inner(ui, cache, text, Some(term));
}

fn show_markdown_inner(ui: &mut Ui, cache: &mut egui_commonmark::CommonMarkCache, text: &str, mut term: Option<&mut CodeTermCtx<'_>>) {
    ui.scope(|ui| {
        ui.style_mut().text_styles.insert(egui::TextStyle::Body, FontId::new(15.0, theme::chat_font_family()));
        ui.spacing_mut().interact_size.y = ui.text_style_height(&egui::TextStyle::Body);
        ui.spacing_mut().item_spacing.y = 9.0;
        for (idx, chunk) in split_code_blocks(text).into_iter().enumerate() {
            match chunk {
                MdChunk::Text(t) => {
                    let linked = autolink_bare_urls(&t);
                    egui_commonmark::CommonMarkViewer::new().show(ui, cache, &linked);
                }
                MdChunk::Code { lang, code } => {
                    render_code_block(ui, idx, &lang, &code, term.as_deref_mut());
                }
            }
        }
    });
}

// ---------- меню ----------

/// Ширина меню: окно само подгоняется под содержимое, а строки тянутся на всю ширину.
pub fn menu_width(ui: &mut Ui, w: f32) {
    ui.set_min_width(w);
    ui.set_max_width(w);
}

/// Строка меню: значок или логотип слева, текст, справа галочка или стрелка.
pub struct MenuItem<'a> {
    text: &'a str,
    sub: Option<&'a str>,
    icon: Option<&'a str>,
    logo: Option<Provider>,
    color: Color32,
    checked: bool,
    arrow: bool,
    active: bool,
    enabled: bool,
}

impl<'a> MenuItem<'a> {
    pub fn new(text: &'a str) -> Self {
        MenuItem { text, sub: None, icon: None, logo: None, color: TEXT, checked: false, arrow: false, active: false, enabled: true }
    }
    pub fn icon(mut self, ic: &'a str) -> Self {
        self.icon = Some(ic);
        self
    }
    pub fn logo(mut self, p: Provider) -> Self {
        self.logo = Some(p);
        self
    }
    /// Вторая строка мелким шрифтом (переносится, если не влезает).
    pub fn sub(mut self, s: &'a str) -> Self {
        self.sub = Some(s);
        self
    }
    pub fn color(mut self, c: Color32) -> Self {
        self.color = c;
        self
    }
    pub fn danger(self) -> Self {
        self.color(BAD)
    }
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = on;
        self
    }
    pub fn arrow(mut self) -> Self {
        self.arrow = true;
        self
    }
    pub fn active(mut self, on: bool) -> Self {
        self.active = on;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let w = ui.available_width();
        let lead = 10.0 + if self.logo.is_some() { 20.0 + 9.0 } else if self.icon.is_some() { 16.0 + 9.0 } else { 0.0 };
        let right_pad = if self.checked || self.arrow { 30.0 } else { 12.0 };
        let max_w = (w - lead - right_pad).max(40.0);
        let sub_g = self.sub.map(|sub| {
            ui.fonts_mut(|f| {
                let mut job = LayoutJob::simple(sub.to_string(), FontId::proportional(11.5), FAINT, max_w);
                job.wrap.max_width = max_w;
                f.layout_job(job)
            })
        });
        let h = match &sub_g {
            Some(g) => (8.0 + 18.0 + 2.0 + g.size().y + 8.0).max(46.0),
            None => ROW_H,
        };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), if self.enabled { Sense::click() } else { Sense::hover() });
        if !ui.is_rect_visible(rect) {
            return resp;
        }
        let hot = self.enabled && (resp.hovered() || self.active);
        if hot {
            ui.painter().rect_filled(rect, 7, Color32::from_white_alpha(16));
        }
        if self.enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let col = if self.enabled { self.color } else { FAINT };
        let cy = rect.center().y;
        let mut x = rect.left() + 10.0;
        if let Some(p) = self.logo {
            theme::paint_badge(ui, Rect::from_center_size(egui::pos2(x + 10.0, cy), egui::vec2(20.0, 20.0)), p);
            x += 20.0 + 9.0;
        } else if let Some(ic) = self.icon {
            glyph(ui, egui::pos2(x + 8.0, cy), ic, 14.0, if self.color == TEXT { TEXT2 } else { col });
            x += 16.0 + 9.0;
        }
        match sub_g {
            Some(g) => {
                let top = rect.top() + 8.0;
                text_at(ui, x, top + 9.0, self.text, 14.0, col, max_w);
                ui.painter().galley(egui::pos2(x, top + 20.0), g, FAINT);
            }
            None => {
                text_at(ui, x, cy, self.text, 14.0, col, max_w);
            }
        }
        if self.checked {
            glyph(ui, egui::pos2(rect.right() - 16.0, cy), icon::CHECK, 12.0, TEXT);
        } else if self.arrow {
            glyph(ui, egui::pos2(rect.right() - 16.0, cy), icon::RIGHT, 10.0, FAINT);
        }
        resp
    }
}

/// Строка подменю в том же стиле, что `MenuItem`, раскрывается при наведении или клике.
pub fn submenu(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, text: &str, width: f32, content: impl FnOnce(&mut Ui)) {
    let key = ui.make_persistent_id(("submenu-open", salt));
    let open = ui.ctx().data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    let resp = MenuItem::new(text).color(TEXT2).arrow().active(open).show(ui);
    let inner = egui::containers::menu::SubMenu::new().show(ui, &resp, |ui| {
        menu_width(ui, width);
        content(ui);
    });
    ui.ctx().data_mut(|d| d.insert_temp(key, inner.is_some()));
}

/// Заголовок раздела внутри меню.
pub fn menu_header(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::hover());
    text_at(ui, rect.left() + 10.0, rect.center().y + 2.0, text, 11.5, FAINT, rect.width() - 20.0);
}

/// Тонкая линия между группами пунктов меню.
pub fn menu_sep(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(rect.left() + 6.0..=rect.right() - 6.0, rect.center().y, Stroke::new(1.0, BORDER));
}

// ---------- переключатель ----------

/// Выключатель в духе iOS в заданном прямоугольнике.
pub fn paint_switch(ui: &Ui, rect: Rect, t: f32, enabled: bool) {
    let off = Color32::from_rgb(0x45, 0x44, 0x40);
    let on = Color32::from_rgb(0xd4, 0xd3, 0xcd);
    let base = if t > 0.5 { on } else { off };
    let knob = if t > 0.5 { ON_ACCENT } else { Color32::from_rgb(0xc4, 0xc2, 0xba) };
    let a = if enabled { 1.0 } else { 0.45 };
    ui.painter().rect_filled(rect, CornerRadius::same((rect.height() / 2.0) as u8), base.gamma_multiply(a));
    let r = rect.height() / 2.0 - 2.5;
    let x = rect.left() + rect.height() / 2.0 + t * (rect.width() - rect.height());
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), r, knob.gamma_multiply(a));
}

/// Самостоятельный выключатель 38×22.
pub fn toggle_switch(ui: &mut Ui, on: &mut bool) -> Response {
    let enabled = ui.is_enabled();
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(38.0, 22.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    paint_switch(ui, rect, t, enabled);
    if enabled {
        hand(resp)
    } else {
        resp
    }
}

/// Строка с названием, коротким пояснением и выключателем справа. Нажатие в любом месте строки переключает.
pub fn switch_row(ui: &mut Ui, ic: &str, title: &str, desc: &str, on: &mut bool) -> Response {
    let w = ui.available_width();
    let has_ic = !ic.is_empty();
    let text_x = if has_ic { 10.0 + 16.0 + 9.0 } else { 10.0 };
    let text_w = (w - text_x - 62.0).max(40.0);
    let desc_g = ui.fonts_mut(|f| {
        let mut job = LayoutJob::simple(desc.to_string(), FontId::proportional(11.5), FAINT, text_w);
        job.wrap.max_width = text_w;
        f.layout_job(job)
    });
    let h = (10.0 + 19.0 + 2.0 + desc_g.size().y + 10.0).max(46.0);
    let (rect, mut resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 7, Color32::from_white_alpha(16));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let top = rect.top() + 10.0;
    if has_ic {
        glyph(ui, egui::pos2(rect.left() + 10.0 + 8.0, top + 9.5), ic, 14.0, if *on { ACCENT } else { TEXT2 });
    }
    text_at(ui, rect.left() + text_x, top + 9.5, title, 14.0, TEXT, text_w);
    ui.painter().galley(egui::pos2(rect.left() + text_x, top + 21.0), desc_g, FAINT);
    paint_switch(ui, Rect::from_center_size(egui::pos2(rect.right() - 12.0 - 19.0, rect.center().y), egui::vec2(38.0, 22.0)), t, true);
    resp
}

// ---------- кнопки ----------

/// Кнопка-значок без рамки: одинакового размера везде.
pub fn icon_button(ui: &mut Ui, ic: &str, hint: &str, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 26.0), Sense::click());
    if active {
        ui.painter().rect_filled(rect, 7, Color32::from_white_alpha(20));
        ui.painter().rect_stroke(rect, 7, Stroke::new(1.0, BORDER_HI), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 7, Color32::from_white_alpha(16));
    }
    glyph(ui, rect.center(), ic, 13.0, if resp.hovered() || active { TEXT } else { TEXT2 });
    hand(resp).on_hover_text(hint)
}

/// Что показывает «таблетка» поля ввода.
pub struct Pill<'a> {
    pub logo: Option<Provider>,
    pub icon: Option<&'a str>,
    pub text: &'a str,
    pub color: Color32,
    pub chevron: bool,
    pub enabled: bool,
    pub max_w: f32,
}

impl<'a> Pill<'a> {
    pub fn new(text: &'a str) -> Self {
        Pill { logo: None, icon: None, text, color: TEXT, chevron: true, enabled: true, max_w: 200.0 }
    }
    pub fn logo(mut self, p: Provider) -> Self {
        self.logo = Some(p);
        self
    }
    pub fn icon(mut self, ic: &'a str) -> Self {
        self.icon = Some(ic);
        self
    }
    pub fn color(mut self, c: Color32) -> Self {
        self.color = c;
        self
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
    pub fn max_w(mut self, w: f32) -> Self {
        self.max_w = w;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let pad = 10.0;
        let col = if self.enabled { self.color } else { FAINT };
        let mut lead = 0.0;
        if self.logo.is_some() {
            lead += 18.0 + 7.0;
        }
        if self.icon.is_some() {
            lead += 14.0 + 7.0;
        }
        let chev = if self.chevron { 7.0 + 9.0 } else { 0.0 };
        let g = layout(ui, self.text, 13.5, col, self.max_w - 2.0 * pad - lead - chev);
        let w = pad + lead + g.size().x + chev + pad;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, PILL_H), if self.enabled { Sense::click() } else { Sense::hover() });
        let hot = self.enabled && resp.hovered();
        ui.painter().rect_filled(rect, 10, if hot { CARD_HI } else { CARD });
        let cy = rect.center().y;
        let mut x = rect.left() + pad;
        if let Some(p) = self.logo {
            let a = if self.enabled { 1.0 } else { 0.5 };
            theme::paint_badge_alpha(ui, Rect::from_center_size(egui::pos2(x + 9.0, cy), egui::vec2(18.0, 18.0)), p, a);
            x += 18.0 + 7.0;
        }
        if let Some(ic) = self.icon {
            glyph(ui, egui::pos2(x + 7.0, cy), ic, 13.0, if self.enabled { TEXT2 } else { FAINT });
            x += 14.0 + 7.0;
        }
        let gw = g.size().x;
        ui.painter().galley(egui::pos2(x, cy - g.size().y / 2.0), g, col);
        if self.chevron {
            glyph(ui, egui::pos2(x + gw + 7.0 + 4.0, cy), icon::DOWN, 9.0, FAINT);
        }
        if self.enabled {
            hand(resp)
        } else {
            resp
        }
    }
}

/// Квадратная кнопка того же размера, что и «таблетки» (например «+»).
pub fn square_button(ui: &mut Ui, ic: &str, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(PILL_H, PILL_H), if enabled { Sense::click() } else { Sense::hover() });
    ui.painter().rect_filled(rect, 10, if enabled && resp.hovered() { CARD_HI } else { CARD });
    glyph(ui, rect.center(), ic, 14.0, if enabled { TEXT2 } else { FAINT });
    if enabled {
        hand(resp)
    } else {
        resp
    }
}

/// Основная кнопка (светло-нейтральная заливка, тёмный текст) одной высоты везде.
pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).color(if enabled { ON_ACCENT } else { FAINT })).fill(if enabled { ACCENT } else { CARD_HI }).corner_radius(9).min_size(egui::vec2(0.0, 30.0));
    let r = ui.add_enabled(enabled, b);
    if enabled {
        hand(r)
    } else {
        r
    }
}

/// Опасная кнопка (красная заливка) той же высоты.
pub fn danger_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).color(if enabled { Color32::WHITE } else { FAINT })).fill(if enabled { BAD } else { CARD_HI }).corner_radius(9).min_size(egui::vec2(0.0, 30.0));
    let r = ui.add_enabled(enabled, b);
    if enabled {
        hand(r)
    } else {
        r
    }
}

/// Обычная кнопка на плашке.
pub fn soft_button(ui: &mut Ui, text: &str) -> Response {
    hand(ui.add(egui::Button::new(egui::RichText::new(text).color(TEXT)).fill(CARD_HI).corner_radius(9).min_size(egui::vec2(0.0, 30.0))))
}

/// Обычная кнопка на плашке с возможностью отключить.
pub fn soft_button_enabled(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let b = egui::Button::new(egui::RichText::new(text).color(if enabled { TEXT } else { FAINT })).fill(CARD_HI).corner_radius(9).min_size(egui::vec2(0.0, 30.0));
    let r = ui.add_enabled(enabled, b);
    if enabled {
        hand(r)
    } else {
        r
    }
}

/// Чекбокс с рукой.
pub fn checkbox(ui: &mut Ui, on: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    hand(ui.checkbox(on, text))
}

/// Аккуратное поле поиска одной высоты (30px) со значком лупы и текстом строго по центру.
pub fn search_box(ui: &mut Ui, id: Id, text: &mut String, hint: &str, width: f32) -> Response {
    let h = PILL_H;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), Sense::hover());
    let focused = ui.memory(|m| m.has_focus(id));
    ui.painter().rect_filled(rect, 9, INPUT);
    ui.painter().rect_stroke(rect, 9, Stroke::new(1.0, if focused { BORDER_HI } else { BORDER }), egui::StrokeKind::Inside);
    glyph(ui, egui::pos2(rect.left() + 14.0, rect.center().y - 1.0), icon::SEARCH, 12.5, if focused { TEXT2 } else { FAINT });
    let inner = Rect::from_min_max(egui::pos2(rect.left() + 26.0, rect.top()), egui::pos2(rect.right() - 8.0, rect.bottom())).translate(egui::vec2(0.0, 0.5));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    child.add(
        egui::TextEdit::singleline(text)
            .id(id)
            .frame(Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(egui::Align2::LEFT_CENTER)
            .min_size(inner.size())
            .font(FontId::proportional(13.0))
            .hint_text(egui::RichText::new(hint).size(13.0).color(FAINT))
            .desired_width(inner.width()),
    )
}

/// Ровные ряды плашек-тегов без переноса слов по одной букве.
pub fn tag_flow(ui: &mut Ui, tags: &[(String, Option<String>)]) {
    let max_w = ui.available_width().max(120.0);
    let pad_x = 8.0;
    let chip_h = 22.0;
    let gap_x = 6.0;
    let gap_y = 6.0;
    let mut items: Vec<(Arc<egui::Galley>, f32, f32, f32, Option<&str>)> = Vec::with_capacity(tags.len());
    let (mut x, mut y) = (0.0_f32, 0.0_f32);
    for (label, tip) in tags {
        let g = layout(ui, label, 11.5, TEXT2, (max_w - 2.0 * pad_x).max(40.0));
        let w = (g.size().x + 2.0 * pad_x).min(max_w);
        if x > 0.0 && x + w > max_w {
            x = 0.0;
            y += chip_h + gap_y;
        }
        items.push((g, x, y, w, tip.as_deref()));
        x += w + gap_x;
    }
    let total_h = if items.is_empty() { 0.0 } else { y + chip_h };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(max_w, total_h), Sense::hover());
    for (g, ix, iy, w, tip) in items {
        let cr = Rect::from_min_size(egui::pos2(rect.left() + ix, rect.top() + iy), egui::vec2(w, chip_h));
        ui.painter().rect_filled(cr, 6, Color32::from_white_alpha(12));
        ui.painter().rect_stroke(cr, 6, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
        ui.painter().galley(egui::pos2(cr.left() + pad_x, cr.center().y - g.size().y / 2.0), g, TEXT2);
        if let Some(tip) = tip {
            if !tip.is_empty() && ui.rect_contains_pointer(cr) {
                ui.interact(cr, ui.make_persistent_id(("tag", tip, ix as i32, iy as i32)), Sense::hover()).on_hover_text(tip);
            }
        }
    }
}

// ---------- правка названия на месте ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Active,
    Save,
    Cancel,
}

/// Поле названия прямо в строке: Enter и щелчок мимо сохраняют, Esc отменяет.
/// `tries` — сколько кадров ещё просить фокус (меню, из которого начали, может его перехватить),
/// `selected` — текст уже выделен целиком.
pub fn inline_edit(ui: &mut Ui, id: Id, rect: Rect, text: &mut String, tries: &mut u8, selected: &mut bool, size: f32) -> Edit {
    if *tries > 0 && !*selected {
        *tries -= 1;
        ui.memory_mut(|m| m.request_focus(id));
        ui.ctx().request_repaint();
    }
    ui.painter().rect_filled(rect, 7, INPUT);
    ui.painter().rect_stroke(rect, 7, Stroke::new(1.0, BORDER_HI), egui::StrokeKind::Inside);
    let inner = rect.shrink2(egui::vec2(7.0, 0.0)).translate(egui::vec2(0.0, -1.5));
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    let out = egui::TextEdit::singleline(text)
        .id(id)
        .frame(Frame::NONE)
        .margin(egui::Margin::ZERO)
        .align(egui::Align2::LEFT_CENTER)
        .min_size(inner.size())
        .font(FontId::proportional(size))
        .desired_width(inner.width())
        .show(&mut child);
    if !*selected && out.response.has_focus() {
        *selected = true;
        let mut st = out.state.clone();
        st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()))));
        st.store(ui.ctx(), id);
    } else if out.response.lost_focus() {
        let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
        return if esc { Edit::Cancel } else { Edit::Save };
    }
    Edit::Active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_centers_visually_on_target_point() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 200.0))),
            ..Default::default()
        };
        let target = egui::pos2(100.0, 50.0);
        let mut out = ctx.run_ui(raw, |ui| {
            for (name, ic, size) in [("RIGHT", icon::RIGHT, 9.0), ("DOWN", icon::DOWN, 9.0), ("PLUS", icon::PLUS, 13.0), ("DOTS", icon::DOTS, 12.0)] {
                let g = ui.fonts_mut(|f| f.layout_no_wrap(ic.to_string(), FontId::proportional(size), TEXT));
                let pos = glyph_pos(&g, target);
                let visual_center = pos + g.mesh_bounds.center().to_vec2();
                assert!((visual_center.x - target.x).abs() < 0.01, "{name} x mismatch: {visual_center:?}");
                assert!((visual_center.y - target.y).abs() < 0.01, "{name} y mismatch: {visual_center:?}");
            }
        });
        out.textures_delta.clear();
    }

    #[test]
    fn code_blocks_split_and_copy_button_never_overlaps_code() {
        let md = "Выполни команду:\n```bash\nsudo pacman -S --noconfirm tailscale && sudo systemctl enable --now tailscaled && sudo tailscale up\n```\nГотово.";
        let chunks = split_code_blocks(md);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0], MdChunk::Text("Выполни команду:".into()));
        assert_eq!(
            chunks[1],
            MdChunk::Code {
                lang: "bash".into(),
                code: "sudo pacman -S --noconfirm tailscale && sudo systemctl enable --now tailscaled && sudo tailscale up".into(),
            }
        );
        assert_eq!(chunks[2], MdChunk::Text("Готово.".into()));

        // Проверяем в headless egui, что кнопка «Копировать» и текст кода не пересекаются по вертикали.
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(520.0, 300.0))),
            ..Default::default()
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut out = ctx.run_ui(raw, |ui| {
            show_markdown(ui, &mut cache, md);
        });
        let mut copy_rect = None;
        let mut code_rect = None;
        fn collect(shape: &egui::epaint::Shape, copy_r: &mut Option<Rect>, code_r: &mut Option<Rect>) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    let s = t.galley.text();
                    let r = Rect::from_min_size(t.pos, t.galley.size());
                    if s.contains("Копировать") || s.contains("Copy") {
                        *copy_r = Some(r);
                    } else if s.contains("sudo pacman") {
                        *code_r = Some(r);
                    }
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect(s, copy_r, code_r)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            collect(&cs.shape, &mut copy_rect, &mut code_rect);
        }
        out.textures_delta.clear();
        let (cr, tr) = (copy_rect.expect("copy button text"), code_rect.expect("code text"));
        assert!(!cr.intersects(tr), "copy button {cr:?} must not overlap code text {tr:?}");
        assert!(cr.bottom() <= tr.top(), "copy button should be in header above code: {cr:?} vs {tr:?}");
    }

    #[test]
    fn copy_icon_glyph_is_available_in_fonts() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut has_copy = false;
        let mut has_check = false;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|f| {
                let g_copy = f.layout_no_wrap("🗐".into(), FontId::proportional(14.0), TEXT);
                let g_check = f.layout_no_wrap("✔".into(), FontId::proportional(14.0), TEXT);
                let g_notdef = f.layout_no_wrap("\u{FFFF}".into(), FontId::proportional(14.0), TEXT);
                // Проверяем, что для 🗐 и ✔ нашёлся реальный глиф (а не запасной прямоугольник .notdef).
                let uv = |g: &egui::Galley| g.rows.first().and_then(|r| r.glyphs.first()).map(|gl| gl.uv_rect);
                has_copy = uv(&g_copy).is_some() && uv(&g_copy) != uv(&g_notdef);
                has_check = uv(&g_check).is_some() && uv(&g_check) != uv(&g_notdef);
            });
        });
        out.textures_delta.clear();
        assert!(has_copy, "🗐 (U+1F5D0) copy icon must resolve to a real glyph, not .notdef");
        assert!(has_check, "✔ (U+2714) check icon must resolve to a real glyph, not .notdef");
    }

    #[test]
    fn markdown_links_and_list_numbers_align_on_same_baseline() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 300.0))),
            ..Default::default()
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut out = ctx.run_ui(raw, |ui| {
            show_markdown(ui, &mut cache, "1. Б\n\n[widgets.rs](file:///tmp/widgets.rs): текст");
        });
        let mut positions: Vec<(String, f32)> = vec![];
        fn collect(shape: &egui::epaint::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::epaint::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos.y)),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            collect(&cs.shape, &mut positions);
        }
        out.textures_delta.clear();
        let y_of = |needle: &str| positions.iter().find(|(t, _)| t.contains(needle)).map(|(_, y)| *y);
        let (y_num, y_b) = (y_of("1.").unwrap(), y_of("Б").unwrap());
        let (y_link, y_colon) = (y_of("widgets.rs").unwrap(), y_of(":").unwrap());
        assert!((y_num - y_b).abs() < 1.0, "list number y={y_num} vs text y={y_b} ({positions:?})");
        assert!((y_link - y_colon).abs() < 1.0, "link y={y_link} vs colon y={y_colon} ({positions:?})");
    }

    #[test]
    fn markdown_table_wraps_inside_width_and_has_no_stripes() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(500.0, 600.0))),
            ..Default::default()
        };
        let md = "| Поле | Что это |\n|---|---|\n| Файл ключа | Путь к файлу AuthKey_XXXXXXXXXX.p8. Его скачивают в Apple Developer Portal один раз и больше не показывают |\n| Key ID | 10 символов, идентификатор этого ключа, он же в имени файла |\n";
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut used = Rect::NOTHING;
        let mut out = ctx.run_ui(raw, |ui| {
            let r = ui.scope(|ui| show_markdown(ui, &mut cache, md));
            used = r.response.rect;
        });
        out.textures_delta.clear();
        let mut pos: Vec<(String, egui::Pos2)> = vec![];
        fn collect_t(shape: &egui::epaint::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::epaint::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect_t(s, out)),
                _ => {}
            }
        }
        for cs in &out.shapes { collect_t(&cs.shape, &mut pos); }
        let x_of = |needle: &str| pos.iter().find(|(s, _)| s.contains(needle)).map(|(_, p)| p.x).unwrap_or(-1.0);
        let (xh, xb) = (x_of("Что это"), x_of("Путь"));
        assert!(xh > 0.0 && (xh - xb).abs() < 0.5, "cell text shifted: header x={xh}, body x={xb} ({pos:?})");
        assert!(used.height() > 150.0, "rows need vertical padding: {used:?}");
        let lines = out.shapes.iter().filter(|cs| matches!(cs.shape, egui::epaint::Shape::LineSegment { .. })).count();
        assert_eq!(lines, 3, "header + 2 rows = 3 separators, no trailing empty row");
        assert!(used.right() <= 500.0 + 1.0, "table overflows horizontally: {used:?}");
        assert!(used.height() > 90.0, "long cell should wrap onto several lines: {used:?}");
    }

    #[test]
    fn markdown_table_header_is_bolder_than_body() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(500.0, 400.0))),
            ..Default::default()
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut out = ctx.run_ui(raw, |ui| {
            show_markdown(ui, &mut cache, "| Описание |\n|---|\n| Описание |\n");
        });
        out.textures_delta.clear();
        let mut w: Vec<(f32, f32)> = vec![];
        fn grab(s: &egui::epaint::Shape, o: &mut Vec<(f32, f32)>) {
            match s {
                egui::epaint::Shape::Text(t) if t.galley.text() == "Описание" => o.push((t.pos.y, t.galley.size().x)),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|x| grab(x, o)),
                _ => {}
            }
        }
        for cs in &out.shapes { grab(&cs.shape, &mut w); }
        w.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].1 > w[1].1 + 1.0, "header width {} should exceed body width {} (bold)", w[0].1, w[1].1);
    }

    #[test]
    fn markdown_blockquote_inside_list_starts_on_own_line_without_overlapping() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(520.0, 400.0))),
            ..Default::default()
        };
        let md = "- **Получатель:** Иван Иванов\n- **Текст:**\n  > Слушай, пришли, пожалуйста, макет главной страницы до пятницы.\n- **Итог:** готово\n";
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut out = ctx.run_ui(raw, |ui| {
            show_markdown(ui, &mut cache, md);
        });
        out.textures_delta.clear();
        let mut texts: Vec<(String, Rect)> = vec![];
        let mut bars: Vec<[egui::Pos2; 2]> = vec![];
        fn grab(s: &egui::epaint::Shape, texts: &mut Vec<(String, Rect)>, bars: &mut Vec<[egui::Pos2; 2]>) {
            match s {
                egui::epaint::Shape::Text(t) => texts.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::epaint::Shape::LineSegment { points, .. } => bars.push(*points),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|x| grab(x, texts, bars)),
                _ => {}
            }
        }
        for cs in &out.shapes { grab(&cs.shape, &mut texts, &mut bars); }
        let label_r = texts.iter().find(|(t, _)| t.contains("Текст:")).unwrap().1;
        let quote_r = texts.iter().find(|(t, _)| t.contains("Слушай")).unwrap().1;
        let next_r = texts.iter().find(|(t, _)| t.contains("Итог:")).unwrap().1;
        assert!(!bars.is_empty(), "expected blockquote vertical bar: {bars:?}");
        let bar = bars[0];
        assert!(
            quote_r.top() >= label_r.bottom() - 1.0,
            "blockquote should start below 'Текст:' (label={label_r:?}, quote={quote_r:?}, bar={bar:?})"
        );
        assert!(
            bar[0].y >= label_r.bottom() - 1.0 && bar[0].x <= label_r.left() + 4.0,
            "blockquote bar overlaps label (label={label_r:?}, bar={bar:?})"
        );
        assert!(
            next_r.top() >= quote_r.bottom() - 1.0,
            "next list item should be below blockquote (quote={quote_r:?}, next={next_r:?})"
        );
    }

    #[test]
    fn chat_font_has_larger_line_height_than_ui_font() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut ui_h = 0.0;
        let mut chat_h = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|f| {
                ui_h = f.row_height(&FontId::proportional(15.0));
                chat_h = f.row_height(&FontId::new(15.0, theme::chat_font_family()));
            });
        });
        out.textures_delta.clear();
        assert!(
            chat_h >= ui_h + 3.0,
            "chat font row_height ({chat_h}) should be noticeably larger than UI font ({ui_h})"
        );
    }

    #[test]
    fn autolinks_bare_urls_without_breaking_code_or_links() {
        assert_eq!(
            autolink_bare_urls("Открывай в браузере: http://127.0.0.1:8788/"),
            "Открывай в браузере: <http://127.0.0.1:8788/>"
        );
        assert_eq!(
            autolink_bare_urls("См. (https://example.com/a(b))."),
            "См. (<https://example.com/a(b)>)."
        );
        // Встроенный код и готовые ссылки не трогаем.
        assert_eq!(
            autolink_bare_urls("`http://127.0.0.1:8788/` [http://a](http://a) <https://b>"),
            "`http://127.0.0.1:8788/` [http://a](http://a) <https://b>"
        );

        // В headless egui голый URL должен отрендериться цветом гиперссылки и открываться по клику.
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 200.0))),
            ..Default::default()
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut link_color = Color32::TRANSPARENT;
        let mut out = ctx.run_ui(raw, |ui| {
            link_color = ui.visuals().hyperlink_color;
            show_markdown(ui, &mut cache, "Открывай в браузере: http://127.0.0.1:8788/");
        });
        let mut link_rect: Option<Rect> = None;
        let mut found_colored_link = false;
        fn scan(shape: &egui::epaint::Shape, target: Color32, found: &mut bool, rect_out: &mut Option<Rect>) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    if t.galley.text().contains("http://127.0.0.1:8788/") {
                        *rect_out = Some(t.visual_bounding_rect());
                        if t.override_text_color == Some(target)
                            || t.fallback_color == target
                            || t.galley.job.sections.iter().any(|s| s.format.color == target)
                        {
                            *found = true;
                        }
                    }
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| scan(s, target, found, rect_out)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            scan(&cs.shape, link_color, &mut found_colored_link, &mut link_rect);
        }
        out.textures_delta.clear();
        assert!(found_colored_link, "bare URL must render with hyperlink color {link_color:?}");
        let center = link_rect.expect("URL rect").center();
        let down_in = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 200.0))),
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton { pos: center, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
            ],
            ..Default::default()
        };
        let mut out_down = ctx.run_ui(down_in, |ui| {
            show_markdown(ui, &mut cache, "Открывай в браузере: http://127.0.0.1:8788/");
        });
        out_down.textures_delta.clear();
        let up_in = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 200.0))),
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton { pos: center, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
            ],
            ..Default::default()
        };
        let mut out2 = ctx.run_ui(up_in, |ui| {
            show_markdown(ui, &mut cache, "Открывай в браузере: http://127.0.0.1:8788/");
        });
        let opened = out2.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::OpenUrl(u) if u.url == "http://127.0.0.1:8788/"));
        out2.textures_delta.clear();
        assert!(opened, "clicking bare URL must emit OpenUrl command: {:?}", out2.platform_output.commands);
    }

    #[test]
    fn runnable_shell_detection_and_interactive_code_block() {
        assert!(is_runnable_shell("bash", "echo hi"));
        assert!(is_runnable_shell("sh", "uname -a && uptime"));
        assert!(is_runnable_shell("", "sudo pacman -S --noconfirm tailscale"));
        assert!(is_runnable_shell("", "uvx pymobiledevice3 apps install /tmp/ipa2-Zwuf/MyAgents.ipa"));
        assert!(is_runnable_shell("", "$ uname -a && uptime"));
        assert_eq!(clean_shell_cmd("$ uname -a && uptime"), "uname -a && uptime");
        assert!(!is_runnable_shell("rust", "fn main() {}"));
        assert!(!is_runnable_shell("json", r#"{"a": 1}"#));
        assert!(!is_runnable_shell("", r#"{"a": 1}"#));
        assert!(!is_runnable_shell("", "fn main() {\n    println!(\"hi\");\n}"));

        // Интерактивный блок кода рисует кнопку «Запустить» в шапке и сохранённый мини-терминал снизу.
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(560.0, 360.0))),
            ..Default::default()
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut active = std::collections::HashMap::new();
        let mut saved = std::collections::HashMap::new();
        saved.insert(
            "0:f:0:0:0".to_string(),
            crate::store::CmdLog {
                command: "uname -a && uptime".into(),
                output: "Linux test 7.2.15\n".into(),
                exit_code: 0,
            },
        );
        let mut actions = Vec::new();
        let mut out = ctx.run_ui(raw, |ui| {
            let mut term = CodeTermCtx {
                chat_id: "c1",
                key_prefix: "0:f:0:0".into(),
                active: &mut active,
                saved: Some(&saved),
                actions: &mut actions,
            };
            show_markdown_interactive(ui, &mut cache, "```bash\nuname -a && uptime\n```", &mut term);
        });
        let mut has_rerun = false;
        let mut has_term_out = false;
        fn walk(shape: &egui::epaint::Shape, has_rerun: &mut bool, has_term_out: &mut bool) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    let s = t.galley.text();
                    if s.contains("Повторить") || s.contains("Re-run") {
                        *has_rerun = true;
                    }
                    if s.contains("Linux test 7.2.15") {
                        *has_term_out = true;
                    }
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| walk(s, has_rerun, has_term_out)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            walk(&cs.shape, &mut has_rerun, &mut has_term_out);
        }
        out.textures_delta.clear();
        assert!(has_rerun, "finished shell code block should show Re-run button");
        assert!(has_term_out, "saved mini-terminal output should be rendered below code block");
    }

    #[test]
    fn terminal_keys_map_to_pty_bytes() {
        use egui::{Event, Key, Modifiers};
        let key = |k, m| Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m };
        let (b, intr) = terminal_key_bytes(&[
            Event::Text("ab".into()),
            key(Key::Enter, Modifiers::NONE),
            key(Key::Backspace, Modifiers::NONE),
            key(Key::D, Modifiers::CTRL),
        ]);
        assert_eq!(b, b"ab\r\x7f\x04");
        assert!(!intr);
        let (b, intr) = terminal_key_bytes(&[Event::Copy]);
        assert!(b.is_empty() && intr);
    }

    #[test]
    fn inline_code_aligns_on_same_baseline_as_body_text() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 300.0))),
            ..Default::default()
        };
        let mut cache = egui_commonmark::CommonMarkCache::default();
        // Слова без выносных элементов (descenders): mesh_bounds.max.y = точная базовая линия.
        let md = "как так `scr` и вот\n\n- вот как `scr` и так";
        let mut out = ctx.run_ui(raw, |ui| {
            show_markdown(ui, &mut cache, md);
        });
        let mut baselines: Vec<(String, f32)> = vec![];
        fn collect(shape: &egui::epaint::Shape, out: &mut Vec<(String, f32)>) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    let b = t.galley.mesh_bounds;
                    if b.is_finite() && b.height() > 0.0 {
                        out.push((t.galley.text().to_string(), t.pos.y + b.max.y));
                    }
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            collect(&cs.shape, &mut baselines);
        }
        out.textures_delta.clear();
        // Первый абзац: «как так » и «scr» на одной базовой линии.
        let p_body = baselines.iter().find(|(t, _)| t.contains("как так")).map(|(_, y)| *y).unwrap();
        let p_code = baselines.iter().find(|(t, _)| t == "scr").map(|(_, y)| *y).unwrap();
        assert!(
            (p_body - p_code).abs() < 1.2,
            "paragraph inline code baseline drifted: body={p_body} vs code={p_code} ({baselines:?})"
        );
        // Пункт списка: «вот как » и второй «scr» на одной базовой линии.
        let l_body = baselines.iter().find(|(t, _)| t.contains("вот как")).map(|(_, y)| *y).unwrap();
        let l_code = baselines.iter().rfind(|(t, _)| t == "scr").map(|(_, y)| *y).unwrap();
        assert!(
            (l_body - l_code).abs() < 1.2,
            "list inline code baseline drifted: body={l_body} vs code={l_code} ({baselines:?})"
        );
    }

    #[test]
    fn chat_double_click_selects_word_and_triple_click_selects_paragraph() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let md = "Первый абзац с несколькими словами для проверки.\n\nВторой абзац другой.";
        let screen = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(520.0, 220.0));
        let mut t = 0.0_f64;
        let mut run_frame = |events: Vec<egui::Event>, t: f64| {
            let raw = egui::RawInput { screen_rect: Some(screen), events, time: Some(t), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let vp = ui.clip_rect();
                    egui_commonmark::chat_select::begin_frame(ui, "chat-dbl", vp);
                    ui.style_mut().interaction.selectable_labels = false;
                    show_markdown(ui, &mut cache, md);
                    egui_commonmark::chat_select::end_frame(ui);
                });
            });
            out.textures_delta.clear();
        };
        run_frame(vec![], t);
        let pos = egui::pos2(110.0, 14.0);
        let btn = |pressed: bool| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let mut click = |run_frame: &mut dyn FnMut(Vec<egui::Event>, f64), t: &mut f64| {
            run_frame(vec![egui::Event::PointerMoved(pos), btn(true)], *t);
            *t += 0.05;
            run_frame(vec![btn(false)], *t);
            *t += 0.12;
        };
        click(&mut run_frame, &mut t);
        assert!(egui_commonmark::chat_select::selected_text(&ctx).is_none(), "single click must not select");
        click(&mut run_frame, &mut t);
        let word = egui_commonmark::chat_select::selected_text(&ctx).expect("double click must select a word");
        assert!(!word.trim().contains(' ') && !word.trim().is_empty(), "double click must select one word, got {word:?}");
        click(&mut run_frame, &mut t);
        let para = egui_commonmark::chat_select::selected_text(&ctx).expect("triple click must select the paragraph");
        assert!(para.contains("Первый абзац") && para.contains("проверки") && !para.contains("Второй"), "triple click must select the paragraph, got {para:?}");
    }

    #[test]
    fn chat_selection_survives_offscreen_scroll_and_copies_full_range() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let md: String = (1..=25)
            .map(|i| format!("Абзац номер {i} с кодом `item_{i}` для проверки выделения."))
            .collect::<Vec<_>>()
            .join("\n\n");

        let screen = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(520.0, 220.0));
        let mut run_frame = |events: Vec<egui::Event>, scroll_y: f32| {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::ScrollArea::vertical()
                    .vertical_scroll_offset(scroll_y)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let vp = ui.clip_rect();
                        egui_commonmark::chat_select::begin_frame(ui, "chat-test", vp);
                        ui.style_mut().interaction.selectable_labels = false;
                        show_markdown(ui, &mut cache, &md);
                        egui_commonmark::chat_select::end_frame(ui);
                    });
            });
            out.textures_delta.clear();
            out.platform_output.commands
        };

        // Кадр 1: начальный рендер (scroll_y = 0).
        run_frame(vec![], 0.0);

        // Кадр 2: нажимаем ЛКМ в начале 1-го абзаца.
        let start_pos = egui::pos2(12.0, 14.0);
        run_frame(
            vec![
                egui::Event::PointerMoved(start_pos),
                egui::Event::PointerButton {
                    pos: start_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            0.0,
        );

        // Кадр 3: прокручиваем вниз так, чтобы 1-й абзац ушёл далеко за экран, и тянем к концу.
        let end_pos = egui::pos2(460.0, 190.0);
        run_frame(vec![egui::Event::PointerMoved(end_pos)], 900.0);

        // Кадр 4: отпускаем кнопку мыши, оставаясь прокрученными внизу.
        run_frame(
            vec![
                egui::Event::PointerMoved(end_pos),
                egui::Event::PointerButton {
                    pos: end_pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            900.0,
        );
        assert!(egui_commonmark::chat_select::has_selection(&ctx), "selection must survive scrolling start off-screen");

        // Кадр 5: Ctrl+C — копирует весь диапазон, включая ушедший за экран 1-й абзац.
        let cmds = run_frame(vec![egui::Event::Copy], 900.0);
        let copied = cmds.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        });
        let copied = copied.expect("Ctrl+C must emit CopyText command");
        assert!(copied.contains("Абзац номер 1"), "copied text lost off-screen start: {copied:?}");
        assert!(copied.contains("item_1"), "copied text lost inline code: {copied:?}");
        assert!(copied.contains("Абзац номер 20"), "copied text lost bottom paragraphs: {copied:?}");
    }

    #[test]
    fn link_click_still_opens_url_inside_chat_select() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let md = "Ссылка: [сайт](https://example.com/test)";
        let screen = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 120.0));

        let mut link_center: Option<egui::Pos2> = None;
        let mut out1 = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            let vp = ui.clip_rect();
            egui_commonmark::chat_select::begin_frame(ui, "chat-link", vp);
            ui.style_mut().interaction.selectable_labels = false;
            show_markdown(ui, &mut cache, md);
            egui_commonmark::chat_select::end_frame(ui);
        });
        fn find_link(shape: &egui::epaint::Shape, out: &mut Option<egui::Pos2>) {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.text().contains("сайт") => {
                    *out = Some(t.visual_bounding_rect().center());
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| find_link(s, out)),
                _ => {}
            }
        }
        for cs in &out1.shapes {
            find_link(&cs.shape, &mut link_center);
        }
        out1.textures_delta.clear();
        let pos = link_center.expect("link text must be painted");

        let mut run_ev = |events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(
                egui::RawInput { screen_rect: Some(screen), events, ..Default::default() },
                |ui| {
                    let vp = ui.clip_rect();
                    egui_commonmark::chat_select::begin_frame(ui, "chat-link", vp);
                    ui.style_mut().interaction.selectable_labels = false;
                    show_markdown(ui, &mut cache, md);
                    egui_commonmark::chat_select::end_frame(ui);
                },
            );
            out.textures_delta.clear();
            out.platform_output.commands
        };
        run_ev(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        let cmds = run_ev(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ]);
        let opened = cmds.iter().any(|c| matches!(c, egui::OutputCommand::OpenUrl(u) if u.url == "https://example.com/test"));
        assert!(opened, "clicking link inside chat_select must emit OpenUrl: {cmds:?}");
    }

    #[test]
    fn chat_copy_works_with_focus_elsewhere_and_popup_closes_cleanly() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let md = "Привет мир проверка копирования";
        let screen = Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(500.0, 220.0));
        let mut composer = String::new();
        let te_id = Id::unique("test-composer");
        let popup_id = Id::unique("test-sel-popup");
        let pos_id = popup_id.with("pos");

        let mut run = |events: Vec<egui::Event>, force_focus_te: bool| {
            let mut out = ctx.run_ui(
                egui::RawInput { screen_rect: Some(screen), events, ..Default::default() },
                |ui| {
                    let te = ui.add(egui::TextEdit::singleline(&mut composer).id(te_id));
                    if force_focus_te {
                        te.request_focus();
                    }
                    let vp = ui.available_rect_before_wrap();
                    egui_commonmark::chat_select::begin_frame(ui, "chat-copy-focus", vp);
                    ui.style_mut().interaction.selectable_labels = false;
                    show_markdown(ui, &mut cache, md);
                    egui_commonmark::chat_select::end_frame(ui);
                    let mut rc = None;
                    if egui_commonmark::chat_select::has_selection(ui.ctx()) {
                        rc = ui.input(|i| if i.pointer.secondary_clicked() { i.pointer.interact_pos() } else { None });
                        if let Some(p) = rc {
                            ui.ctx().data_mut(|d| d.insert_temp(pos_id, p));
                            egui::Popup::open_id(ui.ctx(), popup_id);
                        }
                    } else {
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                    if egui::Popup::is_id_open(ui.ctx(), popup_id) {
                        if let Some(p) = ui.ctx().data(|d| d.get_temp::<egui::Pos2>(pos_id)) {
                            egui::Popup::new(popup_id, ui.ctx().clone(), egui::PopupAnchor::Position(p), ui.layer_id())
                                .open_memory(rc.map(|_| egui::SetOpenCommand::Bool(true)))
                                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                                .show(|ui| {
                                    let _ = ui.button("Копировать");
                                });
                        }
                    }
                },
            );
            out.textures_delta.clear();
            out.platform_output.commands
        };

        // 1. Первый кадр: выделяем текст перетягиванием.
        run(vec![], false);
        let p0 = egui::pos2(2.0, 40.0);
        let p1 = egui::pos2(260.0, 40.0);
        run(vec![
            egui::Event::PointerMoved(p0),
            egui::Event::PointerButton { pos: p0, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ], false);
        run(vec![
            egui::Event::PointerMoved(p1),
            egui::Event::PointerButton { pos: p1, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ], false);
        assert!(egui_commonmark::chat_select::has_selection(&ctx));

        // 2. Даже если фокус на пустом TextEdit, Ctrl+C (и физический Key::C) копирует выделенный текст чата.
        let cmds = run(vec![egui::Event::Copy], true);
        let copied = cmds.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        });
        assert!(copied.as_deref().is_some_and(|s| s.contains("мир проверка")), "must copy chat selection even when empty composer has focus: {copied:?}");

        // 3. Правый клик открывает меню «Копировать», клик снаружи закрывает его (не зависает).
        let rc_pos = egui::pos2(120.0, 40.0);
        run(vec![
            egui::Event::PointerMoved(rc_pos),
            egui::Event::PointerButton { pos: rc_pos, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE },
        ], false);
        run(vec![
            egui::Event::PointerMoved(rc_pos),
            egui::Event::PointerButton { pos: rc_pos, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE },
        ], false);
        assert!(egui::Popup::is_id_open(&ctx, popup_id), "popup must open on right click");

        let outside = egui::pos2(450.0, 180.0);
        run(vec![
            egui::Event::PointerMoved(outside),
            egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ], false);
        run(vec![
            egui::Event::PointerMoved(outside),
            egui::Event::PointerButton { pos: outside, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ], false);
        assert!(!egui::Popup::is_id_open(&ctx, popup_id), "popup must close on outside click");
    }
}

/// Мерцающая заглушка на месте текста, который ещё не готов (как у названия нового чата в Claude):
/// полупрозрачная плашка и светлая полоса, бегущая слева направо.
pub fn shimmer(ui: &Ui, p: &egui::Painter, rect: egui::Rect, rounding: u8) {
    p.rect_filled(rect, rounding, Color32::from_white_alpha(14));
    let t = ui.input(|i| i.time) as f32;
    let period = 1.6;
    let phase = (t % period) / period;
    let band = (rect.width() * 0.45).max(30.0);
    let x = rect.left() - band + phase * (rect.width() + band);
    let clipped = p.with_clip_rect(rect);
    let steps = 14;
    for i in 0..steps {
        let u = i as f32 / steps as f32;
        let a = ((u * std::f32::consts::PI).sin() * 18.0) as u8;
        let seg = egui::Rect::from_min_max(egui::pos2(x + u * band, rect.top()), egui::pos2(x + (u + 1.0 / steps as f32) * band + 0.5, rect.bottom()));
        clipped.rect_filled(seg, 0, Color32::from_white_alpha(a));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}
