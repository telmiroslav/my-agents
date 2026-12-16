//! Картинки и файлы в тексте ответа. У CLI без терминала нет инструмента
//! «отправить файл пользователю», поэтому агентам велено ссылаться на файлы
//! в тексте: `![подпись](/абсолютный/путь.png)`, `[имя](/путь/файл)` или просто
//! путь отдельной строкой. Здесь такие места находятся и превращаются
//! в настоящие картинки и файлы (только если файл существует).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub enum Seg {
    /// Обычный markdown.
    Md(String),
    /// Подряд идущие файлы (пути) с подписями.
    Files { paths: Vec<String>, captions: Vec<String> },
}

/// Кэш проверок `is_file()` на 3 секунды, чтобы прокрутка не делала сотни stat-вызовов в секунду.
pub fn is_file_cached(path: &Path) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (bool, Instant)>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap();
    let now = Instant::now();
    if let Some(&(ok, at)) = g.get(path) {
        if now.duration_since(at) < Duration::from_secs(3) {
            return ok;
        }
    }
    if g.len() > 2048 {
        g.clear();
    }
    let ok = path.is_file();
    g.insert(path.to_path_buf(), (ok, now));
    ok
}

/// Кладёт картинку в буфер обмена как PNG (Wayland: `wl-copy`), чтобы её можно было вставить в другие программы.
pub fn copy_image(path: &Path) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let is_png = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png"));
    let png = if is_png {
        std::fs::read(path).map_err(|e| e.to_string())?
    } else {
        let img = image::open(path).map_err(|e| e.to_string())?;
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        buf.into_inner()
    };
    let mut child = Command::new("wl-copy").args(["--type", "image/png"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("wl-copy: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(&png).map_err(|e| e.to_string())?;
    }
    // wl-copy сам уходит в фон и держит буфер, пока его не заменят.
    let st = child.wait().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err("wl-copy".into())
    }
}

pub enum Thumb {
    Loading,
    Ready(egui::TextureHandle, egui::Vec2),
    Failed,
}

enum ThumbSlot {
    Loading,
    Ready(egui::TextureHandle, egui::Vec2),
    Failed,
}

struct DecodedThumb {
    path: String,
    img: Option<egui::ColorImage>,
}

struct ThumbCache {
    slots: HashMap<String, ThumbSlot>,
    queued: HashSet<String>,
    req_tx: mpsc::Sender<(String, egui::Context)>,
    res_rx: mpsc::Receiver<DecodedThumb>,
}

impl ThumbCache {
    fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<(String, egui::Context)>();
        let (res_tx, res_rx) = mpsc::channel::<DecodedThumb>();
        std::thread::spawn(move || {
            while let Ok((path, ctx)) = req_rx.recv() {
                let img = decode_thumb(&path, 440);
                let _ = res_tx.send(DecodedThumb { path, img });
                ctx.request_repaint();
            }
        });
        ThumbCache { slots: HashMap::new(), queued: HashSet::new(), req_tx, res_rx }
    }

    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(d) = self.res_rx.try_recv() {
            self.queued.remove(&d.path);
            match d.img {
                Some(ci) => {
                    let size = egui::vec2(ci.width() as f32, ci.height() as f32);
                    let tex = ctx.load_texture(format!("thumb:{}", d.path), ci, egui::TextureOptions::LINEAR);
                    self.slots.insert(d.path, ThumbSlot::Ready(tex, size));
                }
                None => {
                    self.slots.insert(d.path, ThumbSlot::Failed);
                }
            }
        }
    }
}

