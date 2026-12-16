//! Встроенный выбор папок и файлов в стиле приложения (вместо системного zenity).

use super::chat::file_icon;
use super::theme::{icon, *};
use super::widgets::{self, hand, icon_button, primary_button, soft_button};
use crate::config::Node;
use crate::i18n::t;
use egui::{Align, Align2, Color32, Frame, Key, Layout, Margin, RichText, Sense, Stroke, Ui};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum PickerMode {
    Folder { parent: Option<String> },
    Files,
}

#[derive(Clone)]
struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
}

pub enum PickerOutcome {
    Open,
    Cancel,
    Folder { parent: Option<String>, path: PathBuf },
    Files(Vec<PathBuf>),
}

pub struct FilePicker {
    pub mode: PickerMode,
    dir: PathBuf,
    entries: Vec<Entry>,
    search: String,
    show_hidden: bool,
    editing_path: bool,
    path_buf: String,
    selected: Vec<PathBuf>,
    new_folder: Option<String>,
    error: Option<String>,
}

impl FilePicker {
    pub fn for_folder(start: PathBuf, parent: Option<String>) -> Self {
        Self::new(PickerMode::Folder { parent }, start)
    }

    pub fn for_files(start: PathBuf) -> Self {
        Self::new(PickerMode::Files, start)
    }

    fn new(mode: PickerMode, start: PathBuf) -> Self {
        let dir = if start.is_dir() { start } else { crate::config::home() };
        let mut p = FilePicker {
            mode,
            path_buf: dir.display().to_string(),
            dir,
            entries: vec![],
            search: String::new(),
            show_hidden: false,
            editing_path: false,
            selected: vec![],
            new_folder: None,
            error: None,
        };
        p.reload();
        p
    }

