//! Левая панель: свои папки и группы с чатами, закреплённые чаты и аккаунты.

use super::theme::{self, icon, *};
use super::widgets::{self, hand, inline_edit, layout, menu_sep, menu_width, text_at, Edit, MenuItem};
use crate::app::{App, NameTarget, TreeDlg, NO_FOLDER};
use crate::config::{Node, Provider};
use crate::i18n::t;
use crate::store::Meta;
use egui::{Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, Panel, Rect, RichText, Sense, Stroke, Ui};

/// Перетаскиваемый узел дерева (или «Без папки»).
#[derive(Clone)]
struct DragNode(String);
/// Перетаскиваемый закреплённый чат.
#[derive(Clone)]
struct DragPin {
    id: String,
    title: String,
    color: Color32,
}
/// Перетаскиваемый аккаунт.
#[derive(Clone)]
struct DragAcc(String, Provider);

enum TreeAct {
    Select(String),
    Toggle(String),
    OpenChat(String, std::path::PathBuf, String),
    Move(String, Option<String>),
    AddFolder(Option<String>),
    AddGroup(Option<String>),
    NewDiskFolder(String),
    Rename(String),
    Reveal(std::path::PathBuf),
    Remove(String),
    /// Поставить узел перед/после другого.
    Place(String, String, bool),
    Import(String),
    RenameChat(std::path::PathBuf, String, String, bool),
    DeleteChat(std::path::PathBuf, String, String),
    TogglePin(std::path::PathBuf, String),
    /// Переставить закреплённый чат перед/после другого.
    PlacePin(String, String, bool),
    /// Новый чат в этой папке (кнопка «+» при наведении).
    NewChatIn(String),
}

/// Куда бросают перетаскиваемую строку дерева.
#[derive(PartialEq)]
enum Zone {
    Before,
    Into,
    After,
}

/// Высота строки дерева.
const ROW_H: f32 = 30.0;
/// Высота строки аккаунта.
const ACC_H: f32 = 48.0;
/// Размер кнопок «+» и «⋯» в строке.
const BTN: f32 = 22.0;

/// Описание строки дерева.
struct Row<'a> {
    depth: usize,
    chev: Option<bool>,
    ic: &'a str,
    ic_color: Color32,
    text: &'a str,
    color: Color32,
    selected: bool,
    /// Индикатор «идёт ответ» справа (времени чата в строке нет).
    running: bool,
    /// Название ещё придумывается: вместо текста мерцающая заглушка.
    naming: bool,
    draggable: bool,
    /// Любая строка с кнопками: ключ для их идентификаторов.
    salt: String,
    /// Подсказка кнопки «+» (None — кнопки нет).
    plus: Option<&'a str>,
    dots: bool,
    /// Название правится на месте: текст, сколько раз ещё просить фокус, выделено ли всё.
    edit: Option<(&'a mut String, &'a mut u8, &'a mut bool)>,
}

impl<'a> Row<'a> {
    fn new(salt: impl Into<String>, ic: &'a str, text: &'a str) -> Self {
        Row { depth: 0, chev: None, ic, ic_color: TEXT2, text, color: TEXT2, selected: false, running: false, naming: false, draggable: false, salt: salt.into(), plus: None, dots: false, edit: None }
    }
}

struct RowOut {
    resp: egui::Response,
    chev_clicked: bool,
    plus: Option<egui::Response>,
    dots: Option<egui::Response>,
    edit: Edit,
}

