//! Встроенный просмотр и редактирование файлов: код, текст, Markdown, DOCX,
//! таблицы (XLSX/CSV/TSV), PDF, картинки, видео и аудио — прямо рядом с чатом.

use super::chat::file_icon;
use super::picker::fmt_size;
use super::theme::{icon, *};
use super::widgets::{self, hand, icon_button, soft_button};
use crate::i18n::t;
use egui::{Align, Color32, FontId, Frame, Key, Layout, Margin, Modifiers, RichText, Sense, Stroke, Ui};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum MdMode {
    Preview,
    Edit,
    Split,
}

enum Doc {
    Code {
        text: String,
        original: String,
        lang: String,
        wrap: bool,
    },
    Markdown {
        text: String,
        original: String,
        mode: MdMode,
    },
    Docx {
        text: String,
        original: String,
        mode: MdMode,
    },
    Sheet {
        sheets: Vec<(String, Vec<Vec<String>>)>,
        active: usize,
        is_xlsx: bool,
        delim: char,
    },
    Pdf {
        pages: Vec<String>,
        page: usize,
        edit_text: String,
        editing: bool,
        page_imgs: Vec<PathBuf>,
        zoom: f32,
    },
    Image {
        zoom: f32,
        tex: Option<egui::TextureHandle>,
        dims: Option<[u32; 2]>,
        bytes: u64,
    },
    Video(Box<VideoDoc>),
    Audio(Box<AudioDoc>),
    Binary {
        bytes: u64,
        ext: String,
    },
    Error(String),
}

struct MediaInfo {
    duration: f64,
    width: u32,
    height: u32,
    fps: f64,
    has_audio: bool,
}

/// Очередь декодированных кадров (pts в секундах медиа). Поток ffmpeg кладёт кадры
/// заранее, а показываются они по часам в `poll_frames` — так нет рывков от таймеров потока.
struct VideoFrameBuf {
    queue: std::collections::VecDeque<(f64, Vec<u8>)>,
    ended: bool,
}

/// Сколько кадров декодер может держать про запас.
const FRAME_QUEUE: usize = 5;

struct PlaySession {
    stop: Arc<AtomicBool>,
    ffmpeg_pid: Arc<AtomicU32>,
    audio: Option<Child>,
    buf: Arc<Mutex<VideoFrameBuf>>,
    /// Начало отсчёта часов — момент прихода первого кадра (а не запуска ffmpeg).
    clock0: Option<Instant>,
    start_pos: f64,
}

impl PlaySession {
    fn stop_audio(&mut self) {
        if let Some(mut ch) = self.audio.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
    }

    fn kill_all(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let pid = self.ffmpeg_pid.swap(0, Ordering::SeqCst);
        if pid > 0 {
            unsafe {
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
        }
        self.stop_audio();
    }
}

impl Drop for PlaySession {
    fn drop(&mut self) {
        self.kill_all();
    }
}

struct VideoDoc {
    path: PathBuf,
    bytes: u64,
    duration: f64,
    orig_w: u32,
    orig_h: u32,
    fps: f64,
    has_audio: bool,
    play_w: u32,
    play_h: u32,
    pos: f64,
    playing: bool,
    muted: bool,
    volume: f32,
    speed: f64,
    tex: Option<egui::TextureHandle>,
    preview_gen: Arc<AtomicU64>,
    pending_preview: Arc<Mutex<Option<(u64, Vec<u8>)>>>,
    session: Option<PlaySession>,
    dragging_seek: bool,
    was_playing_before_drag: bool,
    ffmpeg_ok: bool,
}

impl VideoDoc {
    fn new(path: PathBuf, bytes: u64) -> Self {
        let info = probe_media(&path);
        let (orig_w, orig_h, duration, fps, has_audio, ffmpeg_ok) = match info {
            Some(i) => (i.width.max(2), i.height.max(2), i.duration.max(0.0), i.fps.clamp(1.0, 60.0), i.has_audio, true),
            None => (640, 360, 0.0, 24.0, false, false),
        };
        let (play_w, play_h) = scaled_video_size(orig_w, orig_h, 1280, 900);
        let v = Self {
            path,
            bytes,
            duration,
            orig_w,
            orig_h,
            fps,
            has_audio,
            play_w,
            play_h,
            pos: 0.0,
            playing: false,
            muted: false,
            volume: 1.0,
            speed: 1.0,
            tex: None,
            preview_gen: Arc::new(AtomicU64::new(0)),
            pending_preview: Arc::new(Mutex::new(None)),
            session: None,
            dragging_seek: false,
            was_playing_before_drag: false,
            ffmpeg_ok,
        };
        if v.ffmpeg_ok {
            v.request_preview_frame(0.0);
        }
        v
    }

    fn stop(&mut self) {
        if let Some(mut s) = self.session.take() {
            s.kill_all();
        }
        self.playing = false;
    }