    fn go(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.dir = dir;
            self.path_buf = self.dir.display().to_string();
            self.search.clear();
            self.editing_path = false;
            self.new_folder = None;
            self.error = None;
            if matches!(self.mode, PickerMode::Folder { .. }) {
                self.selected.clear();
            }
            self.reload();
        } else {
            self.error = Some(t("Папка не найдена", "Folder not found").into());
        }
    }

    fn reload(&mut self) {
        let mut dirs = vec![];
        let mut files = vec![];
        match std::fs::read_dir(&self.dir) {
            Ok(rd) => {
                self.error = None;
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if !self.show_hidden && name.starts_with('.') {
                        continue;
                    }
                    let path = e.path();
                    let meta = std::fs::metadata(&path).ok();
                    let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                    let item = Entry { name, path, is_dir, size };
                    if is_dir {
                        dirs.push(item);
                    } else if matches!(self.mode, PickerMode::Files) {
                        files.push(item);
                    }
                }
            }
            Err(e) => {
                self.error = Some(format!("{}: {e}", t("Не удалось открыть папку", "Could not open folder")));
            }
        }
        dirs.sort_by_key(|a| a.name.to_lowercase());
        files.sort_by_key(|a| a.name.to_lowercase());
        dirs.extend(files);
        self.entries = dirs;
    }

    fn toggle_file(&mut self, path: PathBuf) {
        if let Some(i) = self.selected.iter().position(|p| *p == path) {
            self.selected.remove(i);
        } else {
            self.selected.push(path);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, tree: &[Node]) -> PickerOutcome {
        // Полупрозрачная подложка под окном.
        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("picker-backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(rect, 0, Color32::from_black_alpha(120));
                resp
            });

        let mut outcome = PickerOutcome::Open;
        let is_folder_mode = matches!(self.mode, PickerMode::Folder { .. });
        let title = if is_folder_mode { t("Выбор папки", "Choose folder") } else { t("Выбор файлов", "Choose files") };
        let shadow = ctx.style_of(egui::Theme::Dark).visuals.window_shadow;
        let win_w = (screen.width() - 60.0).clamp(560.0, 820.0);
        let win_h = (screen.height() - 80.0).clamp(420.0, 560.0);

        egui::Window::new("builtin-file-picker")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, -10.0])
            .frame(Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER_HI)).corner_radius(16).shadow(shadow).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(win_w);
                ui.set_height(win_h);

                // Шапка.
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if is_folder_mode { icon::FOLDER_OPEN } else { icon::CLIP }).size(16.0).color(TEXT2));
                    ui.label(RichText::new(title).size(17.5).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, icon::CROSS, t("Закрыть (Esc)", "Close (Esc)"), false).clicked() {
                            outcome = PickerOutcome::Cancel;
                        }
                    });
                });
                ui.add_space(10.0);

                // Навигация: вверх, путь (крошки или ввод), поиск, скрытые, новая папка.
                let mut nav_to: Option<PathBuf> = None;
                ui.horizontal(|ui| {
                    let has_parent = self.dir.parent().is_some();
                    if icon_button(ui, icon::UP, t("На уровень выше", "Up one level"), false).clicked() && has_parent {
                        if let Some(p) = self.dir.parent() {
                            nav_to = Some(p.to_path_buf());
                        }
                    }
                    // Строка пути (ровно 30px по высоте, вровень с поиском).
                    let path_w = (ui.available_width() - if is_folder_mode { 244.0 } else { 212.0 }).max(180.0);
                    let (prect, _) = ui.allocate_exact_size(egui::vec2(path_w, widgets::PILL_H), Sense::hover());
                    ui.painter().rect_filled(prect, 9, INPUT);
                    ui.painter().rect_stroke(prect, 9, Stroke::new(1.0, if self.editing_path { BORDER_HI } else { BORDER }), egui::StrokeKind::Inside);
                    let pinner = prect.shrink2(egui::vec2(8.0, 0.0));
                    let mut pui = ui.new_child(egui::UiBuilder::new().max_rect(pinner).layout(Layout::left_to_right(Align::Center)));
                    if self.editing_path {
                        let out = egui::TextEdit::singleline(&mut self.path_buf)
                            .frame(Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .align(egui::Align2::LEFT_CENTER)
                            .min_size(pinner.size())
                            .font(egui::FontId::proportional(13.0))
                            .desired_width(pinner.width())
                            .show(&mut pui)
                            .response;
                        out.request_focus();
                        if ui.input(|i| i.key_pressed(Key::Enter)) {
                            let raw = self.path_buf.trim();
                            let p = if let Some(rest) = raw.strip_prefix("~/") {
                                crate::config::home().join(rest)
                            } else if raw == "~" {
                                crate::config::home()
                            } else {
                                PathBuf::from(raw)
                            };
                            nav_to = Some(p);
                        } else if ui.input(|i| i.key_pressed(Key::Escape)) {
                            self.editing_path = false;
                            self.path_buf = self.dir.display().to_string();
                        }
                    } else {
                        pui.spacing_mut().item_spacing.x = 2.0;
                        let crumbs = breadcrumbs(&self.dir);
                        let skip = crumbs.len().saturating_sub(4);
                        if skip > 0 {
                            pui.label(RichText::new("…/").size(12.5).color(FAINT));
                        }
                        let shown = &crumbs[skip..];
                        for (i, (label, path)) in shown.iter().enumerate() {
                            if i > 0 && shown[i - 1].0 != "/" {
                                pui.label(RichText::new("/").size(12.0).color(FAINT));
                            }
                            let r = hand(pui.add(egui::Button::new(RichText::new(label).size(12.5).color(TEXT)).frame(false)));
                            if r.clicked() {
                                nav_to = Some(path.clone());
                            }
                        }
                        pui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let r = hand(ui.add(egui::Button::new(RichText::new(icon::PENCIL).size(11.5).color(FAINT)).frame(false))).on_hover_text(t("Ввести путь вручную", "Edit path"));
                            if r.clicked() {
                                self.editing_path = true;
                                self.path_buf = self.dir.display().to_string();
                            }
                        });
                    }

                    // Поиск по текущей папке.
                    widgets::search_box(ui, ui.make_persistent_id("picker-search"), &mut self.search, t("Фильтр…", "Filter…"), 148.0);

                    if icon_button(ui, icon::EYE, t("Показать скрытые файлы", "Show hidden files"), self.show_hidden).clicked() {
                        self.show_hidden = !self.show_hidden;
                        self.reload();
                    }
                    if is_folder_mode && icon_button(ui, icon::PLUS, t("Создать папку здесь", "New folder here"), self.new_folder.is_some()).clicked() {
                        self.new_folder = if self.new_folder.is_some() { None } else { Some(String::new()) };
                    }
                });

                // Создание новой папки прямо внутри.
                if let Some(name) = self.new_folder.as_mut() {
                    ui.add_space(6.0);
                    let mut create = false;
                    let mut cancel_nf = false;
                    Frame::NONE.fill(SIDEBAR).stroke(Stroke::new(1.0, BORDER)).corner_radius(9).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon::FOLDER).color(TEXT2));
                            let r = ui.add(egui::TextEdit::singleline(name).hint_text(t("Имя новой папки…", "New folder name…")).desired_width((ui.available_width() - 180.0).max(120.0)));
                            r.request_focus();
                            if ui.input(|i| i.key_pressed(Key::Enter)) {
                                create = true;
                            }
                            if ui.input(|i| i.key_pressed(Key::Escape)) {
                                cancel_nf = true;
                            }
                            let ok = !name.trim().is_empty();
                            if primary_button(ui, t("Создать", "Create"), ok).clicked() {
                                create = true;
                            }
                            if soft_button(ui, t("Отмена", "Cancel")).clicked() {
                                cancel_nf = true;
                            }
                        });
                    });
                    if cancel_nf {
                        self.new_folder = None;
                    } else if create {
                        let nm = self.new_folder.take().unwrap_or_default();
                        let nm = nm.trim();
                        if !nm.is_empty() && !nm.contains('/') {
                            let target = self.dir.join(nm);
                            match std::fs::create_dir(&target) {
                                Ok(()) => nav_to = Some(target),
                                Err(e) => self.error = Some(format!("{}: {e}", t("Не удалось создать папку", "Could not create folder"))),
                            }
                        }
                    }
                }

                if let Some(err) = &self.error {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("{}  {err}", icon::WARN)).size(12.0).color(BAD));
                }

                ui.add_space(8.0);
                let footer_h = 42.0;
                let body_h = (ui.available_height() - footer_h - 8.0).max(180.0);

                // Основная часть: слева быстрые места, справа содержимое папки.
                let total_w = ui.available_width();
                let rail_outer_w = 184.0_f32;
                let gap = 10.0_f32;
                let list_outer_w = (total_w - rail_outer_w - gap).max(200.0);
                let inner_rail_w = rail_outer_w - 16.0;
                let inner_rail_h = (body_h - 16.0).max(120.0);
                let inner_list_w = list_outer_w - 12.0;
                let inner_list_h = (body_h - 12.0).max(120.0);

                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    // Слева: места и папки проекта (строго вертикальный список!).
                    Frame::NONE.fill(SIDEBAR).stroke(Stroke::new(1.0, BORDER)).corner_radius(11).inner_margin(Margin::same(8)).show(ui, |ui| {
                        ui.allocate_ui_with_layout(egui::vec2(inner_rail_w, inner_rail_h), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(inner_rail_w);
                            ui.set_max_width(inner_rail_w);
                            egui::ScrollArea::vertical().id_salt("picker-places").max_height(inner_rail_h).auto_shrink([false, false]).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                for (ic, label, path) in quick_places() {
                                    let active = self.dir == path;
                                    if place_row(ui, ic, &label, active).clicked() {
                                        nav_to = Some(path);
                                    }
                                }
                                let proj = collect_tree_folders(tree);
                                if !proj.is_empty() {
                                    ui.add_space(8.0);
                                    ui.label(RichText::new(t("ПРОЕКТЫ", "PROJECTS")).size(10.5).color(FAINT));
                                    ui.add_space(2.0);
                                    for (name, path) in proj {
                                        let active = self.dir == path;
                                        if place_row(ui, icon::FOLDER, &name, active).clicked() {
                                            nav_to = Some(path);
                                        }
                                    }
                                }
                            });
                        });
                    });

                    // Справа: список файлов и папок (строго вертикальный список!).
                    Frame::NONE.fill(SIDEBAR).stroke(Stroke::new(1.0, BORDER)).corner_radius(11).inner_margin(Margin::same(6)).show(ui, |ui| {
                        ui.allocate_ui_with_layout(egui::vec2(inner_list_w, inner_list_h), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(inner_list_w);
                            ui.set_max_width(inner_list_w);
                            let q = self.search.trim().to_lowercase();
                            let filtered: Vec<Entry> = self.entries.iter().filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q)).cloned().collect();
                            if filtered.is_empty() {
                                ui.centered_and_justified(|ui| {
                                    ui.label(RichText::new(if q.is_empty() { t("Папка пуста", "Folder is empty") } else { t("Ничего не найдено", "Nothing found") }).color(FAINT));
                                });
                            } else {
                                let mut select_folder: Option<PathBuf> = None;
                                let mut toggle_f: Option<PathBuf> = None;
                                let mut open_immediately: Option<PathBuf> = None;
                                egui::ScrollArea::vertical().id_salt("picker-entries").max_height(inner_list_h).auto_shrink([false, false]).show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    for e in &filtered {
                                        let is_sel = self.selected.contains(&e.path);
                                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), Sense::click());
                                        if is_sel {
                                            ui.painter().rect_filled(rect, 7, CARD_HI);
                                            ui.painter().rect_stroke(rect, 7, Stroke::new(1.0, BORDER_HI), egui::StrokeKind::Inside);
                                        } else if resp.hovered() {
                                            ui.painter().rect_filled(rect, 7, Color32::from_white_alpha(10));
                                        }
                                        let cy = rect.center().y;
                                        let ic = if e.is_dir { icon::FOLDER } else { file_icon(&e.path) };
                                        widgets::glyph(ui, egui::pos2(rect.left() + 14.0, cy), ic, 13.0, if e.is_dir { TEXT2 } else { FAINT });
                                        let right_text = if e.is_dir { String::new() } else { fmt_size(e.size) };
                                        let mut right_edge = rect.right() - 10.0;
                                        if is_sel && !is_folder_mode {
                                            widgets::glyph(ui, egui::pos2(right_edge - 6.0, cy), icon::CHECK, 12.0, TEXT);
                                            right_edge -= 22.0;
                                        }
                                        if !right_text.is_empty() {
                                            let g = widgets::layout(ui, &right_text, 11.5, FAINT, 80.0);
                                            ui.painter().galley(egui::pos2(right_edge - g.size().x, cy - g.size().y / 2.0), g, FAINT);
                                            right_edge -= 74.0;
                                        }
                                        widgets::text_at(ui, rect.left() + 30.0, cy, &e.name, 13.5, if is_sel || e.is_dir { TEXT } else { TEXT2 }, (right_edge - (rect.left() + 30.0)).max(40.0));
                                        let resp = hand(resp);
                                        if resp.double_clicked() {
                                            if e.is_dir {
                                                nav_to = Some(e.path.clone());
                                            } else {
                                                open_immediately = Some(e.path.clone());
                                            }
                                        } else if resp.clicked() {
                                            if is_folder_mode {
                                                select_folder = Some(e.path.clone());
                                            } else if e.is_dir {
                                                nav_to = Some(e.path.clone());
                                            } else {
                                                toggle_f = Some(e.path.clone());
                                            }
                                        }
                                    }
                                });
                                if let Some(p) = select_folder {
                                    self.selected = vec![p];
                                }
                                if let Some(p) = toggle_f {
                                    self.toggle_file(p);
                                }
                                if let Some(p) = open_immediately {
                                    if !self.selected.contains(&p) {
                                        self.selected.push(p);
                                    }
                                    outcome = PickerOutcome::Files(self.selected.clone());
                                }
                            }
                        });
                    });
                });

                if let Some(dir) = nav_to {
                    self.go(dir);
                }

                ui.add_space(10.0);

                // Нижняя панель: что выбрано и кнопки.
                ui.horizontal(|ui| {
                    if is_folder_mode {
                        let target = self.selected.first().cloned().unwrap_or_else(|| self.dir.clone());
                        let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| target.display().to_string());
                        ui.label(RichText::new(format!("{}  {name}", icon::FOLDER_OPEN)).size(13.0).color(TEXT2)).on_hover_text(target.display().to_string());
                    } else if self.selected.is_empty() {
                        ui.label(RichText::new(t("Выбери один или несколько файлов", "Select one or more files")).size(12.5).color(FAINT));
                    } else {
                        ui.label(RichText::new(format!("{}: {}", t("Выбрано файлов", "Selected files"), self.selected.len())).size(13.0).color(TEXT));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let typing = ui.ctx().egui_wants_keyboard_input();
                        if is_folder_mode {
                            let target = self.selected.first().cloned().unwrap_or_else(|| self.dir.clone());
                            if primary_button(ui, t("Выбрать папку", "Choose folder"), target.is_dir()).clicked() {
                                if let PickerMode::Folder { parent } = &self.mode {
                                    outcome = PickerOutcome::Folder { parent: parent.clone(), path: target };
                                }
                            }
                        } else {
                            let label = if self.selected.is_empty() {
                                t("Приложить", "Attach").to_string()
                            } else {
                                format!("{} ({})", t("Приложить", "Attach"), self.selected.len())
                            };
                            if primary_button(ui, &label, !self.selected.is_empty()).clicked() {
                                outcome = PickerOutcome::Files(self.selected.clone());
                            }
                        }
                        if soft_button(ui, t("Отмена", "Cancel")).clicked() || (!typing && ui.input(|i| i.key_pressed(Key::Escape))) {
                            outcome = PickerOutcome::Cancel;
                        }
                    });
                });
            });

        outcome
    }
}