impl App {
    pub fn sidebar(&mut self, ui: &mut Ui) {
        // Шапка: логотип, название и настройки.
        let (head, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 42.0), Sense::hover());
        {
            let mut h = ui.new_child(egui::UiBuilder::new().max_rect(head).layout(Layout::left_to_right(Align::Center)));
            h.spacing_mut().item_spacing.x = 6.0;
            h.add_space(2.0);
            theme::app_logo(&mut h, 36.0);
            h.label(RichText::new("My Agents").size(18.5).color(TEXT));
            h.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let open = self.settings.open;
                if widgets::icon_button(ui, icon::GEAR, t("Настройки (Ctrl+,)", "Settings (Ctrl+,)"), open).clicked() {
                    self.toggle_settings();
                }
            });
        }
        ui.add_space(10.0);

        // Аккаунты прижаты к низу: высота подстраивается под открытые группы, но не забирает больше половины панели.
        let avail_h = ui.available_height();
        let scroll_h = if self.cfg.accounts_collapsed {
            0.0
        } else {
            let need = self.accounts_content_height();
            let cap = (avail_h * 0.55).min((avail_h - 140.0).max(160.0)).max(160.0);
            need.min(cap)
        };
        let panel_h = if self.cfg.accounts_collapsed { 48.0 } else { 56.0 + scroll_h };
        Panel::bottom("accounts")
            .exact_size(panel_h)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin { top: 6, ..Default::default() }))
            .show(ui, |ui| self.accounts_block(ui, scroll_h));

        let mut acts = Vec::new();
        // Закреплённые чаты — отдельная временная группа над папками.
        if !self.cfg.pinned.is_empty() {
            self.pinned_section(ui, &mut acts);
            ui.add_space(8.0);
        }
        // Заголовок «ПРОЕКТЫ» — ещё и цель для переноса узла в корень.
        let head_rect = section_header(ui, t("ПРОЕКТЫ", "PROJECTS"), |ui| {
            if widgets::icon_button(ui, icon::PLUS, t("Новый чат", "New chat"), false).clicked() {
                acts.push(TreeAct::NewChatIn(NO_FOLDER.into()));
            }
            let dots = widgets::icon_button(ui, icon::DOTS, t("Добавить папку или группу", "Add a folder or group"), false);
            egui::Popup::menu(&dots).width(230.0).show(|ui| add_menu(ui, &mut acts));
        });
        let head = ui.interact(head_rect, ui.scope_id().with("tree-root-drop"), Sense::hover());
        if head.dnd_hover_payload::<DragNode>().is_some() {
            ui.painter().rect_stroke(head.rect.expand(2.0), 6, Stroke::new(1.0, ACCENT), egui::StrokeKind::Outside);
        }
        if let Some(p) = head.dnd_release_payload::<DragNode>() {
            acts.push(TreeAct::Move(p.0.clone(), None));
        }

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let tree = self.cfg.tree.clone();
            let nf_pos = self.cfg.no_folder_pos();
            for (i, n) in tree.iter().enumerate() {
                if i == nf_pos {
                    self.no_folder_node(ui, &mut acts);
                }
                self.tree_node(ui, n, 0, &mut acts);
            }
            if nf_pos >= tree.len() {
                self.no_folder_node(ui, &mut acts);
            }
            if tree.is_empty() {
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(t("Здесь пока нет папок. Новый чат можно начать и без папки, а папки добавь через «⋯» выше. Их можно раскладывать по группам перетаскиванием.", "No folders yet. You can start a chat without a folder, or add folders via “⋯” above. Drag folders into groups to organize them.")).size(12.5).color(FAINT)).wrap());
                ui.add_space(8.0);
                if hand(ui.add(egui::Button::new(RichText::new(format!("{}  {}", icon::PLUS, t("Добавить папку", "Add folder"))).color(TEXT)).fill(CARD).corner_radius(9).min_size(egui::vec2(0.0, 30.0)))).clicked() {
                    acts.push(TreeAct::AddFolder(None));
                }
            }
            // Пустое место под деревом — тоже корень; правый клик по нему: добавить папку или группу.
            let (rest, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.available_height().max(30.0)), Sense::click());
            resp.context_menu(|ui| add_menu(ui, &mut acts));
            let rest = ui.interact(rest, ui.scope_id().with("tree-rest-drop"), Sense::hover());
            if let Some(p) = rest.dnd_release_payload::<DragNode>() {
                acts.push(TreeAct::Move(p.0.clone(), None));
            }
        });

        self.drag_ghost(ui.ctx());
        for a in acts {
            match a {
                TreeAct::Select(id) => {
                    let is_group = id != NO_FOLDER && self.cfg.node(&id).is_some_and(|n| n.path.is_none());
                    if self.expanded.remove(&id) {
                        // Было открыто — закрываем сам узел и его вложенные ветки.
                        self.collapse_descendants(&id);
                    } else {
                        self.collapse_descendants(&id);
                        self.expanded.insert(id.clone());
                        if !is_group || self.open.is_none() {
                            self.select_node(&id);
                        }
                    }
                }
                TreeAct::Toggle(id) => {
                    if self.expanded.remove(&id) {
                        self.collapse_descendants(&id);
                    } else {
                        self.collapse_descendants(&id);
                        self.expanded.insert(id);
                    }
                }
                TreeAct::OpenChat(node, folder, id) => self.open_chat(&node, &folder, &id),
                TreeAct::Place(id, target, after) => {
                    if self.cfg.place_node(&id, &target, after) {
                        self.save_cfg();
                    } else if id == NO_FOLDER {
                        self.toast(t("«Без папки» можно ставить только среди верхнего уровня", "“No folder” can only sit among the top-level items"));
                    }
                }
                TreeAct::Import(node) => self.open_import(&node),
                TreeAct::TogglePin(folder, id) => {
                    self.cfg.toggle_pin(&folder, &id);
                    self.save_cfg();
                }
                TreeAct::PlacePin(id, target, after) => {
                    if self.cfg.place_pinned(&id, &target, after) {
                        self.save_cfg();
                    }
                }
                TreeAct::NewChatIn(node) => self.new_chat_in(&node),
                TreeAct::RenameChat(folder, id, name, in_pinned) => self.start_rename_in_tree(&folder, &id, &name, in_pinned),
                TreeAct::DeleteChat(folder, id, title) => self.dlg_tree = Some(TreeDlg::DeleteChat { folder, id, title }),
                TreeAct::Move(id, into) => {
                    if self.cfg.move_node(&id, into.as_deref()) {
                        if let Some(t) = into {
                            self.expanded.insert(t);
                        }
                        self.save_cfg();
                    } else if into.is_some() {
                        self.toast(if id == NO_FOLDER { t("«Без папки» нельзя вложить в группу", "“No folder” can't go into a group") } else { t("Нельзя вложить папку саму в себя", "Can't nest a folder into itself") });
                    }
                }
                TreeAct::AddFolder(parent) => self.pick_folder(parent),
                TreeAct::AddGroup(parent) => self.new_group(parent),
                TreeAct::NewDiskFolder(parent) => self.dlg_tree = Some(TreeDlg::NewDiskFolder { parent, name: String::new() }),
                TreeAct::Rename(id) => self.start_node_rename(&id),
                TreeAct::Reveal(p) => crate::proto::proc::open_url(&p.to_string_lossy()),
                TreeAct::Remove(id) => {
                    self.cfg.remove_node(&id);
                    if self.selected.as_deref() == Some(id.as_str()) {
                        self.selected = None;
                        self.switch_open(None);
                    }
                    if self.draft_folder.as_deref() == Some(id.as_str()) {
                        self.draft_folder = None;
                    }
                    self.save_cfg();
                }
            }
        }
    }

    fn tree_node(&mut self, ui: &mut Ui, n: &Node, depth: usize, acts: &mut Vec<TreeAct>) {
        let open = self.expanded.contains(&n.id);
        let is_sel = self.selected.as_deref() == Some(n.id.as_str());
        let selected = is_sel && self.open.is_none();
        // Закреплённые чаты живут в разделе «ЗАКРЕПЛЁННЫЕ» и на время закрепления уходят из папки.
        let chats: Vec<Meta> = n
            .path
            .as_ref()
            .map(|p| self.chats_of(p))
            .unwrap_or_default()
            .into_iter()
            .filter(|c| !self.cfg.is_pinned(&c.id))
            .collect();
        let chev = (!n.children.is_empty() || !chats.is_empty()).then_some(open);
        let (ic, ic_color) = match &n.path {
            Some(_) => (if open { icon::FOLDER_OPEN } else { icon::FOLDER }, if is_sel || open { TEXT } else { FAINT }),
            None => (icon::LAYERS, if is_sel || open { TEXT } else { TEXT2 }),
        };
        let missing = n.path.as_ref().is_some_and(|p| !p.is_dir());
        let color = if missing { BAD } else if is_sel { TEXT } else { TEXT2 };
        let editing = self.name_edit.as_ref().is_some_and(|e| e.target == NameTarget::Node(n.id.clone()));
        let edit = if editing { self.name_edit.as_mut().map(|e| (&mut e.text, &mut e.focus_tries, &mut e.selected)) } else { None };
        let mut row = Row::new(format!("node:{}", n.id), ic, &n.name);
        row.depth = depth;
        row.chev = chev;
        row.ic_color = ic_color;
        row.color = color;
        row.selected = selected;
        row.draggable = true;
        row.dots = true;
        row.edit = edit;
        if n.path.is_some() {
            row.plus = Some(t("Новый чат в этой папке", "New chat in this folder"));
        }
        let out = tree_row(ui, row);
        let resp = out.resp.clone();
        if self.scroll_to_node.as_deref() == Some(n.id.as_str()) {
            resp.scroll_to_me(Some(Align::Center));
            if !editing {
                self.scroll_to_node = None;
            }
        }
        match out.edit {
            Edit::Save => self.finish_name_edit(true),
            Edit::Cancel => self.finish_name_edit(false),
            Edit::Active => {}
        }

        self.row_dnd(ui, &resp, &n.id, depth, n.path.is_none(), acts);

        if !editing {
            if out.chev_clicked {
                acts.push(TreeAct::Toggle(n.id.clone()));
            } else if resp.clicked() {
                acts.push(TreeAct::Select(n.id.clone()));
            }
            if resp.double_clicked() {
                acts.push(TreeAct::Rename(n.id.clone()));
            }
            // Во время переноса подсказка с путём только мешает.
            if !egui::DragAndDrop::has_any_payload(ui.ctx()) {
                resp.clone().on_hover_text(match &n.path {
                    Some(p) if missing => format!("{}\n{}", p.display(), t("Папка не найдена на диске", "Folder not found on disk")),
                    Some(p) => p.display().to_string(),
                    None => t("Группа: в неё можно перетаскивать папки", "Group: drag folders into it").into(),
                });
            }
        }
        if out.plus.as_ref().is_some_and(|p| p.clicked()) {
            acts.push(TreeAct::NewChatIn(n.id.clone()));
        }
        resp.context_menu(|ui| node_menu(ui, n, depth, acts));
        if let Some(dots) = &out.dots {
            egui::Popup::menu(dots).width(260.0).show(|ui| node_menu(ui, n, depth, acts));
        }

        // Чаты открытой папки — прямо под ней.
        if open {
            if let Some(path) = n.path.clone() {
                for c in chats.iter().take(30) {
                    self.chat_row(ui, depth + 1, &n.id, &path, c, false, acts);
                }
            }
            for k in &n.children {
                self.tree_node(ui, k, depth + 1, acts);
            }
        } else if let Some((chat_node, chat_folder, active_chat)) = self.active_unpinned_chat_in_node(n) {
            // Если пользователь находится в незакреплённом чате внутри свёрнутой ветки,
            // оставляем этот чат видимым под свёрнутым узлом (как в Claude).
            self.chat_row(ui, depth + 1, &chat_node, &chat_folder, &active_chat, false, acts);
        }
    }

    /// Находит открытый и незакреплённый чат внутри узла (папки или группы), если он там есть.
    fn active_unpinned_chat_in_node(&mut self, n: &Node) -> Option<(String, std::path::PathBuf, Meta)> {
        let active_id = self.open.clone()?;
        if self.cfg.is_pinned(&active_id) {
            return None;
        }
        if let Some(path) = &n.path {
            if let Some(m) = self.chats_of(path).into_iter().find(|c| c.id == active_id) {
                return Some((n.id.clone(), path.clone(), m));
            }
        }
        for child in &n.children {
            if let Some(found) = self.active_unpinned_chat_in_node(child) {
                return Some(found);
            }
        }
        None
    }

    /// Строка чата: в папке, в «Без папки» и среди закреплённых.
    #[allow(clippy::too_many_arguments)]
    fn chat_row(&mut self, ui: &mut Ui, depth: usize, node: &str, folder: &std::path::Path, c: &Meta, in_pinned: bool, acts: &mut Vec<TreeAct>) {
        let active = self.open.as_deref() == Some(c.id.as_str());
        let running = self.live.get(&c.id).is_some_and(|l| l.running);
        let pinned = self.cfg.is_pinned(&c.id);
        let badge = c.provider.map(|p| p.color()).unwrap_or(FAINT);
        let editing = self.renaming.as_ref().is_some_and(|r| r.id == c.id && r.in_tree && r.in_pinned == in_pinned);
        let edit = if editing { self.renaming.as_mut().map(|r| (&mut r.text, &mut r.focus_tries, &mut r.selected)) } else { None };
        let mut row = Row::new(format!("chat:{}:{in_pinned}", c.id), if pinned || in_pinned { icon::PIN } else { icon::CHAT }, &c.title);
        row.depth = depth;
        row.ic_color = badge;
        row.color = if active { TEXT } else { TEXT2 };
        row.selected = active;
        row.running = running;
        row.naming = self.title_in_flight.contains(&c.id) && !editing;
        row.draggable = in_pinned && !editing;
        row.dots = true;
        row.edit = edit;
        let out = tree_row(ui, row);
        match out.edit {
            Edit::Save => self.finish_rename(true),
            Edit::Cancel => self.finish_rename(false),
            Edit::Active => {}
        }
        if in_pinned && !editing {
            self.pinned_dnd(ui, &out.resp, &c.id, &c.title, badge, acts);
        }
        if !editing && out.resp.clicked() {
            acts.push(TreeAct::OpenChat(node.to_string(), folder.to_path_buf(), c.id.clone()));
        }
        if !editing && out.resp.double_clicked() {
            acts.push(TreeAct::RenameChat(folder.to_path_buf(), c.id.clone(), c.title.clone(), in_pinned));
        }
        out.resp.context_menu(|ui| chat_menu(ui, folder, &c.id, &c.title, pinned, in_pinned, acts));
        if let Some(dots) = &out.dots {
            egui::Popup::menu(dots).width(230.0).show(|ui| chat_menu(ui, folder, &c.id, &c.title, pinned, in_pinned, acts));
        }
    }

    /// Перетаскивание закреплённого чата внутри раздела «Закреплённые».
    fn pinned_dnd(&mut self, ui: &mut Ui, resp: &egui::Response, id: &str, title: &str, color: Color32, acts: &mut Vec<TreeAct>) {
        if resp.drag_started() {
            egui::DragAndDrop::set_payload(ui.ctx(), DragPin { id: id.to_string(), title: title.to_string(), color });
            let grab = ui.ctx().input(|i| i.pointer.press_origin()).unwrap_or(resp.rect.center()) - resp.rect.min;
            self.drag_grab = Some((grab, resp.rect.size()));
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if egui::DragAndDrop::payload::<DragPin>(ui.ctx()).is_some_and(|p| p.id == id) {
            ui.painter().rect_filled(resp.rect, 8, SIDEBAR.gamma_multiply(0.75));
            ui.painter().rect_stroke(resp.rect.shrink(1.0), 8, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
        }
        let after = resp.ctx.pointer_hover_pos().is_some_and(|p| p.y > resp.rect.center().y);
        if let Some(p) = resp.dnd_hover_payload::<DragPin>() {
            if p.id != id {
                let r = resp.rect;
                let y = if after { r.bottom() } else { r.top() };
                let x0 = r.left() + 6.0;
                ui.painter().hline(x0..=r.right() - 4.0, y, Stroke::new(2.0, ACCENT));
                ui.painter().circle_filled(egui::pos2(x0, y), 3.5, ACCENT);
            }
        }
        if let Some(p) = resp.dnd_release_payload::<DragPin>() {
            if p.id != id {
                acts.push(TreeAct::PlacePin(p.id.clone(), id.to_string(), after));
            }
        }
    }

    /// Перетаскивание строки дерева: схватить, подсветить место и принять бросок.
    fn row_dnd(&mut self, ui: &mut Ui, resp: &egui::Response, id: &str, depth: usize, is_group: bool, acts: &mut Vec<TreeAct>) {
        if resp.drag_started() {
            egui::DragAndDrop::set_payload(ui.ctx(), DragNode(id.to_string()));
            let grab = ui.ctx().input(|i| i.pointer.press_origin()).unwrap_or(resp.rect.center()) - resp.rect.min;
            self.drag_grab = Some((grab, resp.rect.size()));
        }
        if resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        // Сама перетаскиваемая строка остаётся «местом» — приглушаем её.
        if egui::DragAndDrop::payload::<DragNode>(ui.ctx()).is_some_and(|p| p.0 == id) {
            ui.painter().rect_filled(resp.rect, 8, SIDEBAR.gamma_multiply(0.75));
            ui.painter().rect_stroke(resp.rect.shrink(1.0), 8, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
        }
        // Куда бросят. В группу — внутрь (середина строки), перед или после неё.
        // Папку в папку не вкладываем: на строке папки — только перед или после.
        let zone = |resp: &egui::Response| {
            let y = resp.ctx.pointer_hover_pos().map(|p| p.y).unwrap_or(resp.rect.center().y);
            let r = resp.rect;
            if !is_group {
                return if y < r.center().y { Zone::Before } else { Zone::After };
            }
            if y < r.top() + r.height() * 0.28 {
                Zone::Before
            } else if y > r.bottom() - r.height() * 0.28 {
                Zone::After
            } else {
                Zone::Into
            }
        };
        if let Some(p) = resp.dnd_hover_payload::<DragNode>() {
            if p.0 != id {
                let r = resp.rect;
                match zone(resp) {
                    Zone::Into => {
                        ui.painter().rect_filled(r, 8, ACCENT.gamma_multiply(0.14));
                        ui.painter().rect_stroke(r, 8, Stroke::new(1.5, ACCENT), egui::StrokeKind::Inside);
                    }
                    z => {
                        let y = if z == Zone::Before { r.top() } else { r.bottom() };
                        let x0 = r.left() + 6.0 + depth as f32 * 16.0;
                        ui.painter().hline(x0..=r.right() - 4.0, y, Stroke::new(2.0, ACCENT));
                        ui.painter().circle_filled(egui::pos2(x0, y), 3.5, ACCENT);
                    }
                }
            }
        }
        if let Some(p) = resp.dnd_release_payload::<DragNode>() {
            if p.0 != id {
                match zone(resp) {
                    Zone::Into => acts.push(TreeAct::Move(p.0.clone(), Some(id.to_string()))),
                    Zone::Before => acts.push(TreeAct::Place(p.0.clone(), id.to_string(), false)),
                    Zone::After => acts.push(TreeAct::Place(p.0.clone(), id.to_string(), true)),
                }
            }
        }
    }

    fn accounts_content_height(&self) -> f32 {
        let mut h = 0.0_f32;
        for p in Provider::ALL {
            let n = self.pool(p).len();
            if n == 0 {
                continue;
            }
            h += 32.0 + 2.0;
            if !self.cfg.collapsed_providers.contains(&p) {
                h += n as f32 * (ACC_H + 2.0);
            }
            h += 6.0;
        }
        h.max(36.0)
    }

    fn accounts_block(&mut self, ui: &mut Ui, scroll_h: f32) {
        ui.add(egui::Separator::default().spacing(6.0));
        let collapsed = self.cfg.accounts_collapsed;
        // Заголовок: свернуть/развернуть, значки при сворачивании, «+».
        let (head, hresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
        let cy = head.center().y;
        // Стрелка на одной вертикали со стрелками групп провайдеров и дерева папок (left + 14).
        widgets::glyph(ui, egui::pos2(head.left() + 14.0, cy), if collapsed { icon::RIGHT } else { icon::DOWN }, 9.0, FAINT);
        let mut x = head.left() + 26.0;
        x += text_at(ui, x, cy + 0.5, t("АККАУНТЫ", "ACCOUNTS"), 11.0, FAINT, 120.0) + 10.0;
        if collapsed {
            // Свёрнуто: только значки и число аккаунтов.
            for p in Provider::ALL {
                let n = self.pool(p).len();
                if n > 0 {
                    theme::paint_badge(ui, Rect::from_center_size(egui::pos2(x + 9.0, cy), egui::vec2(18.0, 18.0)), p);
                    x += 18.0 + 5.0;
                    x += text_at(ui, x, cy, &n.to_string(), 11.5, TEXT2, 30.0) + 10.0;
                }
            }
        }
        if hand(hresp.clone()).clicked() {
            self.cfg.accounts_collapsed = !collapsed;
            self.save_cfg();
        }
        let mut hc = ui.new_child(egui::UiBuilder::new().max_rect(head).layout(Layout::right_to_left(Align::Center)));
        let plus = widgets::icon_button(&mut hc, icon::PLUS, t("Добавить аккаунт", "Add account"), false);
        egui::Popup::menu(&plus).width(270.0).show(|ui| {
            for p in Provider::ALL {
                let installed = p.command().is_some();
                let label = if installed { format!("{}  ·  {}", p.name(), p.cli()) } else { format!("{} — {} {}", p.name(), p.cli(), t("не установлен", "is not installed")) };
                if MenuItem::new(&label).logo(p).enabled(installed).show(ui).clicked() {
                    self.add_account(p);
                    ui.close();
                }
            }
        });
        if collapsed {
            return;
        }
        // Список аккаунтов может быть длинным: прокручивается, а не вытесняет папки.
        egui::ScrollArea::vertical().id_salt("accounts-scroll").min_scrolled_height(scroll_h).max_height(scroll_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for p in Provider::ALL {
                let pool = self.pool(p);
                if pool.is_empty() {
                    continue;
                }
                let folded = self.cfg.collapsed_providers.contains(&p);
                let ok = pool.iter().filter(|a| self.logged_in(&a.id) == Some(true)).count();
                // Заголовок группы: стрелка, логотип, название, «вошли/всего» — на одной линии.
                let (gr, gresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
                if gresp.hovered() {
                    ui.painter().rect_filled(gr, 8, Color32::from_white_alpha(7));
                }
                let gcy = gr.center().y;
                widgets::glyph(ui, egui::pos2(gr.left() + 14.0, gcy), if folded { icon::RIGHT } else { icon::DOWN }, 9.0, FAINT);
                theme::paint_badge(ui, Rect::from_center_size(egui::pos2(gr.left() + 26.0 + 11.0, gcy), egui::vec2(22.0, 22.0)), p);
                let nw = text_at(ui, gr.left() + 56.0, gcy, p.name(), 14.5, TEXT, gr.width() - 104.0);
                text_at(ui, gr.left() + 56.0 + nw + 8.0, gcy, &format!("{ok}/{}", pool.len()), 11.0, FAINT, 50.0);
                let gresp = hand(gresp).on_hover_text(t("вошли / всего", "signed in / total"));
                if gresp.clicked() {
                    if folded {
                        self.cfg.collapsed_providers.retain(|x| *x != p);
                    } else {
                        self.cfg.collapsed_providers.push(p);
                    }
                    self.save_cfg();
                }
                if !folded {
                    for acc in pool {
                        self.account_row(ui, &acc);
                    }
                }
                ui.add_space(4.0);
            }
        });
    }

    fn account_row(&mut self, ui: &mut Ui, acc: &crate::config::Account) {
        let st = self.accounts.get(&acc.id);
        let logged = st.and_then(|s| s.status.logged_in) == Some(true);
        let exhausted = self.exhausted(acc, None).is_some();
        let (dot, sub) = match st.map(|s| (s.status.logged_in, s.probing)) {
            Some((Some(true), _)) => {
                let s = st.unwrap();
                let who = s.status.who.clone().unwrap_or_else(|| t("вход выполнен", "signed in").into());
                if exhausted {
                    (WARN, format!("{} · {who}", t("лимит исчерпан", "limit reached")))
                } else {
                    (OK, who)
                }
            }
            Some((Some(false), _)) => (BAD, t("вход не выполнен", "not signed in").into()),
            Some((None, true)) => (FAINT, t("проверяю…", "checking…").into()),
            _ => (FAINT, if acc.provider.command().is_none() { format!("{} {}", acc.provider.cli(), t("не установлен", "is not installed")) } else { t("нет данных", "no data").into() }),
        };
        let plan = st.and_then(|s| s.status.plan.clone()).map(|p| pretty_plan(&p));
        let editing = self.name_edit.as_ref().is_some_and(|e| e.target == NameTarget::Account(acc.id.clone()));
        let dragging = egui::DragAndDrop::has_any_payload(ui.ctx());

        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ACC_H), if editing { Sense::click() } else { Sense::click_and_drag() });
        let cy1 = rect.top() + 17.0;
        let cy2 = rect.top() + 36.0;
        // Кнопка «⋯» стоит ровно на месте точки состояния.
        let bid = ui.make_persistent_id(("acc-row", &acc.id));
        let dots_rect = Rect::from_center_size(egui::pos2(rect.right() - 14.0, cy1), egui::vec2(BTN, BTN));
        let dots = ui.interact(dots_rect, bid.with("dots"), Sense::click());
        let menu_open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&dots));
        let hover = !dragging && !editing && (ui.rect_contains_pointer(rect) || menu_open);
        let tf = ui.ctx().animate_bool_with_time(bid.with("fade"), hover, 0.12);
        if hover {
            ui.painter().rect_filled(rect, 8, Color32::from_white_alpha(7));
        }
        let x = rect.left() + 26.0;
        // Строка 1: название (или поле переименования) и точка состояния.
        let name_w = rect.right() - x - 36.0;
        if editing {
            let er = Rect::from_min_max(egui::pos2(x - 7.0, cy1 - 12.0), egui::pos2(rect.right() - 8.0, cy1 + 12.0));
            let res = self.name_edit.as_mut().map(|e| inline_edit(ui, bid.with("edit"), er, &mut e.text, &mut e.focus_tries, &mut e.selected, 14.0));
            match res {
                Some(Edit::Save) => self.finish_name_edit(true),
                Some(Edit::Cancel) => self.finish_name_edit(false),
                _ => {}
            }
        } else {
            text_at(ui, x, cy1, &acc.label, 14.0, TEXT, name_w);
        }
        if !editing {
            ui.painter().circle_filled(egui::pos2(rect.right() - 14.0, cy1), 4.0, dot.gamma_multiply(1.0 - tf));
        }
        // Строка 2: тариф плашкой и почта на одной линии.
        let mut sx = x;
        if let Some(plan) = plan.as_deref() {
            let g = layout(ui, plan, 10.5, TEXT, 90.0);
            let chip = Rect::from_min_size(egui::pos2(sx, cy2 - 8.0), egui::vec2(g.size().x + 10.0, 16.0));
            ui.painter().rect_filled(chip, 5, acc.provider.color().gamma_multiply(0.22));
            ui.painter().galley(egui::pos2(chip.left() + 5.0, cy2 - g.size().y / 2.0), g, TEXT);
            sx = chip.right() + 6.0;
        }
        text_at(ui, sx, cy2, &sub, 12.0, FAINT, rect.right() - 10.0 - sx);
        // «⋯» плавно появляется при наведении.
        if tf > 0.01 && !editing {
            if dots.hovered() || menu_open {
                ui.painter().rect_filled(dots_rect, 6, Color32::from_white_alpha((22.0 * tf) as u8));
            }
            widgets::glyph(ui, dots_rect.center(), icon::DOTS, 12.0, TEXT.gamma_multiply(tf));
            hand(dots.clone());
        }

        let r = resp;
        // Перетаскивание внутри группы задаёт порядок: сверху — кто работает первым.
        if r.drag_started() {
            egui::DragAndDrop::set_payload(ui.ctx(), DragAcc(acc.id.clone(), acc.provider));
            let grab = ui.ctx().input(|i| i.pointer.press_origin()).unwrap_or(r.rect.center()) - r.rect.min;
            self.drag_grab = Some((grab, r.rect.size()));
        }
        if r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if !editing {
            hand(r.clone());
        }
        if egui::DragAndDrop::payload::<DragAcc>(ui.ctx()).is_some_and(|p| p.0 == acc.id) {
            ui.painter().rect_filled(r.rect, 8, SIDEBAR.gamma_multiply(0.75));
            ui.painter().rect_stroke(r.rect.shrink(1.0), 8, Stroke::new(1.0, BORDER), egui::StrokeKind::Inside);
        }
        let after = |r: &egui::Response| r.ctx.pointer_hover_pos().is_some_and(|p| p.y > r.rect.center().y);
        if let Some(p) = r.dnd_hover_payload::<DragAcc>() {
            if p.1 == acc.provider && p.0 != acc.id {
                let y = if after(&r) { r.rect.bottom() } else { r.rect.top() };
                ui.painter().hline(r.rect.left() + 18.0..=r.rect.right() - 4.0, y, Stroke::new(2.0, ACCENT));
                ui.painter().circle_filled(egui::pos2(r.rect.left() + 18.0, y), 3.5, ACCENT);
            }
        }
        if let Some(p) = r.dnd_release_payload::<DragAcc>() {
            if p.1 == acc.provider && p.0 != acc.id {
                if after(&r) {
                    self.cfg.move_account_after(&p.0, &acc.id);
                } else {
                    self.cfg.move_account(&p.0, &acc.id);
                }
                self.save_cfg();
            }
        }
        if !editing && r.double_clicked() {
            self.start_account_rename(&acc.id);
        }
        if !editing && !egui::DragAndDrop::has_any_payload(ui.ctx()) && !menu_open {
            r.clone().on_hover_text(t("Правая кнопка или «⋯» — действия. Перетащи, чтобы поменять порядок: верхний аккаунт работает первым.", "Right-click or “⋯” for actions. Drag to reorder: the top account is used first."));
        }
        let mut act = None;
        r.context_menu(|ui| act = account_menu(ui, logged));
        egui::Popup::menu(&dots).width(220.0).show(|ui| act = act.take().or(account_menu(ui, logged)));
        match act {
            Some(AccAct::Login) => self.start_login(&acc.id),
            Some(AccAct::Refresh) => self.probe(&acc.id),
            Some(AccAct::Rename) => self.start_account_rename(&acc.id),
            Some(AccAct::Up) => {
                self.cfg.shift_account(&acc.id, true);
                self.save_cfg();
            }
            Some(AccAct::Down) => {
                self.cfg.shift_account(&acc.id, false);
                self.save_cfg();
            }
            Some(AccAct::Remove) => self.remove_account(&acc.id),
            None => {}
        }
    }
}