    fn request_preview_frame(&self, at_sec: f64) {
        let gen = self.preview_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let path = self.path.clone();
        let w = self.play_w;
        let h = self.play_h;
        let dst = self.pending_preview.clone();
        let gen_ref = self.preview_gen.clone();
        let frame_bytes = (w as usize) * (h as usize) * 4;
        std::thread::spawn(move || {
            let out = Command::new("ffmpeg")
                .args([
                    "-v", "error",
                    "-ss", &format!("{at_sec:.3}"),
                    "-i",
                ])
                .arg(&path)
                .args([
                    "-frames:v", "1",
                    "-vf", &format!("scale={w}:{h}"),
                    "-f", "rawvideo",
                    "-pix_fmt", "rgba",
                    "-",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .output();
            if gen_ref.load(Ordering::SeqCst) != gen {
                return;
            }
            if let Ok(o) = out {
                if o.stdout.len() == frame_bytes {
                    if let Ok(mut g) = dst.lock() {
                        *g = Some((gen, o.stdout));
                    }
                }
            }
        });
    }

    fn seek_to(&mut self, target_sec: f64) {
        let clamped = if self.duration > 0.0 { target_sec.clamp(0.0, self.duration) } else { target_sec.max(0.0) };
        self.pos = clamped;
        if self.playing {
            self.start_play(clamped);
        } else {
            self.request_preview_frame(clamped);
        }
    }

    fn cycle_speed(&mut self) {
        const SPEEDS: [f64; 5] = [1.0, 1.25, 1.5, 2.0, 0.5];
        let idx = SPEEDS.iter().position(|&s| (s - self.speed).abs() < 0.01).unwrap_or(0);
        self.speed = SPEEDS[(idx + 1) % SPEEDS.len()];
        if self.playing {
            let p = self.pos;
            self.start_play(p);
        }
    }

    fn start_play(&mut self, from_sec: f64) {
        self.stop();
        if !self.ffmpeg_ok {
            return;
        }
        let start_pos = if self.duration > 0.2 && from_sec >= self.duration - 0.15 {
            0.0
        } else {
            from_sec.max(0.0)
        };
        self.pos = start_pos;
        let play_fps = self.fps.clamp(12.0, 30.0);
        let speed = self.speed;
        let w = self.play_w;
        let h = self.play_h;
        let frame_bytes = (w as usize) * (h as usize) * 4;
        let stop = Arc::new(AtomicBool::new(false));
        let ffmpeg_pid = Arc::new(AtomicU32::new(0));
        let buf = Arc::new(Mutex::new(VideoFrameBuf { queue: Default::default(), ended: false }));

        let audio = if self.has_audio && !self.muted && self.volume > 0.01 {
            spawn_audio_player(&self.path, start_pos, self.volume, speed)
        } else {
            None
        };

        let path = self.path.clone();
        let stop_t = stop.clone();
        let pid_t = ffmpeg_pid.clone();
        let buf_t = buf.clone();
        std::thread::spawn(move || {
            let child = Command::new("ffmpeg")
                .args([
                    "-v", "error",
                    "-ss", &format!("{start_pos:.3}"),
                    "-i",
                ])
                .arg(&path)
                .args([
                    "-vf", &format!("fps={play_fps:.3},scale={w}:{h}:flags=fast_bilinear"),
                    "-f", "rawvideo",
                    "-pix_fmt", "rgba",
                    "-",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            let Ok(mut ch) = child else {
                if let Ok(mut g) = buf_t.lock() {
                    g.ended = true;
                }
                return;
            };
            pid_t.store(ch.id(), Ordering::SeqCst);
            let Some(mut stdout) = ch.stdout.take() else {
                let _ = ch.kill();
                let _ = ch.wait();
                return;
            };
            let mut frame_idx: u64 = 0;
            loop {
                if stop_t.load(Ordering::Relaxed) {
                    break;
                }
                // Очередь полна — ждём, пока плеер заберёт кадры (ffmpeg встанет на полном пайпе).
                let full = buf_t.lock().map(|g| g.queue.len() >= FRAME_QUEUE).unwrap_or(false);
                if full {
                    std::thread::sleep(Duration::from_millis(3));
                    continue;
                }
                let mut raw = vec![0u8; frame_bytes];
                if stdout.read_exact(&mut raw).is_err() {
                    break;
                }
                if stop_t.load(Ordering::Relaxed) {
                    break;
                }
                let pos_sec = start_pos + (frame_idx as f64) / play_fps;
                if let Ok(mut g) = buf_t.lock() {
                    g.queue.push_back((pos_sec, raw));
                }
                frame_idx += 1;
            }
            pid_t.store(0, Ordering::SeqCst);
            let _ = ch.kill();
            let _ = ch.wait();
            if let Ok(mut g) = buf_t.lock() {
                g.ended = true;
            }
        });

        self.session = Some(PlaySession { stop, ffmpeg_pid, audio, buf, clock0: None, start_pos });
        self.playing = true;
    }

    fn restart_audio_if_playing(&mut self) {
        if !self.playing {
            return;
        }
        let pos = self.pos;
        let muted = self.muted;
        let vol = self.volume;
        let speed = self.speed;
        let has_audio = self.has_audio;
        let path = self.path.clone();
        if let Some(s) = self.session.as_mut() {
            s.stop_audio();
            if has_audio && !muted && vol > 0.01 {
                s.audio = spawn_audio_player(&path, pos, vol, speed);
            }
        }
    }

    fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        self.restart_audio_if_playing();
    }

    fn poll_frames(&mut self, ctx: &egui::Context) {
        let cur_gen = self.preview_gen.load(Ordering::SeqCst);
        let preview = self.pending_preview.lock().ok().and_then(|mut g| g.take());
        if let Some((gen, raw)) = preview {
            if gen == cur_gen {
                self.upload_frame(ctx, &raw);
            }
        }
        let mut ended = false;
        let mut new_frame: Option<(f64, Vec<u8>)> = None;
        let mut next_due: Option<f64> = None;
        let speed = self.speed.max(0.1);
        let dragging = self.dragging_seek;
        let duration = self.duration;
        let mut media_now: Option<f64> = None;
        if let Some(s) = self.session.as_mut() {
            if let Ok(mut g) = s.buf.lock() {
                if s.clock0.is_none() && !g.queue.is_empty() {
                    s.clock0 = Some(Instant::now());
                }
                if let Some(t0) = s.clock0 {
                    let m = s.start_pos + t0.elapsed().as_secs_f64() * speed;
                    media_now = Some(m);
                    // Забираем все кадры, чьё время пришло, показываем самый свежий.
                    while g.queue.front().is_some_and(|(pts, _)| *pts <= m) {
                        new_frame = g.queue.pop_front();
                    }
                    next_due = g.queue.front().map(|(pts, _)| (*pts - m).max(0.0) / speed);
                }
                ended = g.ended && g.queue.is_empty();
            }
        }
        if let Some(m) = media_now {
            if !dragging {
                self.pos = if duration > 0.0 { m.min(duration) } else { m };
            }
        }
        if let Some((_, raw)) = new_frame {
            self.upload_frame(ctx, &raw);
        }
        if ended && self.playing {
            self.stop();
            if self.duration > 0.0 {
                self.pos = self.duration;
            }
        }
        if self.playing {
            let wait = next_due.unwrap_or(0.008).clamp(0.002, 0.016);
            ctx.request_repaint_after(Duration::from_secs_f64(wait));
        } else if self.tex.is_none() && self.ffmpeg_ok {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    fn upload_frame(&mut self, ctx: &egui::Context, raw: &[u8]) {
        let sz = [self.play_w as usize, self.play_h as usize];
        if raw.len() != sz[0] * sz[1] * 4 {
            return;
        }
        let ci = egui::ColorImage::from_rgba_unmultiplied(sz, raw);
        if let Some(t) = self.tex.as_mut() {
            t.set(ci, egui::TextureOptions::LINEAR);
        } else {
            self.tex = Some(ctx.load_texture(format!("viewer-vid:{}", self.path.display()), ci, egui::TextureOptions::LINEAR));
        }
    }
}

struct AudioDoc {
    path: PathBuf,
    bytes: u64,
    duration: f64,
    pos: f64,
    playing: bool,
    child: Option<Child>,
    started_at: Option<Instant>,
    start_pos: f64,
    dragging_seek: bool,
    was_playing_before_drag: bool,
}

impl AudioDoc {
    fn new(path: PathBuf, bytes: u64) -> Self {
        let duration = probe_media(&path).map(|m| m.duration.max(0.0)).unwrap_or(0.0);
        Self {
            path,
            bytes,
            duration,
            pos: 0.0,
            playing: false,
            child: None,
            started_at: None,
            start_pos: 0.0,
            dragging_seek: false,
            was_playing_before_drag: false,
        }
    }

    fn stop(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        self.playing = false;
        self.started_at = None;
    }

    fn start_play(&mut self, from_sec: f64) {
        self.stop();
        let start = if self.duration > 0.2 && from_sec >= self.duration - 0.15 {
            0.0
        } else {
            from_sec.max(0.0)
        };
        if let Some(ch) = spawn_audio_player(&self.path, start, 1.0, 1.0) {
            self.child = Some(ch);
            self.start_pos = start;
            self.pos = start;
            self.started_at = Some(Instant::now());
            self.playing = true;
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if !self.playing {
            return;
        }
        if let Some(ch) = self.child.as_mut() {
            if let Ok(Some(_)) = ch.try_wait() {
                self.child = None;
                self.playing = false;
                self.started_at = None;
                if self.duration > 0.0 {
                    self.pos = self.duration;
                }
                return;
            }
        }
        if let Some(t0) = self.started_at {
            if !self.dragging_seek {
                let p = self.start_pos + t0.elapsed().as_secs_f64();
                self.pos = if self.duration > 0.0 { p.min(self.duration) } else { p };
            }
        }
        ctx.request_repaint_after(Duration::from_millis(80));
    }
}

impl Drop for AudioDoc {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct FileViewer {
    pub open: bool,
    pub expanded: bool,
    pub show_browser: bool,
    pub path: Option<PathBuf>,
    doc: Option<Doc>,
    dirty: bool,
    last_edit: Option<Instant>,
    saved_at: Option<Instant>,
    status: Option<(String, bool)>,
    md_cache: egui_commonmark::CommonMarkCache,
    browser_dir: Option<PathBuf>,
    browser_entries: Vec<(String, PathBuf, bool, u64)>,
    browser_filter: String,
}

impl Default for FileViewer {
    fn default() -> Self {
        FileViewer {
            open: false,
            expanded: false,
            show_browser: false,
            path: None,
            doc: None,
            dirty: false,
            last_edit: None,
            saved_at: None,
            status: None,
            md_cache: egui_commonmark::CommonMarkCache::default(),
            browser_dir: None,
            browser_entries: vec![],
            browser_filter: String::new(),
        }
    }
}

impl FileViewer {
    /// Вызывается при переключении на другой чат: сохраняет правки и ставит медиа на паузу,
    /// оставляя сам открытый файл и позицию для возврата в этот чат.
    pub fn on_chat_blur(&mut self) {
        if self.dirty {
            self.save();
        }
        self.stop_media();
    }

    pub fn has_state(&self) -> bool {
        self.open || self.path.is_some()
    }

    fn stop_media(&mut self) {
        match self.doc.as_mut() {
            Some(Doc::Video(v)) => v.stop(),
            Some(Doc::Audio(a)) => a.stop(),
            _ => {}
        }
    }

    /// Открыть файл в просмотрщике/редакторе (перед переключением автосохраняем текущий).
    pub fn open_file(&mut self, path: PathBuf) {
        if self.dirty {
            self.save();
        }
        self.stop_media();
        self.open = true;
        self.dirty = false;
        self.last_edit = None;
        self.saved_at = None;
        self.status = None;
        if let Some(parent) = path.parent() {
            if self.browser_dir.is_none() {
                self.set_browser_dir(parent.to_path_buf());
            }
        }
        let doc = load_doc(&path);
        self.path = Some(path);
        self.doc = Some(doc);
    }

    /// Открыть боковой список файлов текущей папки чата.
    pub fn open_folder_browser(&mut self, folder: PathBuf) {
        self.open = true;
        self.show_browser = true;
        if self.browser_dir.as_deref() != Some(folder.as_path()) {
            self.set_browser_dir(folder);
        }
    }

    pub fn close(&mut self) {
        if self.dirty {
            self.save();
        }
        self.stop_media();
        self.open = false;
        self.expanded = false;
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_edit = Some(Instant::now());
        self.status = None;
    }

    fn autosave_delay(&self) -> Duration {
        match &self.doc {
            Some(Doc::Docx { .. } | Doc::Pdf { .. }) | Some(Doc::Sheet { is_xlsx: true, .. }) => Duration::from_millis(1200),
            _ => Duration::from_millis(450),
        }
    }

    fn set_browser_dir(&mut self, dir: PathBuf) {
        self.browser_dir = Some(dir.clone());
        self.browser_entries = read_dir_entries(&dir);
    }

    fn save(&mut self) {
        let Some(path) = self.path.clone() else { return };
        let Some(doc) = self.doc.as_mut() else { return };
        let res = match doc {
            Doc::Code { text, .. } => std::fs::write(&path, text.as_bytes()).map_err(|e| e.to_string()),
            Doc::Markdown { text, .. } => std::fs::write(&path, text.as_bytes()).map_err(|e| e.to_string()),
            Doc::Docx { text, .. } => write_docx(&path, text),
            Doc::Sheet { sheets, is_xlsx, delim, .. } => {
                if *is_xlsx {
                    write_xlsx(&path, sheets)
                } else {
                    let data = sheets.first().map(|(_, r)| format_delimited(r, *delim)).unwrap_or_default();
                    std::fs::write(&path, data.as_bytes()).map_err(|e| e.to_string())
                }
            }
            Doc::Pdf { edit_text, pages, page_imgs, .. } => save_pdf(&path, edit_text).map(|_| {
                *pages = edit_text.split("\n---\n").map(|s| s.trim().to_string()).collect();
                if pages.is_empty() {
                    pages.push(edit_text.clone());
                }
                *page_imgs = render_pdf_pages(&path);
            }),
            Doc::Image { .. } | Doc::Video(_) | Doc::Audio(_) | Doc::Binary { .. } | Doc::Error(_) => Ok(()),
        };
        match res {
            Ok(()) => {
                self.dirty = false;
                self.last_edit = None;
                self.saved_at = Some(Instant::now());
                self.status = None;
            }
            Err(e) => {
                self.last_edit = None;
                self.status = Some((format!("{}: {e}", t("Ошибка сохранения", "Save failed")), true));
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, chat_folder: Option<&Path>) {
        // Автосохранение после короткой паузы без нажатия кнопки, плюс Ctrl+S сохраняет сразу.
        if self.dirty {
            let force = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S));
            let delay = self.autosave_delay();
            if force || self.last_edit.is_some_and(|t0| t0.elapsed() >= delay) {
                self.save();
            } else if let Some(t0) = self.last_edit {
                ui.ctx().request_repaint_after(delay.saturating_sub(t0.elapsed()));
            }
        }
        // Шапка просмотрщика.
        let mut do_close = false;
        let mut open_ext: Option<String> = None;
        let mut copy_text: Option<String> = None;
        let mut reload_file = false;

        let head_resp = Frame::NONE
            .fill(SIDEBAR)
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if icon_button(ui, icon::FOLDER_OPEN, t("Файлы папки", "Folder files"), self.show_browser).clicked() {
                        self.show_browser = !self.show_browser;
                        if self.show_browser && self.browser_dir.is_none() {
                            if let Some(f) = chat_folder {
                                self.set_browser_dir(f.to_path_buf());
                            }
                        }
                    }
                    if let Some(p) = &self.path {
                        let ic = file_icon(p);
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                        ui.label(RichText::new(ic).size(14.0).color(TEXT2));
                        let max_w = (ui.available_width() - 220.0).max(60.0);
                        ui.allocate_ui_with_layout(egui::vec2(max_w, 20.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(&name).size(14.0).color(TEXT)).truncate()).on_hover_text(p.display().to_string());
                        });
                    } else {
                        ui.label(RichText::new(t("Файлы", "Files")).size(14.0).color(TEXT));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::CROSS, t("Закрыть", "Close"), false).clicked() {
                            do_close = true;
                        }
                        let exp_ic = if self.expanded { icon::COMPRESS } else { icon::EXPAND };
                        let exp_hint = if self.expanded { t("Обычный размер", "Normal width") } else { t("На всю ширину", "Expand") };
                        if icon_button(ui, exp_ic, exp_hint, self.expanded).clicked() {
                            self.expanded = !self.expanded;
                        }
                        if let Some(p) = &self.path {
                            if icon_button(ui, icon::EXTERNAL, t("Открыть во внешней программе", "Open externally"), false).clicked() {
                                open_ext = Some(p.to_string_lossy().into_owned());
                            }
                            if icon_button(ui, icon::REFRESH, t("Перечитать с диска", "Reload from disk"), false).clicked() {
                                reload_file = true;
                            }
                        }
                        if self.dirty {
                            ui.label(RichText::new(t("Сохранение…", "Saving…")).size(11.5).color(FAINT));
                        } else if self.saved_at.is_some_and(|at| at.elapsed() < Duration::from_secs(2)) {
                            ui.label(RichText::new(format!("{} {}", icon::CHECK, t("Сохранено", "Saved"))).size(11.5).color(OK));
                            ui.ctx().request_repaint_after(Duration::from_secs(1));
                        }
                    });
                });
                if let Some((msg, is_err)) = &self.status {
                    ui.add_space(4.0);
                    ui.label(RichText::new(msg).size(12.0).color(if *is_err { BAD } else { OK }));
                }
            })
            .response;
        ui.painter().hline(head_resp.rect.left()..=head_resp.rect.right(), head_resp.rect.bottom(), Stroke::new(1.0, BORDER));

