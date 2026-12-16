//! Отрисовка: слева папки, чаты и аккаунты, в центре чат, справа лимиты.

pub mod chat;
pub mod dialogs;
pub mod limits;
pub mod media;
pub mod picker;
pub mod quote;
pub mod settings;
pub mod sidebar;
pub mod theme;
pub mod viewer;
pub mod widgets;

use crate::app::App;
use egui::{CentralPanel, Frame, Margin, Panel};
use std::time::Duration;
use theme::*;

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.window_focused = ctx.input(|i| i.viewport().focused).unwrap_or(self.window_focused);
        self.pump();
        self.dictation.unload_if_idle();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.window_focused = ui.input(|i| i.viewport().focused).unwrap_or(true);
        // F11 — на весь экран и обратно, как в браузере.
        if ui.input(|i| i.key_pressed(egui::Key::F11)) {
            let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        // Ctrl+, — настройки (открыть и закрыть).
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Comma)) {
            self.toggle_settings();
        }
        Panel::left("sidebar")
            .resizable(true)
            .default_size(270.0)
            .size_range(220.0..=520.0)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(SIDEBAR).inner_margin(Margin::symmetric(10, 10)))
            .show(ui, |ui| self.sidebar(ui));

        // Настройки занимают место чата и панели лимитов.
        if self.settings.open {
            CentralPanel::no_frame().frame(Frame::NONE.fill(BG)).show(ui, |ui| self.settings_ui(ui));
            let ctx = ui.ctx().clone();
            self.dialogs(&ctx);
            self.picker_ui(&ctx);
            self.toast_ui(&ctx);
            self.request_remote_repaint(&ctx);
            self.route_file_links(&ctx, None);
            return;
        }

        let chat_folder = self
            .open
            .as_ref()
            .and_then(|id| self.live.get(id))
            .map(|l| l.s.folder.clone())
            .or_else(|| self.draft_folder_node().and_then(|n| n.path));

        // Встроенный просмотрщик/редактор файлов: либо на всю область, либо сплитом справа.
        if self.viewer.open && self.viewer.expanded {
            CentralPanel::no_frame().frame(Frame::NONE.fill(BG)).show(ui, |ui| self.viewer.ui(ui, chat_folder.as_deref()));
            let ctx = ui.ctx().clone();
            self.dialogs(&ctx);
            self.picker_ui(&ctx);
            self.toast_ui(&ctx);
            self.request_remote_repaint(&ctx);
            self.route_file_links(&ctx, chat_folder.as_deref());
            return;
        }

        if self.viewer.open {
            let max_w = (ui.available_width() * 0.65).max(360.0);
            let def_w = (ui.available_width() * 0.48).clamp(360.0, 680.0);
            Panel::right("file-viewer")
                .resizable(true)
                .default_size(def_w)
                .size_range(340.0..=max_w)
                .show_separator_line(false)
                .frame(Frame::NONE.fill(BG))
                .show(ui, |ui| self.viewer.ui(ui, chat_folder.as_deref()));
        } else {
            // В узком окне лимиты прячем сами, чтобы не сжимать чат.
            let wide = ui.available_width() > 1150.0;
            if self.cfg.show_limits && wide {
                Panel::right("limits")
                    .resizable(true)
                    .default_size(290.0)
                    .size_range(240.0..=440.0)
                    .show_separator_line(false)
                    .frame(Frame::NONE.fill(SIDEBAR).inner_margin(Margin::symmetric(14, 12)))
                    .show(ui, |ui| self.limits_panel(ui));
            }
        }

        CentralPanel::no_frame().frame(Frame::NONE.fill(BG)).show(ui, |ui| self.main_area(ui));

        let ctx = ui.ctx().clone();
        self.dialogs(&ctx);
        self.picker_ui(&ctx);
        self.toast_ui(&ctx);
        self.request_remote_repaint(&ctx);
        self.route_file_links(&ctx, chat_folder.as_deref());
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}

impl App {
    /// Не задерживает отправку обновлений на телефон на 1 секунду, пока есть невыгруженные изменения.
    fn request_remote_repaint(&self, ctx: &egui::Context) {
        let pending = self.remote.is_some() && (!self.remote_dirty_chats.is_empty() || self.remote_snapshot_dirty);
        ctx.request_repaint_after(if pending { Duration::from_millis(50) } else { Duration::from_secs(1) });
    }
    /// Клики по ссылкам на локальные файлы в чате открываем во встроенном просмотрщике,
    /// а не отдаём системе (иначе файл улетает в браузер).
    fn route_file_links(&mut self, ctx: &egui::Context, folder: Option<&std::path::Path>) {
        let mut open: Option<std::path::PathBuf> = None;
        ctx.output_mut(|o| {
            o.commands.retain(|c| {
                let egui::OutputCommand::OpenUrl(u) = c else { return true };
                match local_link_target(&u.url, folder) {
                    Some(p) => {
                        open = Some(p);
                        false
                    }
                    None => true,
                }
            });
        });
        if let Some(p) = open {
            self.open_in_viewer(p);
        }
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        // Итог копирования картинки (из чата или из просмотрщика) показываем одной и той же всплывашкой.
        if let Some(ok) = ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique("img-copy-result"))) {
            self.toast(if ok { crate::i18n::t("Скопировано", "Copied") } else { crate::i18n::t("Не удалось скопировать картинку", "Could not copy the image") });
        }
        let Some((text, at)) = self.toast.clone() else { return };
        if at.elapsed() > Duration::from_secs(4) {
            self.toast = None;
            return;
        }
        let screen = ctx.content_rect();
        // Точка над областью чата, если чат нарисован в этом кадре; иначе центр окна у нижнего края.
        let pos = self.toast_at.filter(|(_, f)| ctx.cumulative_frame_nr().saturating_sub(*f) <= 1).map(|(p, _)| p).unwrap_or_else(|| egui::pos2(screen.center().x, screen.bottom() - 110.0));
        egui::Area::new(egui::Id::unique("toast")).pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(pos).show(ctx, |ui| {
            Frame::NONE.fill(CARD_HI).stroke(egui::Stroke::new(1.0, BORDER)).corner_radius(10).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
                // Без переноса: ширину всплывашки задаёт текст, а не остаток места справа от точки.
                ui.add(egui::Label::new(egui::RichText::new(text).color(TEXT)).extend());
            });
        });
    }
}

/// Локальный файл, на который указывает ссылка (`file://`, абсолютный, `~/` или относительный путь), если он есть.
fn local_link_target(url: &str, folder: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let url = url.trim();
    let url = url.split('#').next().unwrap_or(url);
    if let Some(p) = media::resolve(url) {
        return Some(p.into());
    }
    if url.contains("://") || url.starts_with("mailto:") {
        return None;
    }
    let p = folder?.join(url);
    p.is_file().then_some(p)
}

#[cfg(test)]
mod link_tests {
    use super::local_link_target;

    #[test]
    fn file_links_resolve_to_local_paths() {
        let dir = std::env::temp_dir().join("my-agents-link-test");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a b.rs");
        std::fs::write(&f, "x").unwrap();
        assert_eq!(local_link_target(&format!("file://{}", f.to_string_lossy().replace(' ', "%20")), None), Some(f.clone()));
        assert_eq!(local_link_target("a b.rs", Some(&dir)), Some(f));
        assert_eq!(local_link_target("http://127.0.0.1:8788/", Some(&dir)), None);
    }
}