enum AccAct {
    Login,
    Refresh,
    Rename,
    Up,
    Down,
    Remove,
}

fn account_menu(ui: &mut Ui, logged: bool) -> Option<AccAct> {
    let mut a = None;
    menu_width(ui, 210.0);
    if MenuItem::new(if logged { t("Войти заново", "Sign in again") } else { t("Войти", "Sign in") }).icon(icon::SIGNIN).show(ui).clicked() {
        a = Some(AccAct::Login);
    }
    if MenuItem::new(t("Обновить данные", "Refresh")).icon(icon::REFRESH).show(ui).clicked() {
        a = Some(AccAct::Refresh);
    }
    if MenuItem::new(t("Переименовать", "Rename")).icon(icon::PENCIL).show(ui).clicked() {
        a = Some(AccAct::Rename);
    }
    if MenuItem::new(t("Выше", "Move up")).icon(icon::UP).show(ui).clicked() {
        a = Some(AccAct::Up);
    }
    if MenuItem::new(t("Ниже", "Move down")).icon(icon::DOWN).show(ui).clicked() {
        a = Some(AccAct::Down);
    }
    menu_sep(ui);
    if MenuItem::new(t("Убрать аккаунт", "Remove account")).icon(icon::TRASH).danger().show(ui).clicked() {
        a = Some(AccAct::Remove);
    }
    if a.is_some() {
        ui.close();
    }
    a
}