        if let Some(u) = open_ext {
            crate::proto::proc::open_url(&u);
        }
        if reload_file {
            if let Some(p) = self.path.clone() {
                self.dirty = false;
                self.open_file(p);
            }
        }
        if do_close {
            self.close();
            return;
        }

        // Тело: при включённом браузере слева список файлов, справа документ — обе колонки строго вертикальные,
        // суммарная ширина строго <= available_width (чтобы панель справа не «ползла»).
        let mut open_next: Option<PathBuf> = None;
        let total_w = ui.available_width();
        let body_h = ui.available_height().max(160.0);
        let browser_outer_w = if self.show_browser { 216.0_f32.min((total_w * 0.4).max(150.0)) } else { 0.0 };
        let doc_outer_w = (total_w - browser_outer_w).max(160.0);

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if self.show_browser {
                let bw = (browser_outer_w - 16.0).max(100.0);
                let bh = (body_h - 16.0).max(120.0);
                let bresp = Frame::NONE
                    .fill(SIDEBAR)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(egui::vec2(bw, bh), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(bw);
                            ui.set_max_width(bw);
                            open_next = self.browser_ui(ui, chat_folder);
                        });
                    })
                    .response;
                ui.painter().vline(bresp.rect.right(), bresp.rect.top()..=bresp.rect.bottom(), Stroke::new(1.0, BORDER));
            }
            let dw = (doc_outer_w - 24.0).max(120.0);
            let dh = (body_h - 24.0).max(120.0);
            Frame::NONE.fill(BG).inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.allocate_ui_with_layout(egui::vec2(dw, dh), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(dw);
                    ui.set_max_width(dw);
                    copy_text = self.doc_ui(ui);
                });
            });
        });

        if let Some(t_copy) = copy_text {
            ui.ctx().copy_text(t_copy);
            self.status = Some((t("Скопировано", "Copied").into(), false));
        }
        if let Some(p) = open_next {
            self.open_file(p);
        }
    }

    fn browser_ui(&mut self, ui: &mut Ui, chat_folder: Option<&Path>) -> Option<PathBuf> {
        let mut open_file = None;
        let mut go_dir = None;
        let cur_dir = self.browser_dir.clone().or_else(|| chat_folder.map(|p| p.to_path_buf()));
        if let Some(dir) = &cur_dir {
            ui.horizontal(|ui| {
                if dir.parent().is_some() && icon_button(ui, icon::UP, t("Выше", "Up"), false).clicked() {
                    go_dir = dir.parent().map(|p| p.to_path_buf());
                }
                let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string());
                ui.add(egui::Label::new(RichText::new(name).size(12.5).color(TEXT)).truncate()).on_hover_text(dir.display().to_string());
            });
            ui.add_space(4.0);
            widgets::search_box(ui, ui.make_persistent_id("viewer-browser-search"), &mut self.browser_filter, t("Поиск…", "Search…"), ui.available_width());
            ui.add_space(6.0);
            let q = self.browser_filter.trim().to_lowercase();
            let entries = self.browser_entries.clone();
            egui::ScrollArea::vertical().id_salt("viewer-browser").auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (name, path, is_dir, size) in &entries {
                    if !q.is_empty() && !name.to_lowercase().contains(&q) {
                        continue;
                    }
                    let active = self.path.as_ref() == Some(path);
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
                    if active {
                        ui.painter().rect_filled(rect, 6, CARD_HI);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 6, Color32::from_white_alpha(10));
                    }
                    let cy = rect.center().y;
                    let ic = if *is_dir { icon::FOLDER } else { file_icon(path) };
                    widgets::glyph(ui, egui::pos2(rect.left() + 11.0, cy), ic, 12.0, if *is_dir || active { TEXT2 } else { FAINT });
                    widgets::text_at(ui, rect.left() + 24.0, cy, name, 12.5, if active || *is_dir { TEXT } else { TEXT2 }, (rect.width() - 30.0).max(20.0));
                    let tip = if *is_dir { path.display().to_string() } else { format!("{} ({})", path.display(), fmt_size(*size)) };
                    if hand(resp).on_hover_text(tip).clicked() {
                        if *is_dir {
                            go_dir = Some(path.clone());
                        } else {
                            open_file = Some(path.clone());
                        }
                    }
                }
            });
        } else {
            ui.label(RichText::new(t("Нет открытой папки", "No active folder")).size(12.5).color(FAINT));
        }
        if let Some(d) = go_dir {
            self.browser_filter.clear();
            self.set_browser_dir(d);
        }
        open_file
    }

    fn doc_ui(&mut self, ui: &mut Ui) -> Option<String> {
        let mut copy_out = None;
        let Some(doc) = self.doc.as_mut() else {
            ui.centered_and_justified(|ui| {
                ui.label(RichText::new(t("Выбери файл слева или нажми на файл в чате", "Pick a file on the left or click a file in chat")).color(FAINT));
            });
            return None;
        };
        let path_str = self.path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        match doc {
            Doc::Code { text, original, lang, wrap } => {
                let mut edited = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(lang.as_str()).size(11.5).color(FAINT));
                    let lines = text.lines().count().max(1);
                    ui.label(RichText::new(format!("· {lines} {}", t("стр.", "lines"))).size(11.5).color(FAINT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::COPY, t("Копировать всё", "Copy all"), false).clicked() {
                            copy_out = Some(text.clone());
                        }
                        if *text != *original && icon_button(ui, icon::UNDO, t("Вернуть исходное", "Revert to initial"), false).clicked() {
                            *text = original.clone();
                            edited = true;
                        }
                        if soft_button(ui, if *wrap { t("Перенос: вкл", "Wrap: on") } else { t("Перенос: выкл", "Wrap: off") }).clicked() {
                            *wrap = !*wrap;
                        }
                    });
                });
                ui.add_space(6.0);
                Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(10)).show(ui, |ui| {
                    let h = (ui.available_height() - 20.0).max(80.0);
                    let w = ui.available_width();
                    let scroll = if *wrap { egui::ScrollArea::vertical() } else { egui::ScrollArea::both() };
                    scroll.id_salt(("code-ed", &path_str)).auto_shrink([false, false]).max_height(h).show(ui, |ui| {
                        if *wrap {
                            let te = egui::TextEdit::multiline(text).frame(Frame::NONE).font(FontId::monospace(13.0)).code_editor().desired_rows(24).desired_width(w);
                            if ui.add(te).changed() {
                                edited = true;
                            }
                        } else {
                            let line_count = text.split('\n').count().max(1);
                            let gutter_w = ((line_count.to_string().len() as f32) * 8.5 + 14.0).max(32.0);
                            ui.horizontal_top(|ui| {
                                let nums: String = (1..=line_count).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
                                ui.allocate_ui_with_layout(egui::vec2(gutter_w, 0.0), Layout::top_down(Align::Max), |ui| {
                                    ui.set_width(gutter_w);
                                    ui.add(egui::Label::new(RichText::new(nums).monospace().size(13.0).color(FAINT)));
                                });
                                ui.add_space(6.0);
                                let te = egui::TextEdit::multiline(text).frame(Frame::NONE).font(FontId::monospace(13.0)).code_editor().desired_rows(24).desired_width((w - gutter_w - 16.0).max(400.0));
                                if ui.add(te).changed() {
                                    edited = true;
                                }
                            });
                        }
                    });
                });
                if edited {
                    self.mark_dirty();
                }
            }
            Doc::Markdown { text, original, mode } | Doc::Docx { text, original, mode } => {
                let mut edited = false;
                ui.horizontal(|ui| {
                    mode_tabs(ui, mode);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::COPY, t("Копировать текст", "Copy text"), false).clicked() {
                            copy_out = Some(text.clone());
                        }
                        if *text != *original && icon_button(ui, icon::UNDO, t("Вернуть исходное", "Revert to initial"), false).clicked() {
                            *text = original.clone();
                            edited = true;
                        }
                    });
                });
                ui.add_space(8.0);
                let h = ui.available_height().max(120.0);
                match *mode {
                    MdMode::Preview => {
                        let inner_h = (h - 32.0).max(80.0);
                        Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(16)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical().id_salt(("md-prev", &path_str)).auto_shrink([false, false]).max_height(inner_h).show(ui, |ui| {
                                super::widgets::show_markdown(ui, &mut self.md_cache, text);
                            });
                        });
                    }
                    MdMode::Edit => {
                        let inner_h = (h - 24.0).max(80.0);
                        Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical().id_salt(("md-edit", &path_str)).auto_shrink([false, false]).max_height(inner_h).show(ui, |ui| {
                                if ui.add(egui::TextEdit::multiline(text).frame(Frame::NONE).font(FontId::monospace(13.5)).desired_width(f32::INFINITY).desired_rows(26)).changed() {
                                    edited = true;
                                }
                            });
                        });
                    }
                    MdMode::Split => {
                        let gap = 8.0;
                        let half = ((ui.available_width() - gap) / 2.0).max(120.0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            let ew = (half - 20.0).max(80.0);
                            let eh = (h - 20.0).max(80.0);
                            Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(10)).show(ui, |ui| {
                                ui.allocate_ui_with_layout(egui::vec2(ew, eh), Layout::top_down(Align::Min), |ui| {
                                    ui.set_width(ew);
                                    egui::ScrollArea::vertical().id_salt(("md-split-e", &path_str)).auto_shrink([false, false]).max_height(eh).show(ui, |ui| {
                                        if ui.add(egui::TextEdit::multiline(text).frame(Frame::NONE).font(FontId::monospace(13.0)).desired_width(ew).desired_rows(26)).changed() {
                                            edited = true;
                                        }
                                    });
                                });
                            });
                            let pw = (half - 28.0).max(80.0);
                            let ph = (h - 28.0).max(80.0);
                            Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(14)).show(ui, |ui| {
                                ui.allocate_ui_with_layout(egui::vec2(pw, ph), Layout::top_down(Align::Min), |ui| {
                                    ui.set_width(pw);
                                    egui::ScrollArea::vertical().id_salt(("md-split-p", &path_str)).auto_shrink([false, false]).max_height(ph).show(ui, |ui| {
                                        super::widgets::show_markdown(ui, &mut self.md_cache, text);
                                    });
                                });
                            });
                        });
                    }
                }
                if edited {
                    self.mark_dirty();
                }
            }
            Doc::Sheet { sheets, active, .. } => {
                let mut edited = false;
                ui.horizontal(|ui| {
                    if sheets.len() > 1 {
                        for (i, (name, _)) in sheets.iter().enumerate() {
                            let on = *active == i;
                            let b = egui::Button::new(RichText::new(name).size(12.5).color(if on { ON_ACCENT } else { TEXT2 })).fill(if on { ACCENT } else { CARD }).corner_radius(8).min_size(egui::vec2(0.0, 26.0));
                            if hand(ui.add(b)).clicked() {
                                *active = i;
                            }
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if soft_button(ui, &format!("{} {}", icon::PLUS, t("Столбец", "Column"))).clicked() {
                            if let Some((_, rows)) = sheets.get_mut(*active) {
                                if rows.is_empty() {
                                    rows.push(vec![String::new()]);
                                } else {
                                    for r in rows.iter_mut() {
                                        r.push(String::new());
                                    }
                                }
                                edited = true;
                            }
                        }
                        if soft_button(ui, &format!("{} {}", icon::PLUS, t("Строка", "Row"))).clicked() {
                            if let Some((_, rows)) = sheets.get_mut(*active) {
                                let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                                rows.push(vec![String::new(); cols]);
                                edited = true;
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                if let Some((_, rows)) = sheets.get_mut(*active) {
                    let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    for r in rows.iter_mut() {
                        if r.len() < cols {
                            r.resize(cols, String::new());
                        }
                    }
                    let h = ui.available_height();
                    Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(8)).show(ui, |ui| {
                        egui::ScrollArea::both().id_salt(("sheet-grid", &path_str, *active)).auto_shrink([false, false]).max_height((h - 16.0).max(80.0)).show(ui, |ui| {
                            egui::Grid::new(("sheet", &path_str, *active)).striped(true).spacing([4.0, 4.0]).show(ui, |ui| {
                                ui.label(RichText::new("#").size(11.0).color(FAINT));
                                for c in 0..cols {
                                    ui.label(RichText::new(col_letter(c)).size(11.5).color(FAINT));
                                }
                                ui.end_row();
                                for (ri, row) in rows.iter_mut().enumerate() {
                                    ui.label(RichText::new((ri + 1).to_string()).size(11.5).color(FAINT));
                                    for cell in row.iter_mut() {
                                        let te = egui::TextEdit::singleline(cell).desired_width(130.0).font(FontId::proportional(13.0));
                                        if ui.add(te).changed() {
                                            edited = true;
                                        }
                                    }
                                    ui.end_row();
                                }
                            });
                        });
                    });
                }
                if edited {
                    self.mark_dirty();
                }
            }
            Doc::Pdf { pages, page, edit_text, editing, page_imgs, zoom } => {
                let mut edited = false;
                let total = pages.len().max(page_imgs.len()).max(1);
                *page = (*page).min(total - 1);
                ui.horizontal(|ui| {
                    let b_prev = egui::Button::new(RichText::new(format!("{} {}", icon::EYE, t("Просмотр", "Preview"))).size(12.5).color(if !*editing { ON_ACCENT } else { TEXT2 })).fill(if !*editing { ACCENT } else { CARD }).corner_radius(8).min_size(egui::vec2(0.0, 28.0));
                    if hand(ui.add(b_prev)).clicked() {
                        *editing = false;
                    }
                    let b_ed = egui::Button::new(RichText::new(format!("{} {}", icon::EDIT, t("Редактировать", "Edit"))).size(12.5).color(if *editing { ON_ACCENT } else { TEXT2 })).fill(if *editing { ACCENT } else { CARD }).corner_radius(8).min_size(egui::vec2(0.0, 28.0));
                    if hand(ui.add(b_ed)).clicked() {
                        *editing = true;
                    }
                    if !*editing && total > 1 {
                        ui.add_space(8.0);
                        if icon_button(ui, icon::BACK, t("Предыдущая страница", "Previous page"), false).clicked() && *page > 0 {
                            *page -= 1;
                        }
                        ui.label(RichText::new(format!("{} / {total}", *page + 1)).size(12.5).color(TEXT2));
                        if icon_button(ui, icon::RIGHT, t("Следующая страница", "Next page"), false).clicked() && *page + 1 < total {
                            *page += 1;
                        }
                    }
                    if !*editing && !page_imgs.is_empty() {
                        ui.add_space(6.0);
                        if icon_button(ui, icon::MINUS, t("Уменьшить", "Zoom out"), false).clicked() {
                            *zoom = (*zoom - 0.15).clamp(0.4, 2.5);
                        }
                        ui.label(RichText::new(format!("{:.0}%", *zoom * 100.0)).size(11.5).color(FAINT));
                        if icon_button(ui, icon::PLUS, t("Увеличить", "Zoom in"), false).clicked() {
                            *zoom = (*zoom + 0.15).clamp(0.4, 2.5);
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::COPY, t("Копировать текст", "Copy text"), false).clicked() {
                            copy_out = Some(edit_text.clone());
                        }
                    });
                });
                ui.add_space(8.0);
                let h = ui.available_height();
                if *editing {
                    ui.label(RichText::new(t("Разделяй страницы строкой «---». Изменения сохраняются в PDF автоматически.", "Separate pages with a “---” line. Changes are saved to the PDF automatically.")).size(11.5).color(FAINT));
                    ui.add_space(4.0);
                    Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt(("pdf-edit", &path_str)).auto_shrink([false, false]).max_height((h - 46.0).max(80.0)).show(ui, |ui| {
                            if ui.add(egui::TextEdit::multiline(edit_text).frame(Frame::NONE).font(FontId::proportional(14.0)).desired_width(f32::INFINITY).desired_rows(24)).changed() {
                                edited = true;
                            }
                        });
                    });
                } else if let Some(img_path) = page_imgs.get(*page) {
                    let w = (ui.available_width() - 24.0) * *zoom;
                    Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(10)).show(ui, |ui| {
                        egui::ScrollArea::both().id_salt(("pdf-img", &path_str, *page)).auto_shrink([false, false]).max_height((h - 20.0).max(80.0)).show(ui, |ui| {
                            ui.add(egui::Image::new(format!("file://{}", img_path.display())).fit_to_exact_size(egui::vec2(w, w * 1.414)).maintain_aspect_ratio(true).corner_radius(6));
                        });
                    });
                } else {
                    let body = pages.get(*page).map(String::as_str).unwrap_or("");
                    Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(16)).show(ui, |ui| {
                        egui::ScrollArea::vertical().id_salt(("pdf-txt", &path_str, *page)).auto_shrink([false, false]).max_height((h - 32.0).max(80.0)).show(ui, |ui| {
                            if body.trim().is_empty() {
                                ui.label(RichText::new(t("В этой странице PDF нет текстового слоя (возможно, это скан). Нажми «Открыть во внешней программе» сверху.", "This PDF page has no text layer (it may be a scan). Click “Open externally” above.")).color(FAINT));
                            } else {
                                ui.add(egui::Label::new(RichText::new(body).size(14.0).color(TEXT)).wrap().selectable(true));
                            }
                        });
                    });
                }
                if edited {
                    self.mark_dirty();
                }
            }
            Doc::Image { zoom, tex, dims, bytes } => {
                let mut copy_img = false;
                // Ctrl+C копирует картинку, пока не выделен текст в каком-нибудь поле.
                if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                    copy_img = true;
                }
                if tex.is_none() {
                    if let Ok(img) = image::open(&path_str) {
                        let rgba = img.to_rgba8();
                        let (w, h) = (rgba.width(), rgba.height());
                        *dims = Some([w, h]);
                        let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
                        *tex = Some(ui.ctx().load_texture(format!("viewer-img:{path_str}"), ci, egui::TextureOptions::LINEAR));
                    }
                }
                ui.horizontal(|ui| {
                    if icon_button(ui, icon::MINUS, t("Уменьшить", "Zoom out"), false).clicked() {
                        *zoom = (*zoom - 0.2).clamp(0.2, 16.0);
                    }
                    ui.label(RichText::new(format!("{:.0}%", *zoom * 100.0)).size(12.0).color(TEXT2));
                    if icon_button(ui, icon::PLUS, t("Увеличить", "Zoom in"), false).clicked() {
                        *zoom = (*zoom + 0.2).clamp(0.2, 16.0);
                    }
                    if soft_button(ui, t("По окну", "Fit")).clicked() {
                        *zoom = 1.0;
                    }
                    if icon_button(ui, icon::COPY, t("Копировать картинку (Ctrl+C)", "Copy image (Ctrl+C)"), false).clicked() {
                        copy_img = true;
                    }
                    if let Some([w, h]) = *dims {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("{w} × {h} · {}", fmt_size(*bytes))).size(11.5).color(FAINT));
                        });
                    }
                });
                ui.add_space(6.0);
                let avail_w = (ui.available_width() - 18.0).max(80.0);
                let avail_h = (ui.available_height() - 18.0).max(80.0);
                // Ctrl+колесо — масштаб вокруг курсора: точка картинки под курсором остаётся на месте.
                // Смещение и область просмотра берём из прошлого кадра.
                let state_key = egui::Id::unique(("img-view-state", &path_str));
                let prev: Option<(egui::Vec2, egui::Rect)> = ui.ctx().data(|d| d.get_temp(state_key));
                let mut forced_offset: Option<egui::Vec2> = None;
                if let (Some(th), Some((off, inner))) = (tex.as_ref(), prev) {
                    let zd = ui.input(|i| i.zoom_delta());
                    let ptr = ui.input(|i| i.pointer.hover_pos());
                    if (zd - 1.0).abs() > 1e-4 {
                        if let Some(p) = ptr.filter(|p| inner.contains(*p)) {
                            let nat = th.resolution_vec2();
                            let fit = (avail_w / nat.x.max(1.0)).min(avail_h / nat.y.max(1.0)).min(1.0);
                            let new_zoom = (*zoom * zd).clamp(0.2, 16.0);
                            forced_offset = Some(zoom_offset(inner.min, off, p, nat * fit, egui::vec2(avail_w, avail_h), *zoom, new_zoom));
                            *zoom = new_zoom;
                        }
                    }
                }
                Frame::NONE.fill(Color32::from_rgb(0x1b, 0x1b, 0x1a)).stroke(Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::same(8)).show(ui, |ui| {
                    let mut area = egui::ScrollArea::both()
                        .id_salt(("img-view", &path_str))
                        .auto_shrink([false, false])
                        .max_height(avail_h)
                        // Увеличенную картинку двигаем зажатой левой кнопкой мыши.
                        .scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() });
                    if let Some(off) = forced_offset {
                        area = area.scroll_offset(off);
                    }
                    let out = area.show(ui, |ui| {
                        if let Some(t_handle) = tex.as_ref() {
                            let nat = t_handle.resolution_vec2();
                            let fit_scale = (avail_w / nat.x.max(1.0)).min(avail_h / nat.y.max(1.0)).min(1.0);
                            let draw_sz = nat * fit_scale * *zoom;
                            let box_w = draw_sz.x.max(avail_w);
                            let box_h = draw_sz.y.max(avail_h);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(box_w, box_h), Sense::click());
                            if *zoom > 1.0001 && resp.hovered() {
                                let grabbing = ui.input(|i| i.pointer.primary_down());
                                ui.ctx().set_cursor_icon(if grabbing { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
                            }
                            let img_rect = egui::Rect::from_center_size(rect.center(), draw_sz);
                            egui::Image::from_texture(t_handle).corner_radius(6).paint_at(ui, img_rect);
                            resp.context_menu(|ui| {
                                widgets::menu_width(ui, 220.0);
                                if widgets::MenuItem::new(t("Копировать картинку", "Copy image")).icon(icon::COPY).show(ui).clicked() {
                                    copy_img = true;
                                    ui.close();
                                }
                            });
                        } else {
                            ui.label(RichText::new(t("Не удалось загрузить картинку", "Could not load image")).color(BAD));
                        }
                    });
                    ui.ctx().data_mut(|d| d.insert_temp(state_key, (out.state.clamped_offset(), out.inner_rect)));
                });
                if copy_img {
                    // Итог показывает общая всплывашка «Скопировано», как при копировании из чата (см. toast_ui).
                    let ok = super::media::copy_image(Path::new(&path_str)).is_ok();
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("img-copy-result"), ok));
                }
            }
            Doc::Video(v) => {
                v.poll_frames(ui.ctx());
                if !ui.ctx().egui_wants_keyboard_input() {
                    if ui.input(|i| i.key_pressed(Key::Space)) && v.ffmpeg_ok {
                        if v.playing {
                            v.stop();
                        } else {
                            let p = v.pos;
                            v.start_play(p);
                        }
                    } else if ui.input(|i| i.key_pressed(Key::ArrowLeft)) && v.ffmpeg_ok {
                        let p = v.pos - 5.0;
                        v.seek_to(p);
                    } else if ui.input(|i| i.key_pressed(Key::ArrowRight)) && v.ffmpeg_ok {
                        let p = v.pos + 5.0;
                        v.seek_to(p);
                    } else if ui.input(|i| i.key_pressed(Key::M)) && v.has_audio {
                        v.toggle_mute();
                    }
                }
                let avail_w = (ui.available_width() - 18.0).max(120.0);
                let avail_h = (ui.available_height() - 106.0).max(120.0);
                Frame::NONE
                    .fill(Color32::from_rgb(0x14, 0x14, 0x13))
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(10)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(avail_w, avail_h), Sense::click());
                        if resp.clicked() && v.ffmpeg_ok {
                            if v.playing {
                                v.stop();
                            } else {
                                let p = v.pos;
                                v.start_play(p);
                            }
                        }
                        if let Some(t_handle) = v.tex.as_ref() {
                            let nat = t_handle.resolution_vec2();
                            let scale = (rect.width() / nat.x.max(1.0)).min(rect.height() / nat.y.max(1.0));
                            let draw_sz = nat * scale;
                            let img_rect = egui::Rect::from_center_size(rect.center(), draw_sz);
                            egui::Image::from_texture(t_handle).corner_radius(6).paint_at(ui, img_rect);
                            if !v.playing {
                                let c = img_rect.center();
                                ui.painter().circle_filled(c, 28.0, Color32::from_black_alpha(155));
                                ui.painter().circle_stroke(c, 28.0, Stroke::new(1.0, Color32::from_white_alpha(65)));
                                ui.painter().text(c + egui::vec2(2.0, 0.0), egui::Align2::CENTER_CENTER, icon::PLAY, FontId::proportional(20.0), TEXT);
                            }
                        } else if !v.ffmpeg_ok {
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                t("Не удалось открыть видео через ffmpeg — открой во внешней программе", "Could not decode video via ffmpeg — open externally"),
                                FontId::proportional(13.0),
                                TEXT2,
                            );
                        } else {
                            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t("Загрузка кадра…", "Loading frame…"), FontId::proportional(13.0), FAINT);
                        }
                    });
                ui.add_space(8.0);
                // Современная двухстрочная панель управления видео в стиле My Agents.
                Frame::NONE
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let dur = v.duration.max(0.1);
                        let ev = media_scrubber(ui, &mut v.pos, dur, true);
                        if ev.started {
                            v.dragging_seek = true;
                            v.was_playing_before_drag = v.playing;
                            if v.playing {
                                v.stop();
                            }
                        }
                        if ev.finished {
                            v.dragging_seek = false;
                            let target = v.pos;
                            if v.was_playing_before_drag {
                                v.was_playing_before_drag = false;
                                v.start_play(target);
                            } else {
                                v.request_preview_frame(target);
                            }
                        } else if ev.changed && v.dragging_seek {
                            v.request_preview_frame(v.pos);
                        }
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let play_ic = if v.playing { icon::PAUSE } else { icon::PLAY };
                            let play_hint = if v.playing { t("Пауза (Пробел)", "Pause (Space)") } else { t("Воспроизвести (Пробел)", "Play (Space)") };
                            let play_btn = egui::Button::new(RichText::new(play_ic).size(13.0).color(ON_ACCENT))
                                .fill(ACCENT)
                                .corner_radius(8)
                                .min_size(egui::vec2(30.0, 26.0));
                            if hand(ui.add(play_btn)).on_hover_text(play_hint).clicked() && v.ffmpeg_ok {
                                if v.playing {
                                    v.stop();
                                } else {
                                    let p = v.pos;
                                    v.start_play(p);
                                }
                            }
                            let skip_back = egui::Button::new(RichText::new("-5с").size(11.5).color(TEXT2))
                                .fill(SIDEBAR)
                                .stroke(Stroke::new(1.0, BORDER))
                                .corner_radius(7)
                                .min_size(egui::vec2(32.0, 26.0));
                            if hand(ui.add(skip_back)).on_hover_text(t("Назад 5 сек (←)", "Back 5s (←)")).clicked() && v.ffmpeg_ok {
                                let p = v.pos - 5.0;
                                v.seek_to(p);
                            }
                            let skip_fwd = egui::Button::new(RichText::new("+5с").size(11.5).color(TEXT2))
                                .fill(SIDEBAR)
                                .stroke(Stroke::new(1.0, BORDER))
                                .corner_radius(7)
                                .min_size(egui::vec2(32.0, 26.0));
                            if hand(ui.add(skip_fwd)).on_hover_text(t("Вперёд 5 сек (→)", "Forward 5s (→)")).clicked() && v.ffmpeg_ok {
                                let p = v.pos + 5.0;
                                v.seek_to(p);
                            }
                            if v.has_audio {
                                let vol_ic = if v.muted || v.volume <= 0.01 { icon::VOLUME_OFF } else { icon::VOLUME };
                                let vol_hint = if v.muted { t("Включить звук (M)", "Unmute (M)") } else { t("Выключить звук (M)", "Mute (M)") };
                                if icon_button(ui, vol_ic, vol_hint, v.muted).clicked() {
                                    v.toggle_mute();
                                }
                                if ui.available_width() > 260.0 {
                                    let mut vol_disp = if v.muted { 0.0 } else { v.volume };
                                    if volume_bar(ui, &mut vol_disp, 52.0) {
                                        v.volume = vol_disp;
                                        v.muted = vol_disp <= 0.01;
                                        v.restart_audio_if_playing();
                                    }
                                }
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new(fmt_time(v.pos)).size(12.0).color(TEXT).monospace());
                            ui.label(RichText::new("/").size(11.5).color(FAINT).monospace());
                            ui.label(RichText::new(fmt_time(v.duration)).size(12.0).color(FAINT).monospace());

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let spd_lbl = if (v.speed - 1.0).abs() < 0.01 {
                                    "1×".to_string()
                                } else {
                                    format!("{}×", v.speed)
                                };
                                let spd_btn = egui::Button::new(RichText::new(spd_lbl).size(11.5).color(if (v.speed - 1.0).abs() > 0.01 { TEXT } else { TEXT2 }))
                                    .fill(if (v.speed - 1.0).abs() > 0.01 { CARD_HI } else { SIDEBAR })
                                    .stroke(Stroke::new(1.0, BORDER))
                                    .corner_radius(7)
                                    .min_size(egui::vec2(38.0, 26.0));
                                if hand(ui.add(spd_btn)).on_hover_text(t("Скорость воспроизведения", "Playback speed")).clicked() {
                                    v.cycle_speed();
                                }
                                if ui.available_width() > 120.0 {
                                    let meta = format!("{}×{} · {}", v.orig_w, v.orig_h, fmt_size(v.bytes));
                                    ui.label(RichText::new(meta).size(11.5).color(FAINT));
                                }
                            });
                        });
                    });
            }
            Doc::Audio(a) => {
                a.poll(ui.ctx());
                if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Space)) {
                    if a.playing {
                        a.stop();
                    } else {
                        let p = a.pos;
                        a.start_play(p);
                    }
                }
                ui.add_space(24.0);
                Frame::NONE
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(14)
                    .inner_margin(Margin::same(20))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let name = a.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon::AUDIO).size(22.0).color(TEXT2));
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&name).size(15.0).color(TEXT));
                                ui.label(RichText::new(format!("{} · {}", fmt_time(a.duration), fmt_size(a.bytes))).size(12.0).color(FAINT));
                            });
                        });
                        ui.add_space(14.0);
                        let dur = a.duration.max(0.1);
                        let ev = media_scrubber(ui, &mut a.pos, dur, true);
                        if ev.started {
                            a.dragging_seek = true;
                            a.was_playing_before_drag = a.playing;
                            if a.playing {
                                a.stop();
                            }
                        }
                        if ev.finished {
                            a.dragging_seek = false;
                            let target = a.pos;
                            if a.was_playing_before_drag {
                                a.was_playing_before_drag = false;
                                a.start_play(target);
                            }
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let play_ic = if a.playing { icon::PAUSE } else { icon::PLAY };
                            let play_btn = egui::Button::new(RichText::new(play_ic).size(13.0).color(ON_ACCENT))
                                .fill(ACCENT)
                                .corner_radius(8)
                                .min_size(egui::vec2(30.0, 26.0));
                            if hand(ui.add(play_btn)).on_hover_text(t("Воспроизвести / Пауза (Пробел)", "Play / Pause (Space)")).clicked() {
                                if a.playing {
                                    a.stop();
                                } else {
                                    let p = a.pos;
                                    a.start_play(p);
                                }
                            }
                            ui.label(RichText::new(fmt_time(a.pos)).size(12.0).color(TEXT).monospace());
                            ui.label(RichText::new("/").size(11.5).color(FAINT).monospace());
                            ui.label(RichText::new(fmt_time(a.duration)).size(12.0).color(FAINT).monospace());
                        });
                    });
            }
            Doc::Binary { bytes, ext } => {
                let p_open = path_str.clone();
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        let name = Path::new(&p_open).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p_open.clone());
                        ui.label(RichText::new(icon::FILE).size(30.0).color(FAINT));
                        ui.add_space(8.0);
                        ui.label(RichText::new(name).size(15.0).color(TEXT));
                        let sub = if ext.is_empty() {
                            fmt_size(*bytes)
                        } else {
                            format!("{} · {}", ext.to_uppercase(), fmt_size(*bytes))
                        };
                        ui.label(RichText::new(sub).size(12.5).color(FAINT));
                        ui.add_space(12.0);
                        let btn = egui::Button::new(
                            RichText::new(format!("{}  {}", icon::EXTERNAL, t("Открыть в системной программе", "Open in external app")))
                                .size(13.0)
                                .color(ON_ACCENT),
                        )
                        .fill(ACCENT)
                        .corner_radius(9)
                        .min_size(egui::vec2(0.0, 34.0));
                        if hand(ui.add(btn)).clicked() {
                            crate::proto::proc::open_url(&p_open);
                        }
                    });
                });
            }
            Doc::Error(e) => {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(format!("{}  {e}", icon::WARN)).color(BAD));
                    });
                });
            }
        }
        copy_out
    }
}