fn decode_thumb(path: &str, max_side: u32) -> Option<egui::ColorImage> {
    let img = image::open(path).ok()?;
    let (w, h) = (img.width(), img.height());
    let resized = if w > max_side || h > max_side {
        img.resize(max_side, max_side, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = resized.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// Уменьшенная превью-текстура картинки: декодируется в фоне один раз, чтобы чат не лагал при прокрутке.
pub fn thumb_texture(ctx: &egui::Context, path: &str) -> Thumb {
    static CACHE: OnceLock<Mutex<ThumbCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(ThumbCache::new()));
    let mut g = cache.lock().unwrap();
    g.drain(ctx);
    match g.slots.get(path) {
        Some(ThumbSlot::Ready(tex, sz)) => Thumb::Ready(tex.clone(), *sz),
        Some(ThumbSlot::Failed) => Thumb::Failed,
        Some(ThumbSlot::Loading) => Thumb::Loading,
        None => {
            if g.slots.len() > 256 {
                g.slots.clear();
            }
            g.slots.insert(path.to_string(), ThumbSlot::Loading);
            if g.queued.insert(path.to_string()) {
                let _ = g.req_tx.send((path.to_string(), ctx.clone()));
            }
            Thumb::Loading
        }
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Путь к существующему локальному файлу из ссылки, иначе None.
pub fn resolve(target: &str) -> Option<String> {
    let mut t = target.trim().trim_matches(|c| c == '<' || c == '>').trim();
    // «путь "подсказка"» — отбрасываем подсказку, если с ней путь не находится.
    let full = |t: &str| -> Option<String> {
        let t = t.strip_prefix("file://").unwrap_or(t);
        let t = percent_decode(t);
        let p = if let Some(rest) = t.strip_prefix("~/") { crate::config::home().join(rest) } else { Path::new(&t).to_path_buf() };
        (p.is_absolute() && is_file_cached(&p)).then(|| p.to_string_lossy().into_owned())
    };
    if let Some(p) = full(t) {
        return Some(p);
    }
    if let Some(i) = t.find(" \"").or_else(|| t.find(" '")) {
        t = t[..i].trim();
        return full(t);
    }
    None
}

/// Картинки `![подпись](путь)` в строке: (начало, конец, подпись, путь).
fn images_in(line: &str) -> Vec<(usize, usize, String, String)> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = line[from..].find("![").map(|x| x + from) {
        let Some(mid) = line[i..].find("](").map(|x| x + i) else { break };
        let Some(end) = line[mid..].find(')').map(|x| x + mid) else { break };
        let caption = line[i + 2..mid].to_string();
        let target = line[mid + 2..end].to_string();
        if let Some(path) = resolve(&target) {
            out.push((i, end + 1, caption, path));
        }
        from = end + 1;
    }
    out
}

/// Вся строка — ссылка `[имя](путь)` или голый путь (в обратных кавычках, в списке).
fn standalone(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(t).trim();
    if t.starts_with('[') && t.ends_with(')') {
        let mid = t.find("](")?;
        let path = resolve(&t[mid + 2..t.len() - 1])?;
        return Some((t[1..mid].to_string(), path));
    }
    let bare = t.trim_matches('`').trim_matches('"').trim_matches('\'').trim_end_matches(['.', ',', ';']);
    if bare.starts_with('/') || bare.starts_with("~/") || bare.starts_with("file://") {
        return resolve(bare).map(|p| (String::new(), p));
    }
    None
}

pub fn split_media(text: &str) -> Vec<Seg> {
    // Быстрый выход: ни картинок, ни путей.
    if !text.contains("![") && !text.contains('/') && !text.contains("](") {
        return vec![Seg::Md(text.to_string())];
    }
    let mut out: Vec<Seg> = vec![];
    let mut md = String::new();
    let mut fence = false;
    let push_files = |out: &mut Vec<Seg>, md: &mut String, path: String, caption: String| {
        if !md.trim().is_empty() {
            out.push(Seg::Md(std::mem::take(md)));
        } else {
            md.clear();
        }
        match out.last_mut() {
            Some(Seg::Files { paths, captions }) => {
                paths.push(path);
                captions.push(caption);
            }
            _ => out.push(Seg::Files { paths: vec![path], captions: vec![caption] }),
        }
    };
    for line in text.split('\n') {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fence = !fence;
            md.push_str(line);
            md.push('\n');
            continue;
        }
        if fence {
            md.push_str(line);
            md.push('\n');
            continue;
        }
        let imgs = images_in(line);
        if !imgs.is_empty() {
            // Текст строки без картинок остаётся markdown, картинки идут следом.
            let mut rest = String::new();
            let mut last = 0;
            for (s, e, _, _) in &imgs {
                rest.push_str(&line[last..*s]);
                last = *e;
            }
            rest.push_str(&line[last..]);
            if !rest.trim().is_empty() {
                md.push_str(&rest);
                md.push('\n');
            }
            for (_, _, cap, path) in imgs {
                push_files(&mut out, &mut md, path, cap);
            }
            continue;
        }
        if let Some((cap, path)) = standalone(line) {
            push_files(&mut out, &mut md, path, cap);
            continue;
        }
        // Пустая строка между двумя блоками файлов не разрывает их.
        if line.trim().is_empty() && md.trim().is_empty() && matches!(out.last(), Some(Seg::Files { .. })) {
            continue;
        }
        md.push_str(line);
        md.push('\n');
    }
    if !md.trim().is_empty() {
        out.push(Seg::Md(md));
    }
    if out.is_empty() {
        out.push(Seg::Md(String::new()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_images_links_and_bare_paths() {
        let dir = std::env::temp_dir().join(format!("my-agents-media-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("кот 1.png");
        let pdf = dir.join("report.pdf");
        std::fs::write(&png, b"x").unwrap();
        std::fs::write(&pdf, b"x").unwrap();
        let (png_s, pdf_s) = (png.to_string_lossy().to_string(), pdf.to_string_lossy().to_string());

        let t = format!("Вот скриншот:\n\n![Главная]({png_s})\n\nИ отчёт:\n[отчёт]({pdf_s})\nГотово.");
        let segs = split_media(&t);
        assert_eq!(segs.len(), 5, "{segs:?}");
        assert!(matches!(&segs[1], Seg::Files { paths, captions } if paths == &[png_s.clone()] && captions == &["Главная".to_string()]));
        assert!(matches!(&segs[3], Seg::Files { paths, .. } if paths == &[pdf_s.clone()]));

        // голый путь и file:// с %20
        let segs = split_media(&format!("`{png_s}`"));
        assert!(matches!(&segs[0], Seg::Files { paths, .. } if paths == &[png_s.clone()]));
        let enc = format!("![x](file://{})", png_s.replace(' ', "%20"));
        assert!(matches!(&split_media(&enc)[0], Seg::Files { .. }));

        // несуществующий файл, ссылки в сети и код остаются текстом
        let t = "![x](/no/such/file.png)\n![y](https://example.com/a.png)\n```\n/etc/hostname\n```";
        let segs = split_media(t);
        assert_eq!(segs.len(), 1);
        assert!(matches!(&segs[0], Seg::Md(m) if m.contains("no/such") && m.contains("https://")));

        // картинка посреди предложения
        let segs = split_media(&format!("Смотри ![ам]({png_s}) тут"));
        assert!(matches!(&segs[0], Seg::Md(m) if m.trim() == "Смотри  тут"));
        assert!(matches!(&segs[1], Seg::Files { .. }));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