/// «pro» → «Pro», «g1-pro-tier»/«Google AI Pro» как есть.
pub fn pretty_plan(p: &str) -> String {
    match p.to_lowercase().as_str() {
        "pro" => "Pro".into(),
        "max" => "Max".into(),
        "plus" => "Plus".into(),
        "free" => "Free".into(),
        "team" => "Team".into(),
        "enterprise" => "Enterprise".into(),
        "business" => "Business".into(),
        _ => p.to_string(),
    }
}

impl App {
    /// Карточка, которая «оторвалась» и летит за курсором при перетаскивании.
    /// Поднятая строка: тот же размер и вид, что у строки в списке, и ровно с
    /// той точки, за которую её схватили.
    fn drag_ghost(&mut self, ctx: &egui::Context) {
        let dragging = egui::DragAndDrop::has_any_payload(ctx);
        let t = ctx.animate_bool_with_time(egui::Id::unique("drag-ghost-lift"), dragging, 0.12);
        if !dragging {
            self.drag_grab = None;
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else { return };
        let Some((grab, size)) = self.drag_grab else { return };
        enum Look {
            Folder(String, &'static str, Color32),
            Account(String, String),
        }
        let look = if let Some(p) = egui::DragAndDrop::payload::<DragNode>(ctx) {
            if p.0 == NO_FOLDER {
                Look::Folder(crate::i18n::t("Без папки", "No folder").to_string(), icon::INBOX, ACCENT)
            } else {
                let Some(n) = self.cfg.node(&p.0) else { return };
                Look::Folder(n.name.clone(), if n.path.is_none() { icon::LAYERS } else { icon::FOLDER }, ACCENT)
            }
        } else if let Some(p) = egui::DragAndDrop::payload::<DragPin>(ctx) {
            Look::Folder(p.title.clone(), icon::PIN, p.color)
        } else if let Some(p) = egui::DragAndDrop::payload::<DragAcc>(ctx) {
            let Some(a) = self.cfg.account(&p.0) else { return };
            let sub = self.accounts.get(&a.id).and_then(|s| s.status.who.clone()).unwrap_or_default();
            Look::Account(a.label.clone(), sub)
        } else {
            return;
        };
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        ctx.request_repaint();
        let rect = egui::Rect::from_min_size(pos - grab, size);
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag-ghost"));
        let p = ctx.layer_painter(layer);
        // Тень и обводка появляются плавно — карточка «приподнимается».
        let shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha((120.0 * t) as u8) };
        p.add(shadow.as_shape(rect, CornerRadius::same(8)));
        p.rect_filled(rect, 8, CARD_HI);
        p.rect_stroke(rect, 8, Stroke::new(1.0, ACCENT.gamma_multiply(0.4 + 0.4 * t)), egui::StrokeKind::Inside);
        let cy = rect.center().y;
        match look {
            Look::Folder(name, ic, ic_col) => {
                let x = rect.left() + 6.0;
                p.text(egui::pos2(x + 25.0, cy), egui::Align2::CENTER_CENTER, ic, FontId::proportional(13.0), ic_col);
                let tx = x + 40.0;
                let max_w = (rect.right() - tx - 10.0).max(10.0);
                let g = ctx.fonts_mut(|f| {
                    let mut job = egui::text::LayoutJob::simple_singleline(name, FontId::proportional(14.0), TEXT);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
                    f.layout_job(job)
                });
                p.galley(egui::pos2(tx, cy - g.size().y / 2.0), g, TEXT);
            }
            Look::Account(label, sub) => {
                let x = rect.left() + 26.0;
                p.text(egui::pos2(x, rect.top() + 17.0), egui::Align2::LEFT_CENTER, label, FontId::proportional(14.0), TEXT);
                p.text(egui::pos2(x, rect.top() + 36.0), egui::Align2::LEFT_CENTER, sub, FontId::proportional(12.0), FAINT);
            }
        }
    }
}

impl App {
    /// Закреплённые чаты сверху дерева (сворачивается, как в Claude; если свёрнуто — активный закреплённый остаётся на виду).
    fn pinned_section(&mut self, ui: &mut Ui, acts: &mut Vec<TreeAct>) {
        let collapsed = self.cfg.pinned_collapsed;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::click());
        let cy = rect.center().y;
        let tw = text_at(ui, rect.left() + 8.0, cy, t("ЗАКРЕПЛЁННЫЕ", "PINNED"), 11.0, FAINT, rect.width() - 40.0);
        widgets::glyph(ui, egui::pos2(rect.left() + 8.0 + tw + 10.0, cy), if collapsed { icon::RIGHT } else { icon::DOWN }, 8.5, FAINT);
        if hand(resp).clicked() {
            self.cfg.pinned_collapsed = !collapsed;
            self.save_cfg();
        }
        let active_id = self.open.clone();
        for p in self.cfg.pinned.clone() {
            if collapsed && active_id.as_deref() != Some(p.id.as_str()) {
                continue;
            }
            let Some(m) = self.chats_of(&p.folder).into_iter().find(|m| m.id == p.id) else { continue };
            let node = self.node_for_folder(&p.folder);
            self.chat_row(ui, 0, &node, &p.folder, &m, true, acts);
        }
    }