fn mode_tabs(ui: &mut Ui, mode: &mut MdMode) {
    let tabs = [
        (MdMode::Preview, icon::EYE, t("Просмотр", "Preview")),
        (MdMode::Edit, icon::EDIT, t("Редактор", "Edit")),
        (MdMode::Split, icon::COLUMNS, t("Рядом", "Split")),
    ];
    for (m, ic, label) in tabs {
        let on = *mode == m;
        let b = egui::Button::new(RichText::new(format!("{ic} {label}")).size(12.5).color(if on { ON_ACCENT } else { TEXT2 })).fill(if on { ACCENT } else { CARD }).corner_radius(8).min_size(egui::vec2(0.0, 28.0));
        if hand(ui.add(b)).clicked() {
            *mode = m;
        }
    }
}

fn col_letter(mut n: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    s
}

fn read_dir_entries(dir: &Path) -> Vec<(String, PathBuf, bool, u64)> {
    let mut dirs = vec![];
    let mut files = vec![];
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let meta = std::fs::metadata(&path).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        if is_dir {
            dirs.push((name, path, true, size));
        } else {
            files.push((name, path, false, size));
        }
    }
    dirs.sort_by_key(|a| a.0.to_lowercase());
    files.sort_by_key(|a| a.0.to_lowercase());
    dirs.extend(files);
    dirs
}