fn place_row(ui: &mut Ui, ic: &str, label: &str, active: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
    if active {
        ui.painter().rect_filled(rect, 7, CARD_HI);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 7, Color32::from_white_alpha(10));
    }
    let cy = rect.center().y;
    widgets::glyph(ui, egui::pos2(rect.left() + 12.0, cy), ic, 12.5, if active { TEXT } else { TEXT2 });
    widgets::text_at(ui, rect.left() + 26.0, cy, label, 13.0, if active { TEXT } else { TEXT2 }, (rect.width() - 32.0).max(20.0));
    hand(resp)
}

fn quick_places() -> Vec<(&'static str, String, PathBuf)> {
    let home = crate::config::home();
    let mut out = vec![(icon::HOME, t("Домашняя", "Home").to_string(), home.clone())];
    let candidates = [
        ("Desktop", icon::FOLDER, t("Рабочий стол", "Desktop")),
        ("Downloads", icon::DOWNLOAD, t("Загрузки", "Downloads")),
        ("Documents", icon::FILE_TEXT, t("Документы", "Documents")),
        ("Pictures", icon::IMAGE, t("Картинки", "Pictures")),
        ("Projects", icon::FOLDER, t("Проекты", "Projects")),
        ("projects", icon::FOLDER, t("Проекты", "Projects")),
    ];
    for (dir, ic, label) in candidates {
        let p = home.join(dir);
        if p.is_dir() {
            out.push((ic, label.to_string(), p));
        }
    }
    out
}