    /// Узел дерева для папки чата (для закреплённых и «Без папки»).
    fn node_for_folder(&self, folder: &std::path::Path) -> String {
        if folder.starts_with(crate::app::scratch_root()) {
            return NO_FOLDER.into();
        }
        fn find(nodes: &[Node], f: &std::path::Path) -> Option<String> {
            nodes.iter().find_map(|n| if n.path.as_deref() == Some(f) { Some(n.id.clone()) } else { find(&n.children, f) })
        }
        find(&self.cfg.tree, folder).unwrap_or_default()
    }

    /// «Без папки»: чаты, которым не нужна рабочая папка (как в Claude). Строку можно
    /// перетаскивать среди корневых элементов.
    fn no_folder_node(&mut self, ui: &mut Ui, acts: &mut Vec<TreeAct>) {
        let id = NO_FOLDER.to_string();
        let open = self.expanded.contains(&id);
        let is_sel = self.selected.as_deref() == Some(id.as_str());
        // Закреплённые чаты временно уходят из «Без папки» в раздел «ЗАКРЕПЛЁННЫЕ».
        let chats: Vec<(std::path::PathBuf, Meta)> = crate::app::scratch_chats()
            .into_iter()
            .filter(|(_, c)| !self.cfg.is_pinned(&c.id))
            .collect();
        let chev = (!chats.is_empty()).then_some(open);
        let mut row = Row::new("node:nofolder", icon::INBOX, t("Без папки", "No folder"));
        row.chev = chev;
        row.ic_color = if is_sel || open { TEXT } else { TEXT2 };
        row.color = if is_sel { TEXT } else { TEXT2 };
        row.selected = is_sel && self.open.is_none();
        row.draggable = true;
        row.plus = Some(t("Новый чат без папки", "New chat without a folder"));
        let out = tree_row(ui, row);
        self.row_dnd(ui, &out.resp, NO_FOLDER, 0, false, acts);
        if out.chev_clicked {
            acts.push(TreeAct::Toggle(id.clone()));
        } else if out.resp.clicked() {
            acts.push(TreeAct::Select(id.clone()));
        }
        if out.plus.as_ref().is_some_and(|p| p.clicked()) {
            acts.push(TreeAct::NewChatIn(id.clone()));
        }
        if open {
            for (folder, c) in chats.iter().take(40) {
                self.chat_row(ui, 1, &id, folder, c, false, acts);
            }
        } else if let Some(active_id) = self.open.clone() {
            if !self.cfg.is_pinned(&active_id) {
                if let Some((folder, c)) = chats.iter().find(|(_, c)| c.id == active_id) {
                    self.chat_row(ui, 1, &id, folder, c, false, acts);
                }
            }
        }
    }
}