fn load_doc(path: &Path) -> Doc {
    if !path.is_file() {
        return Doc::Error(t("Файл не найден", "File not found").into());
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let meta_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp") {
        return Doc::Image { zoom: 1.0, tex: None, dims: None, bytes: meta_len };
    }
    if matches!(ext.as_str(), "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "ogv" | "flv" | "wmv" | "3gp" | "mpg" | "mpeg") {
        return Doc::Video(Box::new(VideoDoc::new(path.to_path_buf(), meta_len)));
    }
    if matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "opus" | "wma") {
        return Doc::Audio(Box::new(AudioDoc::new(path.to_path_buf(), meta_len)));
    }
    if ext == "md" || ext == "markdown" {
        return match std::fs::read_to_string(path) {
            Ok(text) => Doc::Markdown { original: text.clone(), text, mode: MdMode::Preview },
            Err(e) => Doc::Error(e.to_string()),
        };
    }
    if ext == "csv" || ext == "tsv" {
        let delim = if ext == "tsv" { '\t' } else { ',' };
        return match std::fs::read_to_string(path) {
            Ok(s) => {
                let rows = parse_delimited(&s, delim);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Sheet1".into());
                Doc::Sheet { sheets: vec![(name, rows)], active: 0, is_xlsx: false, delim }
            }
            Err(e) => Doc::Error(e.to_string()),
        };
    }
    if ext == "xlsx" || ext == "xlsm" {
        return match read_xlsx(path) {
            Ok(sheets) => Doc::Sheet { sheets, active: 0, is_xlsx: true, delim: ',' },
            Err(e) => Doc::Error(e),
        };
    }
    if ext == "docx" {
        return match read_docx(path) {
            Ok(text) => Doc::Docx { original: text.clone(), text, mode: MdMode::Preview },
            Err(e) => Doc::Error(e),
        };
    }
    if ext == "pdf" {
        let page_imgs = render_pdf_pages(path);
        let pages = read_pdf_text(path).unwrap_or_else(|_| vec![String::new()]);
        let edit_text = pages.join("\n\n---\n\n");
        return Doc::Pdf { pages, page: 0, edit_text, editing: false, page_imgs, zoom: 1.0 };
    }
    // Проверяем первые 8 КБ на двоичный формат, чтобы не грузить гигантские бинарники в память.
    let mut head = [0u8; 8192];
    let n = match std::fs::File::open(path).and_then(|mut f| f.read(&mut head)) {
        Ok(n) => n,
        Err(e) => return Doc::Error(e.to_string()),
    };
    if head[..n].contains(&0) {
        return Doc::Binary { bytes: meta_len, ext };
    }
    // Любые текстовые и исходные файлы — без искусственного лимита по размеру.
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let lang = if ext.is_empty() { "text".into() } else { ext };
            Doc::Code { original: text.clone(), text, lang, wrap: false }
        }
        Err(e) => Doc::Error(e.to_string()),
    }
}