fn collect_tree_folders(nodes: &[Node]) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    for n in nodes {
        if let Some(p) = &n.path {
            if p.is_dir() {
                out.push((n.name.clone(), p.clone()));
            }
        }
        out.extend(collect_tree_folders(&n.children));
    }
    out
}

fn breadcrumbs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let mut cur = PathBuf::new();
    for c in dir.components() {
        cur.push(c.as_os_str());
        let label = match c {
            std::path::Component::RootDir => "/".to_string(),
            _ => c.as_os_str().to_string_lossy().into_owned(),
        };
        out.push((label, cur.clone()));
    }
    out
}

pub fn fmt_size(b: u64) -> String {
    if b >= 1_048_576 {
        format!("{:.1} {}", b as f64 / 1_048_576.0, t("МБ", "MB"))
    } else if b >= 1024 {
        format!("{:.0} {}", b as f64 / 1024.0, t("КБ", "KB"))
    } else {
        format!("{b} {}", t("Б", "B"))
    }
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
    fn picker_entries_stack_vertically_not_horizontally() {
        let dir = std::env::temp_dir().join(format!("my-agents-picker-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("alpha_dir")).unwrap();
        std::fs::create_dir_all(dir.join("beta_dir")).unwrap();
        std::fs::write(dir.join("one.txt"), "1").unwrap();
        std::fs::write(dir.join("two.md"), "2").unwrap();
        std::fs::write(dir.join("three.rs"), "3").unwrap();

        let mut picker = FilePicker::for_files(dir.clone());
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0)));
        // Два кадра, чтобы egui стабилизировал размеры окна.
        let mut o1 = ctx.run_ui(raw.clone(), |ui| {
            picker.show(ui.ctx(), &[]);
        });
        o1.textures_delta.clear();
        let mut out = ctx.run_ui(raw, |ui| {
            picker.show(ui.ctx(), &[]);
        });
        out.textures_delta.clear();
        let texts = collect_text_positions(&out.shapes);
        let find = |needle: &str| texts.iter().find(|(s, _)| s == needle).map(|(_, p)| *p).unwrap_or_else(|| panic!("missing '{needle}' in {texts:?}"));
        let p_alpha = find("alpha_dir");
        let p_beta = find("beta_dir");
        let p_one = find("one.txt");
        let p_two = find("two.md");
        // Все строки списка файлов строго друг под другом (одинаковый X, растущий Y).
        assert!((p_alpha.x - p_beta.x).abs() < 1.0, "alpha={p_alpha:?} beta={p_beta:?}");
        assert!((p_alpha.x - p_one.x).abs() < 1.0, "alpha={p_alpha:?} one={p_one:?}");
        assert!((p_one.x - p_two.x).abs() < 1.0, "one={p_one:?} two={p_two:?}");
        assert!(p_beta.y > p_alpha.y + 20.0, "alpha={p_alpha:?} beta={p_beta:?}");
        assert!(p_one.y > p_beta.y + 20.0, "beta={p_beta:?} one={p_one:?}");
        assert!(p_two.y > p_one.y + 20.0, "one={p_one:?} two={p_two:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