/// Заголовок раздела слева: подпись и кнопки справа на одной линии. Возвращает его прямоугольник.
fn section_header(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) -> Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
    text_at(ui, rect.left() + 8.0, rect.center().y, title, 11.0, FAINT, rect.width() - 80.0);
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    right(&mut c);
    rect
}

/// «Добавить папку / Новая группа» — меню заголовка «ПАПКИ» и пустого места под деревом.
fn add_menu(ui: &mut Ui, acts: &mut Vec<TreeAct>) {
    menu_width(ui, 220.0);
    if MenuItem::new(t("Добавить папку…", "Add folder…")).icon(icon::FOLDER).show(ui).clicked() {
        acts.push(TreeAct::AddFolder(None));
        ui.close();
    }
    if MenuItem::new(t("Новая группа", "New group")).icon(icon::LAYERS).show(ui).clicked() {
        acts.push(TreeAct::AddGroup(None));
        ui.close();
    }
}

fn node_menu(ui: &mut Ui, n: &Node, depth: usize, acts: &mut Vec<TreeAct>) {
    menu_width(ui, 260.0);
    let is_group = n.path.is_none();
    if n.path.is_some() && MenuItem::new(t("Новый чат", "New chat")).icon(icon::EDIT).show(ui).clicked() {
        acts.push(TreeAct::NewChatIn(n.id.clone()));
        ui.close();
    }
    if is_group && MenuItem::new(t("Добавить папку в группу…", "Add a folder to the group…")).icon(icon::FOLDER).show(ui).clicked() {
        acts.push(TreeAct::AddFolder(Some(n.id.clone())));
        ui.close();
    }
    if is_group && MenuItem::new(t("Новая группа внутри", "New group inside")).icon(icon::LAYERS).show(ui).clicked() {
        acts.push(TreeAct::AddGroup(Some(n.id.clone())));
        ui.close();
    }
    if n.path.is_some() && MenuItem::new(t("Создать подпапку на диске…", "Create a subfolder on disk…")).icon(icon::PLUS).show(ui).clicked() {
        acts.push(TreeAct::NewDiskFolder(n.id.clone()));
        ui.close();
    }
    if n.path.is_some() && MenuItem::new(t("Импорт из Claude Code…", "Import from Claude Code…")).icon(icon::DOWNLOAD).show(ui).clicked() {
        acts.push(TreeAct::Import(n.id.clone()));
        ui.close();
    }
    menu_sep(ui);
    if MenuItem::new(t("Переименовать", "Rename")).icon(icon::PENCIL).show(ui).clicked() {
        acts.push(TreeAct::Rename(n.id.clone()));
        ui.close();
    }
    if depth > 0 && MenuItem::new(t("Вынести наверх", "Move to top level")).icon(icon::UP).show(ui).clicked() {
        acts.push(TreeAct::Move(n.id.clone(), None));
        ui.close();
    }
    if let Some(p) = &n.path {
        if MenuItem::new(t("Открыть в файловом менеджере", "Open in file manager")).icon(icon::FOLDER_OPEN).show(ui).clicked() {
            acts.push(TreeAct::Reveal(p.clone()));
            ui.close();
        }
    }
    menu_sep(ui);
    let r = MenuItem::new(t("Убрать из дерева", "Remove from the tree")).icon(icon::CROSS).danger().show(ui).on_hover_text(t("Папка на диске останется", "The folder on disk stays"));
    if r.clicked() {
        acts.push(TreeAct::Remove(n.id.clone()));
        ui.close();
    }
}