fn scaled_video_size(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let wf = w.max(2) as f64;
    let hf = h.max(2) as f64;
    let scale = (max_w as f64 / wf).min(max_h as f64 / hf).min(1.0);
    let sw = ((wf * scale).round() as u32 & !1).max(2);
    let sh = ((hf * scale).round() as u32 & !1).max(2);
    (sw, sh)
}

fn fmt_time(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

struct ScrubEvent {
    started: bool,
    changed: bool,
    finished: bool,
}

/// Аккуратная полноширинная полоса перемотки без стандартного овального egui::Slider.
fn media_scrubber(ui: &mut Ui, pos: &mut f64, dur: f64, show_tooltip: bool) -> ScrubEvent {
    let w = ui.available_width().max(60.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 20.0), Sense::click_and_drag());
    let resp = hand(resp);
    let active = resp.hovered() || resp.dragged();

    let mut ev = ScrubEvent { started: false, changed: false, finished: false };
    let ptr_x = resp.interact_pointer_pos().map(|p| p.x);
    let x_to_sec = |x: f32| -> f64 {
        let t = ((x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0) as f64;
        t * dur
    };
    if resp.drag_started() {
        ev.started = true;
    }
    if resp.dragged() {
        if let Some(px) = ptr_x {
            let next = x_to_sec(px);
            if (next - *pos).abs() > 0.02 {
                *pos = next;
                ev.changed = true;
            }
        }
    }
    if resp.drag_stopped() {
        if let Some(px) = ptr_x {
            *pos = x_to_sec(px);
        }
        ev.finished = true;
    } else if resp.clicked() {
        if let Some(px) = ptr_x {
            *pos = x_to_sec(px);
            ev.changed = true;
            ev.finished = true;
        }
    }

    let p = ui.painter();
    let cy = rect.center().y;
    let track_h = if active { 6.0 } else { 4.0 };
    let rail = egui::Rect::from_min_max(
        egui::pos2(rect.left(), cy - track_h * 0.5),
        egui::pos2(rect.right(), cy + track_h * 0.5),
    );
    let r_corner = track_h * 0.5;
    p.rect_filled(rail, r_corner, Color32::from_rgb(0x42, 0x41, 0x3d));

    // Подсветка под курсором (превью позиции перемотки).
    if show_tooltip && active {
        if let Some(hp) = resp.hover_pos() {
            let hx = hp.x.clamp(rect.left(), rect.right());
            let hover_rect = egui::Rect::from_min_max(rail.min, egui::pos2(hx, rail.max.y));
            p.rect_filled(hover_rect, r_corner, Color32::from_rgba_unmultiplied(0xf0, 0xee, 0xe7, 45));
        }
    }

    let frac = (*pos / dur.max(0.001)).clamp(0.0, 1.0) as f32;
    let fill_x = rect.left() + rect.width() * frac;
    let filled = egui::Rect::from_min_max(rail.min, egui::pos2(fill_x, rail.max.y));
    p.rect_filled(filled, r_corner, TEXT);

    let thumb_r = if resp.dragged() { 7.0 } else if resp.hovered() { 6.0 } else { 4.0 };
    let thumb_c = egui::pos2(fill_x, cy);
    p.circle_filled(thumb_c, thumb_r + 1.0, Color32::from_rgb(0x1f, 0x1e, 0x1d));
    p.circle_filled(thumb_c, thumb_r, TEXT);

    if show_tooltip && active {
        if let Some(hp) = resp.hover_pos() {
            let hx = hp.x.clamp(rect.left() + 22.0, rect.right() - 22.0);
            let t_sec = x_to_sec(hp.x);
            let txt = fmt_time(t_sec);
            let galley = p.layout_no_wrap(txt, FontId::monospace(11.0), TEXT);
            let tip_sz = galley.size() + egui::vec2(10.0, 5.0);
            let tip_rect = egui::Rect::from_center_size(egui::pos2(hx, rect.top() - tip_sz.y * 0.5 - 3.0), tip_sz);
            p.rect_filled(tip_rect, 6.0, Color32::from_rgb(0x1b, 0x1b, 0x1a));
            p.rect_stroke(tip_rect, 6.0, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
            p.galley(tip_rect.min + egui::vec2(5.0, 2.5), galley, TEXT);
        }
    }
    ev
}

/// Компактная полоса громкости (возвращает true при отпускании/клике для обновления ffplay).
fn volume_bar(ui: &mut Ui, vol: &mut f32, width: f32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 20.0), Sense::click_and_drag());
    let resp = hand(resp);
    let mut commit = false;
    if let Some(px) = resp.interact_pointer_pos().map(|p| p.x) {
        if resp.dragged() || resp.clicked() || resp.drag_stopped() {
            *vol = ((px - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        }
    }
    if resp.clicked() || resp.drag_stopped() {
        commit = true;
    }
    let p = ui.painter();
    let cy = rect.center().y;
    let rail = egui::Rect::from_min_max(egui::pos2(rect.left(), cy - 2.0), egui::pos2(rect.right(), cy + 2.0));
    p.rect_filled(rail, 2.0, Color32::from_rgb(0x42, 0x41, 0x3d));
    let fx = rect.left() + rect.width() * vol.clamp(0.0, 1.0);
    p.rect_filled(egui::Rect::from_min_max(rail.min, egui::pos2(fx, rail.max.y)), 2.0, TEXT2);
    let r = if resp.hovered() || resp.dragged() { 5.0 } else { 3.5 };
    p.circle_filled(egui::pos2(fx, cy), r, TEXT);
    commit
}

/// Новое смещение прокрутки после смены масштаба так, чтобы точка картинки под курсором `ptr` осталась на месте.
/// `base` — размер картинки при масштабе 1, `avail` — минимальный размер области содержимого, `viewport_min` и `off` —
/// левый верхний угол области просмотра на экране и текущее смещение.
fn zoom_offset(viewport_min: egui::Pos2, off: egui::Vec2, ptr: egui::Pos2, base: egui::Vec2, avail: egui::Vec2, old_zoom: f32, new_zoom: f32) -> egui::Vec2 {
    let old_draw = base * old_zoom;
    let new_draw = base * new_zoom;
    let old_box = egui::vec2(old_draw.x.max(avail.x), old_draw.y.max(avail.y));
    let new_box = egui::vec2(new_draw.x.max(avail.x), new_draw.y.max(avail.y));
    // Центр картинки на экране и точка под курсором в долях размера картинки.
    let center = viewport_min - off + old_box / 2.0;
    let u = egui::vec2((ptr.x - center.x) / old_draw.x.max(1.0), (ptr.y - center.y) / old_draw.y.max(1.0));
    let want = viewport_min.to_vec2() - ptr.to_vec2() + new_box / 2.0 + egui::vec2(u.x * new_draw.x, u.y * new_draw.y);
    want.max(egui::Vec2::ZERO)
}

fn spawn_audio_player(path: &Path, start_sec: f64, volume: f32, speed: f64) -> Option<Child> {
    let vol_pct = (volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    let mut cmd = Command::new("ffplay");
    cmd.args([
        "-nodisp",
        "-autoexit",
        "-loglevel",
        "quiet",
        "-volume",
        &vol_pct.to_string(),
        "-ss",
        &format!("{start_sec:.3}"),
    ]);
    if (speed - 1.0).abs() > 0.01 {
        cmd.args(["-af", &format!("atempo={speed:.2}")]);
    }
    cmd.arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

fn probe_media(path: &Path) -> Option<MediaInfo> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration:stream=codec_type,width,height,r_frame_rate", "-of", "json"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let duration = v
        .pointer("/format/duration")
        .and_then(|d| d.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    let mut width = 0u32;
    let mut height = 0u32;
    let mut fps = 24.0f64;
    let mut has_audio = false;
    if let Some(streams) = v.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            match s.get("codec_type").and_then(|t| t.as_str()) {
                Some("video") if width == 0 => {
                    width = s.get("width").and_then(|n| n.as_u64()).unwrap_or(0) as u32;
                    height = s.get("height").and_then(|n| n.as_u64()).unwrap_or(0) as u32;
                    if let Some(r) = s.get("r_frame_rate").and_then(|x| x.as_str()) {
                        if let Some((num, den)) = r.split_once('/') {
                            if let (Ok(n), Ok(d)) = (num.parse::<f64>(), den.parse::<f64>()) {
                                if d > 0.0 && n > 0.0 {
                                    fps = n / d;
                                }
                            }
                        }
                    }
                }
                Some("audio") => has_audio = true,
                _ => {}
            }
        }
    }
    Some(MediaInfo { duration, width, height, fps, has_audio })
}

// ---------- CSV / TSV ----------

pub fn parse_delimited(input: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = vec![];
    let mut row: Vec<String> = vec![];
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            in_quotes = true;
        } else if c == delim {
            row.push(std::mem::take(&mut cell));
        } else if c == '\r' {
            continue;
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else {
            cell.push(c);
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    if rows.is_empty() {
        rows.push(vec![String::new()]);
    }
    rows
}

pub fn format_delimited(rows: &[Vec<String>], delim: char) -> String {
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (j, cell) in row.iter().enumerate() {
            if j > 0 {
                out.push(delim);
            }
            if cell.contains(delim) || cell.contains('"') || cell.contains('\n') {
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(cell);
            }
        }
    }
    out
}

// ---------- DOCX / XLSX / PDF через python3 ----------

fn py_json(script: &str, args: &[&str], stdin_data: Option<&str>) -> Result<serde_json::Value, String> {
    let mut cmd = Command::new("python3");
    cmd.arg("-c").arg(script).args(args);
    if stdin_data.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("python3: {e}"))?;
    if let Some(data) = stdin_data {
        use std::io::Write;
        if let Some(mut sin) = child.stdin.take() {
            let _ = sin.write_all(data.as_bytes());
        }
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "python3 failed".into() } else { err });
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

fn read_docx(path: &Path) -> Result<String, String> {
    let script = r#"
import sys, json, docx
d = docx.Document(sys.argv[1])
out = []
for p in d.paragraphs:
    t = p.text
    st = (p.style.name or '').lower() if p.style else ''
    if st.startswith('heading 1'): out.append('# ' + t)
    elif st.startswith('heading 2'): out.append('## ' + t)
    elif st.startswith('heading 3'): out.append('### ' + t)
    elif 'list' in st and t.strip(): out.append('- ' + t)
    else: out.append(t)
for tbl in d.tables:
    if not tbl.rows: continue
    out.append('')
    for ri, row in enumerate(tbl.rows):
        cells = [c.text.replace('\n', ' ').strip() for c in row.cells]
        out.append('| ' + ' | '.join(cells) + ' |')
        if ri == 0:
            out.append('| ' + ' | '.join(['---'] * len(cells)) + ' |')
print(json.dumps({'text': '\n\n'.join(out)}))
"#;
    let p = path.to_string_lossy();
    let v = py_json(script, &[&p], None)?;
    Ok(v.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string())
}

fn write_docx(path: &Path, text: &str) -> Result<(), String> {
    let script = r#"
import sys, json, docx
d = docx.Document()
text = sys.stdin.read()
for line in text.split('\n'):
    s = line.rstrip()
    if s.startswith('### '): d.add_heading(s[4:], level=3)
    elif s.startswith('## '): d.add_heading(s[3:], level=2)
    elif s.startswith('# '): d.add_heading(s[2:], level=1)
    elif s.startswith('- '): d.add_paragraph(s[2:], style='List Bullet')
    else: d.add_paragraph(s)
d.save(sys.argv[1])
print(json.dumps({'ok': True}))
"#;
    let p = path.to_string_lossy();
    py_json(script, &[&p], Some(text))?;
    Ok(())
}

fn read_xlsx(path: &Path) -> Result<Vec<(String, Vec<Vec<String>>)>, String> {
    let script = r#"
import sys, json, openpyxl
wb = openpyxl.load_workbook(sys.argv[1], data_only=False)
res = []
for name in wb.sheetnames:
    ws = wb[name]
    rows = []
    for r in ws.iter_rows(values_only=True):
        rows.append(['' if v is None else str(v) for v in r])
    if not rows: rows = [['']]
    res.append([name, rows])
print(json.dumps(res))
"#;
    let p = path.to_string_lossy();
    let v = py_json(script, &[&p], None)?;
    serde_json::from_value(v).map_err(|e| e.to_string())
}

fn write_xlsx(path: &Path, sheets: &[(String, Vec<Vec<String>>)]) -> Result<(), String> {
    let script = r#"
import sys, json, openpyxl
data = json.loads(sys.stdin.read())
wb = openpyxl.Workbook()
wb.remove(wb.active)
for name, rows in data:
    ws = wb.create_sheet(title=name[:31] or 'Sheet')
    for ri, row in enumerate(rows, 1):
        for ci, val in enumerate(row, 1):
            ws.cell(row=ri, column=ci, value=val)
wb.save(sys.argv[1])
print(json.dumps({'ok': True}))
"#;
    let p = path.to_string_lossy();
    let payload = serde_json::to_string(sheets).map_err(|e| e.to_string())?;
    py_json(script, &[&p], Some(&payload))?;
    Ok(())
}

/// Рендер страниц PDF в PNG, если в системе есть `pdftoppm`.
fn render_pdf_pages(path: &Path) -> Vec<PathBuf> {
    let Ok(out) = Command::new("which").arg("pdftoppm").output() else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    let dir = crate::config::data_dir().join("pdf-cache").join(format!("{:x}", hash_path(path)));
    let _ = std::fs::remove_dir_all(&dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return vec![];
    }
    let prefix = dir.join("page");
    let ok = Command::new("pdftoppm").args(["-png", "-r", "130"]).arg(path).arg(&prefix).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        return vec![];
    }
    let mut imgs: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("png"))
        .collect();
    imgs.sort();
    imgs
}