fn chat_menu(ui: &mut Ui, folder: &std::path::Path, id: &str, title: &str, pinned: bool, in_pinned: bool, acts: &mut Vec<TreeAct>) {
    menu_width(ui, 220.0);
    if MenuItem::new(if pinned { t("Открепить", "Unpin") } else { t("Закрепить", "Pin") }).icon(icon::PIN).show(ui).clicked() {
        acts.push(TreeAct::TogglePin(folder.to_path_buf(), id.to_string()));
        ui.close();
    }
    if MenuItem::new(t("Переименовать", "Rename")).icon(icon::PENCIL).show(ui).clicked() {
        acts.push(TreeAct::RenameChat(folder.to_path_buf(), id.to_string(), title.to_string(), in_pinned));
        ui.close();
    }
    menu_sep(ui);
    if MenuItem::new(t("Удалить чат", "Delete chat")).icon(icon::TRASH).danger().show(ui).clicked() {
        acts.push(TreeAct::DeleteChat(folder.to_path_buf(), id.to_string(), title.to_string()));
        ui.close();
    }
}

pub fn section_label(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).size(11.0).color(FAINT));
}

/// Строка дерева: отступ, стрелка, значок, текст и подпись справа. При наведении подпись
/// плавно уступает место маленьким кнопкам «+» и «⋯»; фон строки при этом не меняется.
fn tree_row(ui: &mut Ui, r: Row) -> RowOut {
    let w = ui.available_width();
    let sense = if r.draggable && r.edit.is_none() { Sense::click_and_drag() } else { Sense::click() };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, ROW_H), sense);
    let ctx = ui.ctx().clone();
    let dragging = egui::DragAndDrop::has_any_payload(&ctx);
    let editing = r.edit.is_some();
    let cy = rect.center().y;
    // Кнопки строки: стоят над самой строкой, поэтому «наведена ли строка» считаем по курсору.
    let bid = ui.make_persistent_id(("row-btn", &r.salt));
    let dots_rect = Rect::from_center_size(egui::pos2(rect.right() - 6.0 - BTN / 2.0, cy), egui::vec2(BTN, BTN));
    let plus_rect = dots_rect.translate(egui::vec2(if r.dots { -BTN - 2.0 } else { 0.0 }, 0.0));
    let dots = r.dots.then(|| ui.interact(dots_rect, bid.with("dots"), Sense::click()));
    let plus = r.plus.map(|_| ui.interact(plus_rect, bid.with("plus"), Sense::click()));
    let menu_open = dots.as_ref().is_some_and(|d| egui::Popup::is_id_open(&ctx, egui::Popup::default_response_id(d)));
    let hover = !dragging && !editing && (ui.rect_contains_pointer(rect) || menu_open);
    let tf = ctx.animate_bool_with_time(bid.with("fade"), hover, 0.12);

    let p = ui.painter_at(rect);
    if r.selected {
        p.rect_filled(rect, CornerRadius::same(8), CARD_HI);
    } else if hover {
        p.rect_filled(rect, CornerRadius::same(8), Color32::from_white_alpha(7));
    }
    if resp.hovered() && !dragging && !editing {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let x0 = rect.left() + 6.0 + r.depth as f32 * 16.0;
    let mut chev_clicked = false;
    if let Some(open) = r.chev {
        let cr = Rect::from_center_size(egui::pos2(x0 + 8.0, cy), egui::vec2(18.0, ROW_H));
        widgets::glyph_on(&p, ui, cr.center(), if open { icon::DOWN } else { icon::RIGHT }, 9.0, FAINT);
        if resp.clicked() && ui.input(|i| i.pointer.interact_pos()).is_some_and(|pos| cr.contains(pos)) {
            chev_clicked = true;
        }
    }
    widgets::glyph_on(&p, ui, egui::pos2(x0 + 25.0, cy), r.ic, 13.0, r.ic_color);
    let tx = x0 + 40.0;

    let mut edit_out = Edit::Active;
    if let Some((text, tries, selected)) = r.edit {
        let er = Rect::from_min_max(egui::pos2(tx - 7.0, rect.top() + 3.0), egui::pos2(rect.right() - 6.0, rect.bottom() - 3.0));
        edit_out = inline_edit(ui, bid.with("edit"), er, text, tries, selected, 14.0);
    } else {
        let n_btn = r.dots as usize as f32 + r.plus.is_some() as usize as f32;
        let base_reserve = if r.running { 28.0 } else { 8.0 };
        let btn_reserve = if n_btn > 0.0 { 6.0 + n_btn * (BTN + 2.0) + 4.0 } else { base_reserve };
        let reserve = base_reserve + (btn_reserve - base_reserve) * tf;
        let max_w = (rect.right() - tx - reserve).max(10.0);
        if r.naming {
            let bar = Rect::from_min_max(egui::pos2(tx, cy - 7.0), egui::pos2(tx + max_w.min(170.0), cy + 7.0));
            widgets::shimmer(ui, &p, bar, 7);
        } else {
            let g = layout(ui, r.text, 14.0, r.color, max_w);
            p.galley(egui::pos2(tx, cy - g.size().y / 2.0), g, r.color);
        }
        // Точка «идёт ответ» прячется, когда на её месте появляются кнопки.
        if r.running {
            let a = 1.0 - tf;
            if a > 0.01 {
                p.circle_filled(egui::pos2(rect.right() - 14.0, cy), 3.5, ACCENT.gamma_multiply(a));
            }
        }
    }
    // Кнопки: маленькие, скруглённые, с мягким появлением.
    let mut plus_out = None;
    let mut dots_out = None;
    if tf > 0.01 && !editing {
        for (rr, ic, resp_b, open) in [(Some(dots_rect), icon::DOTS, dots.as_ref(), menu_open), (r.plus.map(|_| plus_rect), icon::PLUS, plus.as_ref(), false)] {
            let (Some(rr), Some(b)) = (rr, resp_b) else { continue };
            if b.hovered() || open {
                p.rect_filled(rr, 6, Color32::from_white_alpha((22.0 * tf) as u8));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            widgets::glyph_on(&p, ui, rr.center(), ic, 12.0, TEXT.gamma_multiply(tf));
        }
    }
    if hover {
        plus_out = plus.map(|b| match r.plus {
            Some(tip) => b.on_hover_text(tip),
            None => b,
        });
        dots_out = dots.map(|b| b.on_hover_text(t("Действия", "Actions")));
    } else {
        dots_out = dots_out.or(dots);
        plus_out = plus_out.or(plus);
    }
    RowOut { resp, chev_clicked, plus: plus_out, dots: dots_out, edit: edit_out }
}