fn hash_path(p: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// Извлечь текст PDF по страницам: сначала пробуем pdftotext/pypdf, иначе чистый Python-парсер потоков + ToUnicode CMap.
fn read_pdf_text(path: &Path) -> Result<Vec<String>, String> {
    let script = r#"
import sys, json, re, zlib, subprocess, shutil
path = sys.argv[1]
if shutil.which('pdftotext'):
    r = subprocess.run(['pdftotext', path, '-'], capture_output=True, text=True)
    if r.returncode == 0 and r.stdout.strip():
        pages = [p.strip() for p in r.stdout.split('\x0c') if p.strip()]
        print(json.dumps(pages or ['']))
        sys.exit(0)
for mod in ('pypdf', 'PyPDF2'):
    try:
        m = __import__(mod)
        rd = m.PdfReader(path)
        print(json.dumps([p.extract_text() or '' for p in rd.pages] or ['']))
        sys.exit(0)
    except Exception:
        pass
raw = open(path, 'rb').read()
streams = []
for sm in re.finditer(rb'stream\r?\n(.*?)\r?\nendstream', raw, re.S):
    chunk = sm.group(1)
    try:
        streams.append(zlib.decompress(chunk))
    except Exception:
        streams.append(chunk)
cmap = {}
for data in streams:
    if b'beginbfchar' in data or b'beginbfrange' in data:
        txt = data.decode('latin-1', errors='ignore')
        for blk in re.findall(r'beginbfchar(.*?)endbfchar', txt, re.S):
            for src, dst in re.findall(r'<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>', blk):
                try:
                    cmap[int(src, 16)] = bytes.fromhex(dst).decode('utf-16-be', errors='ignore')
                except Exception:
                    pass
        for blk in re.findall(r'beginbfrange(.*?)endbfrange', txt, re.S):
            for a, b, dst in re.findall(r'<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>\s*<([0-9A-Fa-f]+)>', blk):
                try:
                    start, end, base = int(a, 16), int(b, 16), int(dst, 16)
                    for k in range(end - start + 1):
                        cmap[start + k] = chr(base + k)
                except Exception:
                    pass
def decode_hex(h):
    h = re.sub(rb'\s+', b'', h)
    if len(h) % 2 == 1: h += b'0'
    b = bytes.fromhex(h.decode('ascii'))
    if cmap:
        step = 2 if len(b) >= 2 and (int.from_bytes(b[:2], 'big') in cmap or any(k > 255 for k in cmap)) else 1
        out = []
        for i in range(0, len(b) - step + 1, step):
            code = int.from_bytes(b[i:i+step], 'big')
            out.append(cmap.get(code, chr(code) if 32 <= code < 127 else ''))
        return ''.join(out)
    if b.startswith(b'\xfe\xff'):
        return b[2:].decode('utf-16-be', errors='ignore')
    return b.decode('utf-8', errors='ignore')
def unescape_pdf(s):
    out = bytearray()
    i = 0
    while i < len(s):
        if s[i] == 92 and i + 1 < len(s):
            c = s[i+1]
            mp = {110:10, 114:13, 116:9, 98:8, 102:12, 40:40, 41:41, 92:92}
            if c in mp:
                out.append(mp[c]); i += 2; continue
            if 48 <= c <= 55:
                m = re.match(rb'[0-7]{1,3}', s[i+1:i+4])
                out.append(int(m.group(0), 8) & 0xff); i += 1 + len(m.group(0)); continue
            i += 2; continue
        out.append(s[i]); i += 1
    if out.startswith(b'\xfe\xff'):
        return out[2:].decode('utf-16-be', errors='ignore')
    try:
        return out.decode('utf-8')
    except Exception:
        return out.decode('latin-1', errors='ignore')
def extract_from_stream(data):
    lines = []
    for bt in re.findall(rb'BT(.*?)ET', data, re.S):
        parts = []
        for m in re.finditer(rb'\(([^()\\]*(?:\\.[^()\\]*)*)\)\s*Tj|<([0-9A-Fa-f\s]+)>\s*Tj|\[(.*?)\]\s*TJ', bt, re.S):
            if m.group(1) is not None:
                parts.append(unescape_pdf(m.group(1)))
            elif m.group(2) is not None:
                parts.append(decode_hex(m.group(2)))
            else:
                for sm in re.finditer(rb'\(([^()\\]*(?:\\.[^()\\]*)*)\)|<([0-9A-Fa-f\s]+)>', m.group(3), re.S):
                    if sm.group(1) is not None:
                        parts.append(unescape_pdf(sm.group(1)))
                    else:
                        parts.append(decode_hex(sm.group(2)))
        txt = ''.join(parts).strip()
        if txt:
            lines.append(txt)
    return '\n'.join(lines)
pages = []
for data in streams:
    if b'BT' in data and (b'Tj' in data or b'TJ' in data):
        t = extract_from_stream(data)
        if t:
            pages.append(t)
print(json.dumps(pages or ['']))
"#;
    let p = path.to_string_lossy();
    let v = py_json(script, &[&p], None)?;
    serde_json::from_value(v).map_err(|e| e.to_string())
}

/// Сохранить отредактированный текст обратно в PDF через headless Chromium.
fn save_pdf(path: &Path, text: &str) -> Result<(), String> {
    let dir = crate::config::data_dir().join("pdf-export");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let html_path = dir.join("doc.html");
    let mut body = String::new();
    for (pi, page) in text.split("\n---\n").enumerate() {
        if pi > 0 {
            body.push_str("<div style=\"page-break-before: always;\"></div>");
        }
        for line in page.lines() {
            let esc = line.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            if let Some(h) = esc.strip_prefix("# ") {
                body.push_str(&format!("<h1>{h}</h1>"));
            } else if let Some(h) = esc.strip_prefix("## ") {
                body.push_str(&format!("<h2>{h}</h2>"));
            } else if esc.trim().is_empty() {
                body.push_str("<br/>");
            } else {
                body.push_str(&format!("<p>{esc}</p>"));
            }
        }
    }
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>body{{font-family:sans-serif;font-size:13pt;line-height:1.5;color:#111;margin:20mm;}}h1{{font-size:20pt;margin:0 0 10px;}}h2{{font-size:16pt;margin:12px 0 6px;}}p{{margin:0 0 8px;white-space:pre-wrap;}}</style></head><body>{body}</body></html>"
    );
    std::fs::write(&html_path, html).map_err(|e| e.to_string())?;
    let browser = ["chromium", "google-chrome", "chromium-browser"].into_iter().find(|b| Command::new("which").arg(b).output().map(|o| o.status.success()).unwrap_or(false));
    let Some(bin) = browser else {
        return Err(t("Нужен chromium для пересборки PDF", "chromium is required to rebuild PDF").into());
    };
    let out = Command::new(bin)
        .args(["--headless=new", "--disable-gpu", "--no-sandbox", "--no-pdf-header-footer"])
        .arg(format!("--print-to-pdf={}", path.display()))
        .arg(format!("file://{}", html_path.display()))
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_text_positions(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Pos2)> {
        let mut out = vec![];
        fn walk(s: &egui::epaint::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match s {
                egui::epaint::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
                egui::epaint::Shape::Vec(v) => {
                    for x in v {
                        walk(x, out);
                    }
                }
                _ => {}
            }
        }
        for cs in shapes {
            walk(&cs.shape, &mut out);
        }
        out
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor_in_place() {
        // Область просмотра 400×300 в точке (100, 50), картинка 1000×800 при масштабе 1, уже прокручена.
        let (vp, base, avail) = (egui::pos2(100.0, 50.0), egui::vec2(1000.0, 800.0), egui::vec2(400.0, 300.0));
        let (off, ptr, old_zoom) = (egui::vec2(220.0, 140.0), egui::pos2(260.0, 170.0), 2.0_f32);
        // Положение центра картинки на экране при данном смещении и масштабе.
        let center = |off: egui::Vec2, zoom: f32| {
            let d = base * zoom;
            vp - off + egui::vec2(d.x.max(avail.x), d.y.max(avail.y)) / 2.0
        };
        let c0 = center(off, old_zoom);
        let u = egui::vec2((ptr.x - c0.x) / (base.x * old_zoom), (ptr.y - c0.y) / (base.y * old_zoom));
        for new_zoom in [2.5_f32, 3.0, 4.0] {
            let want = zoom_offset(vp, off, ptr, base, avail, old_zoom, new_zoom);
            // Та же точка картинки после смены масштаба снова под курсором.
            let c1 = center(want, new_zoom);
            let after = egui::pos2(c1.x + u.x * base.x * new_zoom, c1.y + u.y * base.y * new_zoom);
            assert!((after.x - ptr.x).abs() < 0.01 && (after.y - ptr.y).abs() < 0.01, "zoom {new_zoom}: {after:?} != {ptr:?}");
        }
        // Отдаление у края не уходит в отрицательное смещение.
        let near_edge = zoom_offset(vp, egui::Vec2::ZERO, vp, base, avail, 1.0, 0.5);
        assert!(near_edge.x >= 0.0 && near_edge.y >= 0.0);
    }

    #[test]
    fn csv_roundtrip_handles_quotes_and_commas() {
        let src = "a,\"b,c\",\"d\"\"e\"\n1,2,3";
        let rows = parse_delimited(src, ',');
        assert_eq!(rows, vec![vec!["a", "b,c", "d\"e"], vec!["1", "2", "3"]]);
        assert_eq!(format_delimited(&rows, ','), src);
        assert_eq!(col_letter(0), "A");
        assert_eq!(col_letter(25), "Z");
        assert_eq!(col_letter(26), "AA");
    }

    #[test]
    fn all_document_types_roundtrip_and_layout() {
        let dir = std::env::temp_dir().join(format!("my-agents-viewer-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Markdown
        let md_path = dir.join("notes.md");
        std::fs::write(&md_path, "# Заголовок\n\n- пункт 1\n- пункт 2\n").unwrap();

        // 2. Код
        let rs_path = dir.join("code.rs");
        std::fs::write(&rs_path, "fn main() {\n    println!(\"hello\");\n}\n").unwrap();

        // 3. CSV
        let csv_path = dir.join("table.csv");
        std::fs::write(&csv_path, "Name,Score\nAlice,10\nBob,20\n").unwrap();

        // 4. DOCX (запись → чтение → правка → запись → чтение)
        let docx_path = dir.join("report.docx");
        write_docx(&docx_path, "# Отчёт\n\nПривет мир\n\n- пункт А").expect("write_docx");
        let docx_txt = read_docx(&docx_path).expect("read_docx");
        assert!(docx_txt.contains("# Отчёт") && docx_txt.contains("Привет мир"), "docx={docx_txt}");

        // 5. XLSX (2 листа: запись → чтение)
        let xlsx_path = dir.join("book.xlsx");
        let sheets = vec![
            ("Лист1".to_string(), vec![vec!["Товар".into(), "Цена".into()], vec!["Чай".into(), "150".into()]]),
            ("Итог".to_string(), vec![vec!["Всего".into(), "150".into()]]),
        ];
        write_xlsx(&xlsx_path, &sheets).expect("write_xlsx");
        let got_sheets = read_xlsx(&xlsx_path).expect("read_xlsx");
        assert_eq!(got_sheets.len(), 2);
        assert_eq!(got_sheets[0].0, "Лист1");
        assert_eq!(got_sheets[0].1[1], vec!["Чай", "150"]);

        // 6. PNG картинка
        let png_path = dir.join("photo.png");
        let img = image::RgbaImage::from_pixel(120, 80, image::Rgba([80, 140, 200, 255]));
        img.save(&png_path).unwrap();

        // 7. PDF (запись через chromium → извлечение текста)
        let pdf_path = dir.join("doc.pdf");
        if save_pdf(&pdf_path, "# Test PDF\n\nHello world 123\n\n---\n\nSecond page").is_ok() {
            let pages = read_pdf_text(&pdf_path).expect("read_pdf_text");
            let joined = pages.join(" ");
            assert!(joined.contains("Hello") || joined.contains("Test"), "pdf text={joined:?}");
        }

        // Проверяем egui-раскладку для всех типов файлов и вертикальность списка файлов слева!
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(960.0, 720.0)));
        let mut viewer = FileViewer::default();
        viewer.open_folder_browser(dir.clone());

        for p in [&md_path, &rs_path, &csv_path, &docx_path, &xlsx_path, &png_path] {
            viewer.open_file(p.clone());
            assert!(!matches!(viewer.doc, Some(Doc::Error(_))), "error opening {}: {:?}", p.display(), match &viewer.doc { Some(Doc::Error(e)) => e.as_str(), _ => "" });
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    viewer.ui(ui, Some(&dir));
                });
            });
            out.textures_delta.clear();
            let texts = collect_text_positions(&out.shapes);
            let p_book = texts.iter().find(|(s, p)| s == "book.xlsx" && p.y > 80.0).map(|(_, p)| *p).expect("book.xlsx in browser");
            let p_code = texts.iter().find(|(s, p)| s == "code.rs" && p.y > 80.0).map(|(_, p)| *p).expect("code.rs in browser");
            let p_notes = texts.iter().find(|(s, p)| s == "notes.md" && p.y > 80.0).map(|(_, p)| *p).expect("notes.md in browser");
            assert!((p_book.x - p_code.x).abs() < 1.0 && (p_code.x - p_notes.x).abs() < 1.0, "browser must stack vertically: book={p_book:?} code={p_code:?} notes={p_notes:?}");
            assert!(p_code.y > p_book.y + 18.0 && p_notes.y > p_code.y + 18.0, "browser rows must descend: book={p_book:?} code={p_code:?} notes={p_notes:?}");
        }

        // Проверяем все 3 режима Markdown (Preview / Edit / Split) без паник и наложений.
        viewer.open_file(md_path.clone());
        for m in [MdMode::Preview, MdMode::Edit, MdMode::Split] {
            if let Some(Doc::Markdown { mode, .. }) = viewer.doc.as_mut() {
                *mode = m;
            }
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    viewer.ui(ui, Some(&dir));
                });
            });
            out.textures_delta.clear();
        }

        // Проверяем, что правая панель viewer не «ползёт» по ширине за 10 кадров (и пустая, и с открытым файлом).
        for empty in [true, false] {
            let mut v = FileViewer::default();
            v.open_folder_browser(dir.clone());
            if !empty {
                v.open_file(md_path.clone());
            }
            let mut widths = vec![];
            for _ in 0..10 {
                let mut w_this = 0.0_f32;
                let mut out = ctx.run_ui(raw.clone(), |ui| {
                    let resp = egui::Panel::right(("viewer-creep-test", empty))
                        .resizable(true)
                        .default_size(480.0)
                        .size_range(340.0..=700.0)
                        .show_separator_line(false)
                        .frame(Frame::NONE.fill(BG))
                        .show(ui, |ui| v.ui(ui, Some(&dir)));
                    w_this = resp.response.rect.width();
                    egui::CentralPanel::default().show(ui, |_| {});
                });
                out.textures_delta.clear();
                widths.push(w_this);
            }
            assert!((widths[9] - widths[1]).abs() < 1.0, "right panel width crept (empty={empty}): {widths:?}");
        }

        // Проверяем автосохранение: изменение + пауза или закрытие сразу пишет файл на диск.
        {
            let auto_path = dir.join("autosave.md");
            std::fs::write(&auto_path, "before").unwrap();
            let mut v = FileViewer::default();
            v.open_file(auto_path.clone());
            if let Some(Doc::Markdown { text, .. }) = v.doc.as_mut() {
                *text = "after autosave".to_string();
            }
            v.mark_dirty();
            v.close();
            assert!(!v.dirty, "dirty must clear after close autosave");
            assert_eq!(std::fs::read_to_string(&auto_path).unwrap(), "after autosave");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn large_text_binary_and_video_open_without_4mb_limit() {
        let dir = std::env::temp_dir().join(format!("my-agents-viewer-large-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Текстовый файл > 4 МБ открывается без ошибки.
        let big_txt = dir.join("big.log");
        std::fs::write(&big_txt, "a".repeat(4_500_000)).unwrap();
        let mut v = FileViewer::default();
        v.open_file(big_txt.clone());
        assert!(matches!(v.doc, Some(Doc::Code { .. })), "expected Doc::Code for >4MB text file");

        // 2. Произвольный двоичный файл открывается как Doc::Binary (а не Doc::Error).
        let bin_path = dir.join("archive.bin");
        std::fs::write(&bin_path, [0u8, 1, 2, 3, 4, 5]).unwrap();
        v.open_file(bin_path.clone());
        assert!(matches!(v.doc, Some(Doc::Binary { .. })), "expected Doc::Binary");

        // 3. Видео (.mp4) открывается во встроенном плеере Doc::Video.
        let mp4_path = dir.join("clip.mp4");
        let gen = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=c=blue:s=160x90:d=0.5", "-pix_fmt", "yuv420p", "-y"])
            .arg(&mp4_path)
            .status();
        if gen.is_ok_and(|s| s.success()) {
            v.open_file(mp4_path.clone());
            match &v.doc {
                Some(Doc::Video(vd)) => {
                    assert_eq!(vd.orig_w, 160);
                    assert_eq!(vd.orig_h, 90);
                    assert!(vd.duration > 0.2);
                }
                _ => panic!("expected Doc::Video for mp4"),
            }
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0)));
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| v.ui(ui, Some(&dir)));
            });
            out.textures_delta.clear();
            v.close();
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
