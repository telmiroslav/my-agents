//! Центр: чат, карточки разрешений и поле ввода с выбором модели.

use super::theme::{self, icon, *};
use super::widgets::{self, checkbox, hand, icon_button, menu_header, menu_sep, menu_width, primary_button, soft_button, square_button, submenu, switch_row, MenuItem, Pill};
use crate::app::{App, Editing, Pick};
use crate::i18n::{self, t, Lang};
use crate::proto::{Mode, OptKind};
use crate::store::{fmt_time, Msg, Part, ToolStatus};
use egui::{Align, Color32, CornerRadius, FontId, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText, Sense, Stroke, Ui};

const COLUMN: f32 = 780.0;
/// Высота ряда кнопок под сообщением (место занято, даже когда кнопок не видно).
const ACT_H: f32 = 24.0;

/// Что нажали у сообщения: применяется после отрисовки всей переписки.
enum MsgAct {
    Copy(String),
    Edit(usize),
    /// «Повторить» ответ с номером.
    Retry(usize),
    Send { idx: usize, text: String, rollback: bool },
    Cancel,
}

impl App {
    pub fn main_area(&mut self, ui: &mut Ui) {
        let node = self.selected_node();
        match (self.open.clone(), node) {
            (Some(id), _) if self.live.contains_key(&id) => self.chat_view(ui, &id),
            (_, Some(n)) if n.path.is_none() => {
                ui.vertical_centered(|ui| {
                    ui.add_space(ui.available_height() * 0.33);
                    ui.label(RichText::new(icon::LAYERS).size(40.0).color(FAINT));
                    ui.add_space(10.0);
                    ui.label(RichText::new(&n.name).size(24.0).color(TEXT));
                    ui.label(RichText::new(t("Это группа. Перетащи в неё папки слева или добавь новые через «⋯».", "This is a group. Drag folders into it or add new ones via “⋯”.")).color(TEXT2));
                    ui.add_space(12.0);
                    if soft_button(ui, &format!("{}  {}", icon::PLUS, t("Добавить папку в группу", "Add a folder to the group"))).clicked() {
                        self.pick_folder(Some(n.id.clone()));
                    }
                });
            }
            _ => self.new_chat_screen(ui),
        }
    }

    /// Пустой новый чат: приветствие и поле ввода с выбором папки; у выбранной папки внизу её недавние чаты.
    fn new_chat_screen(&mut self, ui: &mut Ui) {
        let w = ui.available_width().min(COLUMN) - 40.0;
        let folder = self.draft_folder_node();
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.22).max(30.0));
            ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                ui.vertical_centered(|ui| match &folder {
                    Some(n) => ui.add(egui::Label::new(RichText::new(format!("{} «{}»?", t("Что делаем в", "What are we doing in"), n.name)).size(28.0).color(TEXT)).wrap()),
                    None => ui.label(RichText::new(t("Чем могу помочь?", "How can I help?")).size(28.0).color(TEXT)),
                });
            });
            ui.add_space(4.0);
            let sub = match &folder {
                Some(n) => n.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
                None => t("Чат без папки: у него будет своя временная рабочая папка", "Chat without a folder: it gets its own temporary working folder").to_string(),
            };
            ui.label(RichText::new(sub).small().color(FAINT));
            ui.add_space(22.0);
            ui.allocate_ui(egui::vec2(w, 0.0), |ui| self.composer(ui, None));
            ui.add_space(26.0);
            let Some(n) = folder else { return };
            let Some(path) = n.path.clone() else { return };
            let chats = self.chats_of(&path);
            if chats.is_empty() {
                return;
            }
            ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.label(RichText::new(t("Недавние чаты", "Recent chats")).size(13.0).color(FAINT));
                    ui.add_space(6.0);
                    for c in chats.iter().take(6) {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), Sense::click());
                        let hot = resp.hovered();
                        ui.painter().rect_filled(rect, 11, if hot { CARD_HI } else { CARD });
                        let cy = rect.center().y;
                        let col = c.provider.map(|p| p.color()).unwrap_or(FAINT);
                        widgets::glyph(ui, egui::pos2(rect.left() + 20.0, cy), icon::CHAT, 13.0, col);
                        let time = fmt_time(&c.updated_at);
                        let tg = widgets::layout(ui, &time, 11.5, FAINT, 110.0);
                        let tx = rect.left() + 38.0;
                        let max_w = (rect.right() - 14.0 - tg.size().x - 12.0 - tx).max(40.0);
                        widgets::text_at(ui, tx, cy, &c.title, 14.0, TEXT, max_w);
                        ui.painter().galley(egui::pos2(rect.right() - 14.0 - tg.size().x, cy - tg.size().y / 2.0), tg, FAINT);
                        if hand(resp).clicked() {
                            self.open_chat(&n.id, &path, &c.id);
                        }
                        ui.add_space(4.0);
                    }
                });
            });
        });
    }

    /// Выбор папки для нового чата: «Без папки», папки из дерева (по группам) и системный выбор.
    fn folder_picker(&mut self, ui: &mut Ui, max_w: f32) {
        fn has_folder(n: &crate::config::Node) -> bool {
            n.path.is_some() || n.children.iter().any(has_folder)
        }
        let cur = self.draft_folder_node();
        let (label, ic) = match &cur {
            Some(n) => (n.name.clone(), icon::FOLDER),
            None => (t("Без папки", "No folder").to_string(), icon::INBOX),
        };
        let r = Pill::new(&label).icon(ic).max_w(max_w).show(ui).on_hover_text(t("Папка, в которой агент будет работать", "The folder the agent works in"));
        let mut chosen: Option<Option<String>> = None;
        let mut browse = false;
        egui::Popup::menu(&r).width(280.0).show(|ui| {
            menu_width(ui, 280.0);
            if MenuItem::new(t("Без папки", "No folder")).icon(icon::INBOX).checked(cur.is_none()).show(ui).clicked() {
                chosen = Some(None);
                ui.close();
            }
            if self.cfg.tree.iter().any(has_folder) {
                menu_sep(ui);
                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                    fn walk(ui: &mut Ui, nodes: &[crate::config::Node], cur: &Option<crate::config::Node>, chosen: &mut Option<Option<String>>) {
                        for n in nodes {
                            if n.path.is_some() {
                                if MenuItem::new(&n.name).icon(icon::FOLDER).checked(cur.as_ref().is_some_and(|c| c.id == n.id)).show(ui).clicked() {
                                    *chosen = Some(Some(n.id.clone()));
                                    ui.close();
                                }
                            } else if has_folder(n) {
                                menu_header(ui, &n.name);
                                walk(ui, &n.children, cur, chosen);
                            }
                        }
                    }
                    walk(ui, &self.cfg.tree, &cur, &mut chosen);
                });
            }
            menu_sep(ui);
            if MenuItem::new(t("Выбрать папку…", "Choose folder…")).icon(icon::FOLDER_OPEN).show(ui).clicked() {
                browse = true;
                ui.close();
            }
        });
        if let Some(c) = chosen {
            self.set_draft_folder(c);
        }
        if browse {
            self.pick_folder(None);
        }
    }

    fn chat_view(&mut self, ui: &mut Ui, id: &str) {
        let (title, folder) = {
            let s = &self.live[id].s;
            (s.title.clone(), s.folder.clone())
        };
        // Шапка.
        Frame::NONE.inner_margin(Margin::symmetric(20, 12)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                // Название правится на месте: Enter сохраняет, Esc отменяет, щелчок мимо сохраняет.
                if self.title_in_flight.contains(id) && self.renaming.as_ref().is_none_or(|r| r.id != id) {
                    // Название придумывается: заглушка вместо копии первого сообщения.
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(220.0, 20.0), Sense::hover());
                    widgets::shimmer(ui, ui.painter(), rect, 8);
                } else if !self.rename_field(ui, id, 16.0, 380.0) {
                    let r = hand(ui.add(egui::Label::new(RichText::new(&title).size(16.0).color(TEXT)).sense(Sense::click()))).on_hover_text(t("Нажми, чтобы переименовать", "Click to rename"));
                    if r.clicked() {
                        self.start_rename(&folder, id, &title);
                    }
                }
                let folder_lbl = format!("{}  {}", icon::FOLDER, folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                let fr = hand(ui.add(egui::Label::new(RichText::new(folder_lbl).small().color(FAINT)).sense(Sense::click())))
                    .on_hover_text(format!("{}\n{}", folder.display(), t("Нажми, чтобы открыть файлы папки", "Click to browse folder files")));
                if fr.clicked() {
                    self.toggle_folder_viewer(folder.clone());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let hint = if self.cfg.show_limits { t("Скрыть лимиты", "Hide limits") } else { t("Показать лимиты", "Show limits") };
                    if icon_button(ui, icon::GAUGE, hint, self.cfg.show_limits && !self.viewer.open).clicked() {
                        if self.viewer.open {
                            self.viewer.close();
                            self.cfg.show_limits = true;
                        } else {
                            self.cfg.show_limits = !self.cfg.show_limits;
                        }
                        let _ = self.cfg.save();
                    }
                    let fhint = if self.viewer.open { t("Скрыть файлы", "Hide files") } else { t("Файлы и редактор", "Files & editor") };
                    if icon_button(ui, icon::FILE_TEXT, fhint, self.viewer.open).clicked() {
                        self.toggle_folder_viewer(folder.clone());
                    }
                });
            });
        });

        // Поле ввода прижато к низу.
        egui::Panel::bottom("composer").show_separator_line(false).frame(Frame::NONE.fill(BG).inner_margin(Margin { left: 20, right: 20, top: 6, bottom: 16 })).show(ui, |ui| {
            let w = ui.available_width().min(COLUMN);
            ui.vertical_centered(|ui| {
                ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                    ui.set_max_width(w);
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.set_max_width(w);
                        self.composer(ui, Some(id));
                    });
                });
            });
        });

        // Переписка.
        let stick = std::mem::take(&mut self.scroll_to_bottom);
        // Пока в чате идёт команда в мини-терминале, не «липнем» к низу: иначе вывод уезжает за экран.
        let term_running = self.active_cmds.values().any(|c| c.chat_id == id);
        // Ширину берём до ScrollArea: внутри неё egui помнит максимальную ширину контента
        // с прошлых кадров, из-за чего при открытии панели «Лимиты» или сужении окна
        // колонка залипала шире панели и уезжала под правую панель.
        let panel_w = ui.available_width();
        let out = egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(!term_running).show(ui, |ui| {
            let viewport = ui.clip_rect();
            let view_w = panel_w.min(viewport.width());
            ui.set_max_width(view_w);
            egui_commonmark::chat_select::begin_frame(ui, id, viewport);
            ui.style_mut().interaction.selectable_labels = false;
            let pad = ((view_w - COLUMN) / 2.0).max(20.0);
            let w = (view_w - 2.0 * pad).max(200.0);
            ui.add_space(8.0);
            ui.horizontal_top(|ui| {
                ui.add_space(pad);
                ui.allocate_ui_with_layout(egui::vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(w);
                    ui.set_max_width(w);
                    self.messages(ui, id);
                    // Вопросы агента рисуются прямо в переписке, а не в панели у поля ввода.
                    self.asks(ui, id);
                    self.approvals(ui, id);
                    self.reply_options(ui, id);
                    ui.add_space(24.0);
                });
            });
            if stick {
                ui.scroll_to_cursor(Some(Align::BOTTOM));
            }
            egui_commonmark::chat_select::end_frame(ui);
        });
        if egui_commonmark::chat_select::take_just_copied(ui.ctx()) {
            self.toast(crate::i18n::t("Скопировано", "Copied"));
        }
        // Панель «Цитировать» над выделенным текстом.
        self.quote_overlay(ui, id, out.inner_rect);
        // Правый клик по выделенному тексту в чате — быстрое «Копировать» (без перекрытия левых кликов).
        let sel_menu_id = ui.make_persistent_id(("chat-sel-ctx", id));
        let sel_pos_id = sel_menu_id.with("pos");
        let mut right_click_pos = None;
        if egui_commonmark::chat_select::has_selection(ui.ctx()) {
            right_click_pos = ui.input(|i| {
                if i.pointer.secondary_clicked() {
                    i.pointer.interact_pos().filter(|p| out.inner_rect.contains(*p))
                } else {
                    None
                }
            });
            if let Some(pos) = right_click_pos {
                ui.ctx().data_mut(|d| d.insert_temp(sel_pos_id, pos));
                egui::Popup::open_id(ui.ctx(), sel_menu_id);
            }
        } else {
            egui::Popup::close_id(ui.ctx(), sel_menu_id);
            ui.ctx().data_mut(|d| d.remove_temp::<egui::Pos2>(sel_pos_id));
        }
        if egui::Popup::is_id_open(ui.ctx(), sel_menu_id) {
            if let Some(pos) = ui.ctx().data(|d| d.get_temp::<egui::Pos2>(sel_pos_id)) {
                let mut copied_via_menu = false;
                let mut close_now = ui.input(|i| i.key_pressed(Key::Escape));
                egui::Popup::new(sel_menu_id, ui.ctx().clone(), egui::PopupAnchor::Position(pos), ui.layer_id())
                    .open_memory(right_click_pos.map(|_| egui::SetOpenCommand::Bool(true)))
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .width(190.0)
                    .show(|ui| {
                        menu_width(ui, 190.0);
                        if MenuItem::new(t("Копировать", "Copy")).icon(icon::COPY).show(ui).clicked() {
                            if let Some(txt) = egui_commonmark::chat_select::selected_text(ui.ctx()) {
                                ui.ctx().copy_text(txt);
                                copied_via_menu = true;
                            }
                            close_now = true;
                            ui.close();
                        }
                    });
                if close_now || !egui::Popup::is_id_open(ui.ctx(), sel_menu_id) {
                    egui::Popup::close_id(ui.ctx(), sel_menu_id);
                    ui.ctx().data_mut(|d| d.remove_temp::<egui::Pos2>(sel_pos_id));
                }
                if copied_via_menu {
                    self.toast(crate::i18n::t("Скопировано", "Copied"));
                }
            }
        } else {
            ui.ctx().data_mut(|d| d.remove_temp::<egui::Pos2>(sel_pos_id));
        }

        // Кнопка «вниз», когда лента прокручена вверх.
        let max_off = (out.content_size.y - out.inner_rect.height()).max(0.0);
        let down_visible = max_off - out.state.clamped_offset().y > 60.0;
        // Всплывашка («Скопировано») встаёт по центру области чата, а не окна: слева боковая панель, справа может быть просмотрщик.
        // Вплотную к полю ввода, а если видна кнопка «вниз» — над ней, чтобы не налезать на неё.
        let toast_gap = if down_visible { 62.0 } else { 14.0 };
        self.toast_at = Some((egui::pos2(out.inner_rect.center().x, out.inner_rect.bottom() - toast_gap), ui.ctx().cumulative_frame_nr()));
        if down_visible {
            let running = self.live.get(id).is_some_and(|l| l.running);
            if scroll_down_button(ui, out.inner_rect, running) {
                self.scroll_to_bottom = true;
                ui.ctx().request_repaint();
            }
        }
    }

    fn messages(&mut self, ui: &mut Ui, id: &str) {
        let from = self.live[id].show_from.min(self.live[id].s.messages.len());
        if from > 0 {
            ui.vertical_centered(|ui| {
                let b = egui::Button::new(RichText::new(format!("{}  {} ({from})", icon::UP, t("Показать ранние сообщения", "Show earlier messages"))).size(12.5).color(TEXT2)).fill(CARD).corner_radius(10).min_size(egui::vec2(0.0, 28.0));
                if hand(ui.add(b)).clicked() {
                    if let Some(l) = self.live.get_mut(id) {
                        l.show_from = l.show_from.saturating_sub(crate::app::PAGE);
                    }
                }
            });
            ui.add_space(8.0);
        }
        let msgs = self.live[id].s.messages[from..].to_vec();
        let running = self.live[id].running;
        let session_provider = self.live[id].s.provider;
        let last_answer = msgs.iter().rposition(|m| matches!(m, Msg::Assistant { .. }));
        let n = msgs.len();
        let mut act: Option<MsgAct> = None;
        let mut chip_pick: Option<String> = None;
        let today = chrono::Local::now().date_naive();
        let day_of = |m: &Msg| m.at().with_timezone(&chrono::Local).date_naive();
        let col_w = ui.available_width();
        for (i, m) in msgs.iter().enumerate() {
            egui_commonmark::chat_select::next_block(ui.ctx());
            // Разделитель дня, как в WhatsApp и Telegram: перед первым сообщением и при смене даты.
            if i == 0 || day_of(&msgs[i - 1]) != day_of(m) {
                ui.add_space(if i == 0 { 6.0 } else { 12.0 });
                day_chip(ui, &crate::store::day_label(day_of(m), today));
                ui.add_space(4.0);
            }
            ui.set_max_width(col_w);
            ui.push_id(("msg", id, from + i), |ui| match m {
                Msg::User { text, files, uuid, steered, at } => {
                    let gi = from + i;
                    ui.add_space(10.0);
                    if self.editing.as_ref().is_some_and(|e| e.chat == id && e.idx == gi) {
                        self.edit_box(ui, id, gi, files, uuid.is_some() && session_provider == Some(crate::config::Provider::Claude), &mut act);
                        ui.add_space(6.0);
                        return;
                    }
                    let mut bubble = egui::Rect::NOTHING;
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        let maxw = ui.available_width() * 0.82;
                        bubble = Frame::NONE
                            .fill(CARD_HI)
                            .corner_radius(16)
                            // У шрифта строка тяжелее снизу (место под выносные), поэтому верхний отступ чуть больше нижнего: так текст стоит по центру пузыря.
                            .inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 8 })
                            .show(ui, |ui| {
                                // Markdown занимает всю доступную ширину, поэтому ширину пузыря задаём по самой длинной строке.
                                let plain = !text.contains(['\n', '*', '_', '`', '[', ']', '<', '>', '#', '~', '|', '\\', '&', ':']) && list_marker(text).is_none() && !text.trim().is_empty();
                                // Простой текст рисуется подписью тем же шрифтом: ширину берём точно, чтобы справа не было лишнего поля.
                                let font = if plain { FontId::new(15.0, theme::chat_font_family()) } else { FontId::proportional(15.0) };
                                let widest = text.trim().split('\n').map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x).fold(0.0_f32, f32::max);
                                let listy = text.lines().any(|l| list_marker(l).is_some());
                                let img_count = files.iter().filter(|f| crate::proto::is_image(f)).count();
                                let min_w = if img_count >= 3 {
                                    420.0_f32.min(maxw)
                                } else if img_count == 2 {
                                    290.0_f32.min(maxw)
                                } else if !files.is_empty() || *steered {
                                    150.0_f32.min(maxw)
                                } else {
                                    40.0
                                };
                                let extra = if plain { 2.0 } else if listy { 34.0 } else { 6.0 };
                                let bw = (widest.ceil() + extra).max(min_w).min(maxw);
                                ui.set_width(bw);
                                ui.set_max_width(bw);
                                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                    if *steered {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(format!("{}  {}", icon::BOLT, t("на лету", "mid-turn"))).size(11.5).color(FAINT));
                                        });
                                        ui.add_space(2.0);
                                    }
                                    if !files.is_empty() {
                                        if let Some(p) = files_grid(ui, files, 140.0) {
                                            self.open_in_viewer(std::path::PathBuf::from(p));
                                        }
                                        ui.add_space(4.0);
                                    }
                                    // Короткий простой текст рисуем обычной подписью: у markdown внизу остаётся лишний отступ, и текст казался выше центра пузыря.
                                    if plain {
                                        egui_commonmark::chat_select::next_block(ui.ctx());
                                        egui_commonmark::chat_select::show_wrapped_label(ui, RichText::new(text.trim()).font(FontId::new(15.0, theme::chat_font_family())).color(TEXT));
                                    } else {
                                        ui.scope(|ui| {
                                            ui.style_mut().spacing.item_spacing.y = 6.0;
                                            widgets::show_markdown(ui, &mut self.md, &user_markdown(text));
                                        });
                                    }
                                });
                            })
                            .response
                            .rect;
                    });
                    // Кнопки под сообщением видны при наведении; место под них всегда фиксировано, чтобы сообщение не прыгало.
                    hover_action_row(ui, bubble, Layout::right_to_left(Align::Center), |c| {
                        if !running && act_button(c, icon::PENCIL, t("Изменить сообщение", "Edit message")) {
                            act = Some(MsgAct::Edit(gi));
                        }
                        if act_button(c, icon::COPY, t("Копировать", "Copy")) {
                            act = Some(MsgAct::Copy(text.clone()));
                        }
                        time_label(c, at);
                    });
                }
                Msg::Assistant { account, provider, model, effort, parts, done, error, at } => {
                    // Пустые «размышления» (старые чаты) не показываем; план — отдельной карточкой внизу, пока ход идёт.
                    let plan = parts.iter().rev().find_map(|p| match p {
                        Part::Plan { items } => Some(items.clone()),
                        _ => None,
                    });
                    let parts: Vec<Part> = parts.iter().filter(|p| !matches!(p, Part::Plan { .. }) && !is_blank_thinking(p)).cloned().collect();
                    let parts = &parts;
                    // Всё сообщение — вопрос с вариантами, и он показан карточкой: ни заголовка, ни пустого места.
                    if i + 1 == n {
                        if let Some(card) = self.reply_options_for(id) {
                            let all_in_card = !parts.is_empty() && parts.iter().all(|p| matches!(p, Part::Text { text, .. } if text.trim().is_empty() || cut_for_card(text, &card).is_some_and(|c| c.is_empty())));
                            if all_in_card {
                                return;
                            }
                        }
                    }
                    // Итоговый текст целиком ушёл в карточку вариантов: под заголовком и ходом работы ничего не рисуем, чтобы не оставлять пустоту.
                    let tail_in_card = i + 1 == n && !running && {
                        let k = parts.iter().rposition(|p| !matches!(p, Part::Text { .. } | Part::Asked { .. })).map(|x| x + 1).unwrap_or(0);
                        self.reply_options_for(id).is_some_and(|card| parts[k..].iter().all(|p| matches!(p, Part::Asked { .. }) || matches!(p, Part::Text { text, .. } if text.trim().is_empty() || cut_for_card(text, &card).is_some_and(|c| c.is_empty()))))
                    };
                    ui.add_space(6.0);
                    let start = ui.cursor().min;
                    let acc_label = self.account(account).map(|a| a.label).unwrap_or_else(|| account.clone());
                    ui.horizontal(|ui| {
                        theme::provider_badge(ui, *provider, 20.0);
                        let mut who = format!("{} · {model}", provider.name());
                        if let Some(e) = effort {
                            who.push_str(&format!(" · {e}"));
                        }
                        ui.label(RichText::new(who).size(13.0).color(TEXT2)).on_hover_text(format!("{}: {acc_label}", t("Аккаунт", "Account")));
                    });
                    ui.add_space(4.0);
                    let live_turn = !done && running && i == n - 1;
                    // После ответа: ход работы сворачивается, виден итоговый текст.
                    let k = if live_turn { 0 } else { parts.iter().rposition(|p| !matches!(p, Part::Text { .. } | Part::Asked { .. })).map(|x| x + 1).unwrap_or(0) };
                    let (work_all, fin) = parts.split_at(k);
                    // Карточки «вопрос — ответ» всегда на виду, а не внутри свёрнутого хода работы.
                    let asked_in_work: Vec<Part> = work_all.iter().filter(|p| matches!(p, Part::Asked { .. })).cloned().collect();
                    let work_vec: Vec<Part> = work_all.iter().filter(|p| !matches!(p, Part::Asked { .. })).cloned().collect();
                    let work = &work_vec[..];
                    if !work.is_empty() {
                        let tools = work.iter().filter(|p| matches!(p, Part::Tool { .. })).count();
                        let notes = work.iter().filter(|p| matches!(p, Part::Text { .. })).count();
                        let mut label = format!("{}  {}", icon::LIST, t("Ход работы", "Work log"));
                        if tools > 0 {
                            let unit = if i18n::lang() == Lang::En {
                                if tools == 1 { "action".into() } else { "actions".into() }
                            } else {
                                plural(tools, "действие", "действия", "действий")
                            };
                            label.push_str(&format!(" · {tools} {unit}"));
                        }
                        if notes > 0 {
                            let unit = if i18n::lang() == Lang::En {
                                if notes == 1 { "note".into() } else { "notes".into() }
                            } else {
                                plural(notes, "заметка", "заметки", "заметок")
                            };
                            label.push_str(&format!(" · {notes} {unit}"));
                        }
                        let ch = egui::CollapsingHeader::new(RichText::new(label).size(13.0).color(TEXT2)).id_salt(("work", id, from + i)).default_open(false).show(ui, |ui| {
                            ui.add_space(2.0);
                            self.parts_ui(ui, id, from + i, "w", work);
                        });
                        hand(ch.header_response);
                        if !tail_in_card {
                            ui.add_space(4.0);
                        }
                    }
                    for p in &asked_in_work {
                        if let Part::Asked { question, answer } = p {
                            asked_card(ui, question, answer);
                        }
                    }
                    self.parts_ui(ui, id, from + i, "f", fin);
                    // Картинки и файлы, которые агент прислал пользователю, видны всегда.
                    if !live_turn {
                        let sent: Vec<String> = work
                            .iter()
                            .filter_map(|p| match p {
                                Part::Tool { title, files, .. } if is_send_tool(title) => Some(files.clone()),
                                _ => None,
                            })
                            .flatten()
                            .collect();
                        if !sent.is_empty() {
                            ui.add_space(4.0);
                            if let Some(p) = files_grid(ui, &sent, 300.0) {
                                self.open_in_viewer(std::path::PathBuf::from(p));
                            }
                        }
                    }
                    if live_turn {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                            ui.label(RichText::new(if parts.is_empty() && plan.is_none() { t("Думает…", "Thinking…") } else { t("Работает…", "Working…") }).size(13.0).color(FAINT));
                        });
                        // План виден внизу сообщения, пока агент работает; когда ход закончен, он исчезает.
                        if let Some(items) = &plan {
                            ui.add_space(6.0);
                            plan_card(ui, items);
                        }
                    }
                    if let Some(e) = error {
                        Frame::NONE.fill(BAD.gamma_multiply(0.12)).stroke(Stroke::new(1.0, BAD.gamma_multiply(0.4))).corner_radius(10).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.label(RichText::new(format!("{}  {e}", icon::WARN)).color(BAD));
                        });
                    }
                    if live_turn {
                        ui.add_space(8.0);
                    } else if !tail_in_card {
                        let gi = from + i;
                        // Быстрые ответы — часть сообщения: сразу под текстом, выше строки с кнопками.
                        if i + 1 == n && self.reply_options_for(id).is_none() {
                            if let Some(chips) = self.reply_chips_for(id) {
                                chip_pick = self.reply_chip_row(ui, id, &chips);
                            }
                        }
                        hover_action_row(ui, egui::Rect::from_min_max(start, start), Layout::left_to_right(Align::Center), |c| {
                            if act_button(c, icon::COPY, t("Копировать", "Copy")) {
                                act = Some(MsgAct::Copy(answer_text(parts)));
                            }
                            if !running && last_answer == Some(i) && act_button(c, icon::UNDO, t("Повторить", "Retry")) {
                                act = Some(MsgAct::Retry(gi));
                            }
                            time_label(c, at);
                        });
                        ui.add_space(4.0);
                    }
                }
                Msg::Switch { from, to, handoff, at } => {
                    ui.add_space(8.0);
                    divider(ui, &format!("{}  {from}  →  {to}", icon::SWAP), if *handoff { Some(format!("{} · {}", t("история передана", "history handed off"), fmt_time(at))) } else { Some(fmt_time(at)) });
                    ui.add_space(8.0);
                }
                Msg::Notice { text, .. } => {
                    ui.vertical_centered(|ui| ui.label(RichText::new(text).size(12.0).color(FAINT)));
                }
            });
        }
        match act {
            Some(MsgAct::Copy(t)) => {
                ui.ctx().copy_text(t);
                self.toast(crate::i18n::t("Скопировано", "Copied"));
            }
            Some(MsgAct::Edit(gi)) => {
                if let Some(Msg::User { text, .. }) = self.live[id].s.messages.get(gi) {
                    self.editing = Some(Editing { chat: id.to_string(), idx: gi, text: text.clone(), rollback: false, fresh: true });
                }
            }
            Some(MsgAct::Retry(gi)) => {
                if let Some(u) = self.live[id].s.user_before(gi) {
                    let _ = self.resend_from(id, u, None, false);
                }
            }
            Some(MsgAct::Send { idx, text, rollback }) => {
                let _ = self.resend_from(id, idx, Some(text), rollback);
            }
            Some(MsgAct::Cancel) => self.editing = None,
            None => {}
        }
        if let Some(text) = chip_pick {
            // Набранный черновик и вложения не пропадают: чип уходит отдельным сообщением, а черновик остаётся в поле.
            let draft = std::mem::replace(&mut self.composer, text);
            let files = std::mem::take(&mut self.attachments);
            self.send();
            self.composer = draft;
            self.attachments = files;
        }
        self.queued_messages(ui, id);
    }

    /// Сообщения, поставленные в очередь, пока агент работает (или приостановленные после «Стоп»).
    fn queued_messages(&mut self, ui: &mut Ui, id: &str) {
        enum QueueAct {
            SendNow(usize),
            Edit(usize),
            Cancel(usize),
        }
        let (queue, running, interrupting, can_steer) = match self.live.get(id) {
            Some(l) if l.queue.iter().any(|q| !q.silent) => (
                l.queue.iter().enumerate().filter(|(_, q)| !q.silent).map(|(i, q)| (i, q.clone())).collect::<Vec<_>>(),
                l.running,
                l.interrupt_for_queue,
                l.approvals.is_empty() && l.asks.is_empty() && l.agent.as_ref().is_some_and(|a| a.can_steer()),
            ),
            _ => return,
        };
        let mut act: Option<QueueAct> = None;
        for (vis_idx, (qi, q)) in queue.iter().enumerate() {
            let qi = *qi;
            ui.add_space(10.0);
            let sending_now = vis_idx == 0 && interrupting && running;
            let file_strs: Vec<String> = q.files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let maxw = ui.available_width() * 0.82;
                Frame::NONE
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, if sending_now { ACCENT.gamma_multiply(0.5) } else { BORDER_HI }))
                    .corner_radius(16)
                    .inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 8 })
                    .show(ui, |ui| {
                        let widest = q.text.split('\n').map(|l| ui.painter().layout_no_wrap(l.to_string(), FontId::proportional(15.0), TEXT).size().x).fold(0.0_f32, f32::max);
                        let listy = q.text.lines().any(|l| list_marker(l).is_some());
                        ui.set_width((widest + if listy { 34.0 } else { 6.0 }).max(190.0).min(maxw));
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            ui.horizontal(|ui| {
                                if sending_now {
                                    ui.add(egui::Spinner::new().size(11.0).color(ACCENT));
                                    ui.label(RichText::new(t("Прерываю шаг и отправляю…", "Interrupting step to send…")).size(11.5).color(TEXT2));
                                } else if running {
                                    ui.label(RichText::new(icon::DOING).size(11.5).color(ACCENT));
                                    let lbl = if queue.len() > 1 {
                                        format!("{} · #{}", t("В очереди", "Queued"), vis_idx + 1)
                                    } else {
                                        t("В очереди", "Queued").to_string()
                                    };
                                    ui.label(RichText::new(lbl).size(11.5).color(TEXT2));
                                } else {
                                    ui.label(RichText::new(icon::WARN).size(11.5).color(WARN));
                                    ui.label(RichText::new(t("В очереди (приостановлено)", "Queued (paused)")).size(11.5).color(WARN));
                                }
                            });
                            ui.add_space(4.0);
                            if !file_strs.is_empty() {
                                if let Some(p) = files_grid(ui, &file_strs, 140.0) {
                                    self.open_in_viewer(std::path::PathBuf::from(p));
                                }
                                ui.add_space(4.0);
                            }
                            ui.scope(|ui| {
                                ui.style_mut().spacing.item_spacing.y = 6.0;
                                widgets::show_markdown(ui, &mut self.md, &user_markdown(&q.text));
                            });
                        });
                    });
            });
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if act_button(ui, icon::CROSS, t("Убрать из очереди", "Remove from queue")) {
                    act = Some(QueueAct::Cancel(qi));
                }
                if act_button(ui, icon::PENCIL, t("Вернуть в поле ввода", "Move back to input")) {
                    act = Some(QueueAct::Edit(qi));
                }
                if !sending_now {
                    let lbl = format!("{}  {}", icon::BOLT, if running { t("Отправить сейчас", "Send now") } else { t("Отправить", "Send") });
                    let tip = if running {
                        if can_steer {
                            t("Дослать агенту на лету", "Steer agent immediately")
                        } else {
                            t("Прервать текущий шаг и отправить сразу", "Interrupt current step and send immediately")
                        }
                    } else {
                        t("Отправить сейчас", "Send now")
                    };
                    let b = egui::Button::new(RichText::new(lbl).size(12.0).color(TEXT)).fill(CARD_HI).stroke(Stroke::new(1.0, BORDER)).corner_radius(8).min_size(egui::vec2(0.0, ACT_H));
                    if hand(ui.add(b)).on_hover_text(tip).clicked() {
                        act = Some(QueueAct::SendNow(qi));
                    }
                }
            });
        }
        match act {
            Some(QueueAct::SendNow(qi)) => self.send_queued_now(id, qi),
            Some(QueueAct::Edit(qi)) => self.edit_queued(id, qi),
            Some(QueueAct::Cancel(qi)) => self.cancel_queued(id, qi),
            None => {}
        }
    }

    /// Сообщение пользователя в режиме правки: поле на месте пузыря, «Отмена» и «Отправить».
    fn edit_box(&mut self, ui: &mut Ui, chat: &str, gi: usize, files: &[String], can_rollback: bool, act: &mut Option<MsgAct>) {
        let Some(ed) = self.editing.as_mut() else { return };
        let te_id = egui::Id::unique(("edit_msg", chat, gi));
        let (mut send, mut cancel) = (false, false);
        Frame::NONE.fill(INPUT).stroke(Stroke::new(1.0, BORDER_HI)).corner_radius(16).inner_margin(Margin { left: 14, right: 10, top: 10, bottom: 8 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !files.is_empty() {
                let _ = files_grid(ui, files, 90.0);
                ui.add_space(4.0);
            }
            if ed.fresh {
                ui.memory_mut(|m| m.request_focus(te_id));
            }
            let focused = ui.memory(|m| m.has_focus(te_id));
            if focused {
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    cancel = true;
                }
            }
            let list_handled = focused && list_enter(ui, te_id, &mut ed.text);
            let out = multiline_text_edit(ui, te_id, &mut ed.text, 1, None);
            if ed.fresh {
                ed.fresh = false;
                let mut st = out.state.clone();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(ed.text.chars().count()))));
                st.store(ui.ctx(), te_id);
            }
            if !list_handled && focused && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift) {
                send = true;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if can_rollback {
                    checkbox(ui, &mut ed.rollback, RichText::new(t("Откатить и файлы", "Also revert files")).size(12.5).color(TEXT2))
                        .on_hover_text(t("Файлы проекта вернутся к состоянию до этого сообщения (по снимкам Claude Code)", "Project files will revert to their state before this message (using Claude Code snapshots)"));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ok = !ed.text.trim().is_empty() || !files.is_empty();
                    if primary_button(ui, t("Отправить", "Send"), ok).clicked() {
                        send = true;
                    }
                    if soft_button(ui, t("Отмена", "Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        });
        if cancel {
            *act = Some(MsgAct::Cancel);
        } else if send && (!ed.text.trim().is_empty() || !files.is_empty()) {
            *act = Some(MsgAct::Send { idx: gi, text: ed.text.clone(), rollback: ed.rollback && can_rollback });
        }
    }

    /// Название чата, которое правится на месте в шапке чата. false — чат не переименовывается здесь.
    pub fn rename_field(&mut self, ui: &mut Ui, chat: &str, size: f32, width: f32) -> bool {
        let Some(r) = self.renaming.as_mut().filter(|r| r.id == chat && !r.in_tree) else { return false };
        let te_id = egui::Id::unique(("rename_chat", chat));
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 28.0), Sense::hover());
        match widgets::inline_edit(ui, te_id, rect, &mut r.text, &mut r.focus_tries, &mut r.selected, size) {
            widgets::Edit::Save => self.finish_rename(true),
            widgets::Edit::Cancel => self.finish_rename(false),
            widgets::Edit::Active => {}
        }
        true
    }

    fn parts_ui(&mut self, ui: &mut Ui, id: &str, mi: usize, lane: &str, parts: &[Part]) {
        let mut actions: Vec<widgets::CodeAction> = Vec::new();
        // Пока под сообщением стоит карточка с вариантами, вопрос и список из текста убираем: они уже в карточке.
        let live_last = self.live.get(id).is_some_and(|l| l.running && mi + 1 == l.s.messages.len());
        let card = if self.live.get(id).is_some_and(|l| mi + 1 == l.s.messages.len()) { self.reply_options_for(id) } else { None };
        for (pi, p) in parts.iter().enumerate() {
            match p {
                Part::Text { text, .. } => {
                    // Служебная строка быстрых ответов не должна мелькать, пока текст приходит потоком.
                    let mut shown = if text.contains('[') { crate::proto::split_reply_tag(text).0 } else { text.clone() };
                    if let Some(cut) = card.as_ref().and_then(|c| cut_for_card(text, c)) {
                        if cut.is_empty() {
                            continue;
                        }
                        shown = cut;
                    } else if live_last && pi + 1 == parts.len() {
                        // Ответ ещё идёт, но хвост уже похож на вопрос со списком: не показываем его сырым, карточка появится сразу по окончании.
                        if let Some(ro) = crate::app::parse_reply_options(shown.trim()) {
                            let cut = shown.trim().lines().take(ro.keep_lines).collect::<Vec<_>>().join("\n").trim_end().to_string();
                            if cut.is_empty() {
                                continue;
                            }
                            shown = cut;
                        }
                    }
                    let text = &shown;
                    ui.scope(|ui| {
                        ui.style_mut().spacing.item_spacing.y = 8.0;
                        for (si, seg) in super::media::split_media(text).into_iter().enumerate() {
                            match seg {
                                super::media::Seg::Md(t) => {
                                    if !t.trim().is_empty() {
                                        let saved = self.live.get(id).map(|l| &l.s.cmd_runs);
                                        let mut term = widgets::CodeTermCtx {
                                            chat_id: id,
                                            key_prefix: format!("{mi}:{lane}:{pi}:{si}"),
                                            active: &mut self.active_cmds,
                                            saved,
                                            actions: &mut actions,
                                        };
                                        widgets::show_markdown_interactive(ui, &mut self.md, &t, &mut term);
                                    }
                                }
                                super::media::Seg::Files { paths, captions } => {
                                    if let Some(open_path) = media_grid(ui, &paths, &captions, 360.0) {
                                        self.open_in_viewer(std::path::PathBuf::from(open_path));
                                    }
                                }
                            }
                        }
                    });
                }
                Part::Plan { items } => plan_card(ui, items),
                Part::Asked { question, answer } => asked_card(ui, question, answer),
                Part::Thinking { text } if text.trim().is_empty() => {}
                Part::Thinking { text } => {
                    let ch = egui::CollapsingHeader::new(RichText::new(format!("{}  {}", icon::BULB, t("Размышления", "Thinking"))).size(13.0).color(FAINT)).id_salt((id, mi, lane, pi)).default_open(false).show(ui, |ui| {
                        egui_commonmark::chat_select::next_block(ui.ctx());
                        egui_commonmark::chat_select::show_wrapped_label(ui, RichText::new(text.trim()).size(13.0).color(FAINT).line_height(Some(19.0)));
                    });
                    if ch.body_returned.is_some() {
                        ui.add_space(6.0);
                    }
                    hand(ch.header_response);
                }
                Part::Tool { id: tid, title, detail, status, output, files } => self.tool_row(ui, tid, title, detail, *status, output, files),
            }
        }
        for act in actions {
            match act {
                widgets::CodeAction::Run { block_key, cmd } => self.run_code_block(id, &block_key, &cmd),
                widgets::CodeAction::Stop { full_key } => self.stop_code_block(&full_key),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tool_row(&mut self, ui: &mut Ui, tid: &str, title: &str, detail: &str, status: ToolStatus, output: &str, files: &[String]) {
        let t_low = title.to_lowercase();
        let ic = if t_low.contains("bash") || t_low.contains("команд") || t_low.contains("shell") || t_low.contains("run") {
            icon::TERMINAL
        } else if t_low.contains("edit") || t_low.contains("write") || t_low.contains("правк") || t_low.contains("patch") {
            icon::EDIT
        } else if t_low.contains("read") || t_low.contains("view") {
            icon::FILE
        } else if t_low.contains("grep") || t_low.contains("glob") || t_low.contains("search") || t_low.contains("поиск") {
            icon::SEARCH
        } else if t_low.contains("web") || t_low.contains("fetch") {
            icon::GLOBE
        } else {
            icon::TOOL
        };
        let open = self.expanded_tools.contains(tid);
        let expandable = !output.trim().is_empty() || !files.is_empty();
        let mut frame = Frame::NONE.fill(CARD).corner_radius(10).inner_margin(Margin::symmetric(10, 7)).begin(ui);
        {
            let ui = &mut frame.content_ui;
            let row_w = ui.available_width();
            ui.set_width(row_w);
            ui.set_max_width(row_w);
            let (hrect, _) = ui.allocate_exact_size(egui::vec2(row_w, 20.0), Sense::hover());
            let cy = hrect.center().y;
            widgets::glyph(ui, egui::pos2(hrect.left() + 8.0, cy), ic, 13.0, TEXT2);
            let clean_title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
            let clean_detail: String = detail.split_whitespace().collect::<Vec<_>>().join(" ");
            let show_detail = !clean_detail.is_empty() && clean_detail != clean_title;
            let right_edge = hrect.right() - 24.0;
            let title_x = hrect.left() + 24.0;
            let avail_txt = (right_edge - title_x).max(40.0);
            let title_max = if show_detail { (avail_txt * 0.45).max(120.0).min(avail_txt) } else { avail_txt };
            let tw = widgets::text_at(ui, title_x, cy, &clean_title, 13.0, TEXT, title_max);
            if show_detail {
                let dx = title_x + tw + 10.0;
                let dmax = right_edge - dx;
                if dmax > 24.0 {
                    let dg = ui.fonts_mut(|f| {
                        let mut job = egui::text::LayoutJob::simple_singleline(clean_detail, FontId::monospace(12.0), FAINT);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(dmax);
                        f.layout_job(job)
                    });
                    ui.painter().galley(egui::pos2(dx, cy - dg.size().y / 2.0), dg, FAINT);
                }
            }
            match status {
                ToolStatus::Running => {
                    let sp = egui::Rect::from_center_size(egui::pos2(hrect.right() - 8.0, cy), egui::vec2(14.0, 14.0));
                    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(sp).layout(Layout::centered_and_justified(egui::Direction::LeftToRight)));
                    c.add(egui::Spinner::new().size(12.0).color(TEXT2));
                }
                ToolStatus::Ok => widgets::glyph(ui, egui::pos2(hrect.right() - 8.0, cy), icon::CHECK, 12.0, OK),
                ToolStatus::Failed => widgets::glyph(ui, egui::pos2(hrect.right() - 8.0, cy), icon::CROSS, 12.0, BAD),
            }
            if open && !files.is_empty() {
                ui.add_space(6.0);
                if let Some(p) = files_grid(ui, files, 160.0) {
                    self.open_in_viewer(std::path::PathBuf::from(p));
                }
            }
            if open && !output.trim().is_empty() {
                ui.add_space(6.0);
                Frame::NONE.fill(Color32::from_rgb(0x1a, 0x1a, 0x19)).corner_radius(8).inner_margin(Margin::same(8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let shown: String = output.lines().take(30).collect::<Vec<_>>().join("\n");
                    ui.add(egui::Label::new(RichText::new(shown).monospace().size(12.0).color(TEXT2)).wrap().selectable(true));
                });
            }
        }
        let resp = frame.allocate_space(ui);
        let r = ui.interact(resp.rect, ui.make_persistent_id(("tool-row", tid)), if expandable { Sense::click() } else { Sense::hover() });
        if expandable && r.hovered() {
            frame.frame.fill = CARD_HI;
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        frame.paint(ui);
        if r.clicked() && expandable {
            if !self.expanded_tools.remove(tid) {
                self.expanded_tools.insert(tid.to_string());
            }
        }
        ui.add_space(3.0);
    }

    /// Вопросы агента как в Claude: плашка «Нужен ваш ответ» и список вариантов с буквами.
    /// Клик по варианту сразу отвечает (если вопрос один и без множественного выбора);
    /// «Другое…» открывает строку для своего ответа; стрелки и Enter работают с клавиатуры.
    fn asks(&mut self, ui: &mut Ui, id: &str) {
        let reqs = self.live[id].asks.clone();
        let provider = self.live[id].s.provider;
        let composer_empty = self.composer.is_empty();
        let mut result: Option<(usize, Option<Vec<Vec<String>>>)> = None;
        for (i, r) in reqs.iter().enumerate() {
            let key = r.id.to_string();
            let mut drafts = self.ask_drafts.remove(&key).unwrap_or_default();
            drafts.resize(r.questions.len(), Default::default());
            let who = provider.map(|p| p.name()).unwrap_or(t("Агент", "Agent"));
            // Плашка над карточкой.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (dot, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), Sense::hover());
                ui.painter().circle_stroke(dot.center(), 6.5, Stroke::new(1.5, WARN));
                ui.painter().circle_filled(dot.center(), 3.5, WARN);
                Frame::NONE.fill(WARN.gamma_multiply(0.16)).corner_radius(9).inner_margin(Margin::symmetric(8, 3)).show(ui, |ui| {
                    ui.label(RichText::new(t("Нужен ваш ответ", "Needs your input")).size(12.0).color(WARN));
                });
            });
            ui.add_space(6.0);
            let mut submit = false;
            let card = Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER_HI)).corner_radius(14).inner_margin(Margin { left: 6, right: 6, top: 10, bottom: 8 }).show(ui, |ui| {
                let card_w = (ui.available_width() - 14.0).min(CARD_W);
                ui.set_width(card_w);
                ui.set_max_width(card_w);
                egui::ScrollArea::vertical().id_salt(("ask-body", id, i)).max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let head = if r.title == "Вопрос" || r.title.is_empty() { format!("{who} {}", t("задаёт вопрос", "asks a question")) } else { r.title.clone() };
                    if r.questions.is_empty() {
                        Frame::NONE.inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(head).size(15.0).color(TEXT)).wrap());
                            if !r.detail.trim().is_empty() {
                                ui.add_space(4.0);
                                ui.add(egui::Label::new(RichText::new(r.detail.trim()).size(13.5).color(TEXT2)).wrap().selectable(true));
                            }
                        });
                    } else if !r.detail.trim().is_empty() {
                        Frame::NONE.inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(r.detail.trim()).size(13.5).color(TEXT2)).wrap().selectable(true));
                        });
                        ui.add_space(6.0);
                    }
                    let single = r.questions.len() == 1 && !r.questions[0].multi && !r.questions[0].options.is_empty();
                    let one_question = r.questions.len() == 1 && !r.questions[0].multi;
                    for (qi, q) in r.questions.iter().enumerate() {
                        let d = &mut drafts[qi];
                        if qi > 0 {
                            ui.add_space(10.0);
                        }
                        Frame::NONE.inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
                            if !q.header.is_empty() && q.header != q.question {
                                ui.add(egui::Label::new(RichText::new(&q.header).size(11.5).color(FAINT)).wrap());
                            }
                            ui.add(egui::Label::new(RichText::new(&q.question).size(15.0).color(TEXT)).wrap().selectable(true));
                        });
                        ui.add_space(6.0);
                        let n_rows = q.options.len() + usize::from(q.other);
                        // Клавиатура: стрелки двигают выбор, Enter выбирает (только если вводить текст не начали).
                        let mut key_pick = false;
                        if i == 0 && qi == 0 && composer_empty && !d.editing && n_rows > 0 {
                            ui.input_mut(|inp| {
                                if inp.consume_key(Modifiers::NONE, Key::ArrowDown) {
                                    d.cur = (d.cur + 1) % n_rows;
                                }
                                if inp.consume_key(Modifiers::NONE, Key::ArrowUp) {
                                    d.cur = (d.cur + n_rows - 1) % n_rows;
                                }
                                if inp.consume_key(Modifiers::NONE, Key::Enter) || inp.consume_key(Modifiers::COMMAND, Key::Enter) {
                                    key_pick = true;
                                }
                            });
                        }
                        d.cur = d.cur.min(n_rows.saturating_sub(1));
                        for (oi, (label, desc)) in q.options.iter().enumerate() {
                            let on = d.sel.contains(label);
                            let (resp, _) = option_row(ui, oi, label, desc, d.cur == oi || on, q.multi && on);
                            if resp.hovered() {
                                d.cur = oi;
                            }
                            let picked = hand(resp).clicked() || (key_pick && d.cur == oi);
                            if picked {
                                if q.multi {
                                    if on {
                                        d.sel.retain(|x| x != label);
                                    } else {
                                        d.sel.push(label.clone());
                                    }
                                } else {
                                    d.sel = vec![label.clone()];
                                    d.text.clear();
                                    d.editing = false;
                                    submit = single;
                                }
                            }
                        }
                        if q.other {
                            let oi = q.options.len();
                            let h = 44.0;
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
                            if resp.hovered() {
                                d.cur = oi;
                            }
                            if d.cur == oi {
                                ui.painter().rect_filled(rect, 10, CARD_HI);
                            }
                            let cy = rect.center().y;
                            let badge = egui::Rect::from_center_size(egui::pos2(rect.left() + 26.0, cy), egui::vec2(28.0, 28.0));
                            ui.painter().rect_filled(badge, 8, if d.cur == oi { CARD } else { CARD_HI });
                            widgets::glyph(ui, badge.center(), icon::PENCIL, 12.0, TEXT2);
                            let tx = rect.left() + 52.0;
                            if d.editing {
                                let er = egui::Rect::from_min_max(egui::pos2(tx, rect.top() + 6.0), egui::pos2(rect.right() - 12.0, rect.bottom() - 6.0));
                                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(er).layout(Layout::left_to_right(Align::Center)));
                                let hint = if q.options.is_empty() { t("Ответ…", "Answer…") } else { t("Другое…", "Something else") };
                                let te = egui::TextEdit::singleline(&mut d.text).hint_text(hint).password(q.secret).frame(Frame::NONE).desired_width(er.width()).min_size(er.size()).vertical_align(Align::Center);
                                let r = child.add(te);
                                if d.text.is_empty() && !r.has_focus() && !r.lost_focus() {
                                    r.request_focus();
                                }
                                if r.changed() && !q.multi && !d.text.is_empty() {
                                    d.sel.clear();
                                }
                                if r.has_focus() && child.input(|inp| inp.key_pressed(Key::Escape)) {
                                    d.editing = false;
                                    d.text.clear();
                                }
                                if r.lost_focus() && child.input(|inp| inp.key_pressed(Key::Enter)) && !d.text.trim().is_empty() {
                                    submit = one_question;
                                }
                            } else {
                                widgets::text_at(ui, tx, cy, if q.options.is_empty() { t("Ответ…", "Answer…") } else { t("Другое…", "Something else") }, 15.0, FAINT, rect.width() - 70.0);
                            }
                            if !d.editing && (hand(resp).clicked() || (key_pick && d.cur == oi)) {
                                d.editing = true;
                            }
                        }
                    }
                });
                // Нижняя строка: отправка для сложных вопросов и отказ.
                let all_single = r.questions.len() == 1 && !r.questions[0].multi && !r.questions[0].options.is_empty();
                let answers: Vec<Vec<String>> = r
                    .questions
                    .iter()
                    .zip(&drafts)
                    .map(|(q, d)| {
                        let mut a = d.sel.clone();
                        if q.other && !d.text.trim().is_empty() {
                            a.push(d.text.trim().to_string());
                        }
                        a
                    })
                    .collect();
                let ready = answers.iter().all(|a| !a.is_empty());
                ui.add_space(4.0);
                Frame::NONE.inner_margin(Margin::symmetric(8, 0)).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if !all_single {
                            let label = if r.questions.is_empty() { t("Подтвердить", "Confirm") } else { t("Отправить ответ", "Send answer") };
                            if primary_button(ui, label, ready || r.questions.is_empty()).clicked() {
                                submit = true;
                            }
                        }
                        if soft_button(ui, t("Отказаться", "Decline")).clicked() {
                            result = Some((i, None));
                        }
                    });
                });
                if submit && (ready || r.questions.is_empty()) {
                    result = Some((i, Some(answers)));
                }
            });
            // Новый вопрос показываем целиком, один раз.
            if self.ask_seen.insert(key.clone()) {
                card.response.scroll_to_me(Some(Align::BOTTOM));
            }
            ui.add_space(8.0);
            self.ask_drafts.insert(key, drafts);
        }
        if let Some((i, a)) = result {
            self.answer_ask(id, i, a);
        }
    }

    fn approvals(&mut self, ui: &mut Ui, id: &str) {
        let reqs = self.live[id].approvals.clone();
        let provider = self.live[id].s.provider;
        let who = provider.map(|p| p.name()).unwrap_or(t("Агент", "Agent"));
        let mut answer = None;
        for (i, r) in reqs.iter().enumerate() {
            let top = ui.cursor().top();
            if let Some(opt) = approval_card(ui, id, i, who, r) {
                answer = Some((i, opt));
            }
            // Новый запрос показываем целиком, один раз.
            if self.ask_seen.insert(format!("ap:{id}:{}", r.id)) {
                let rect = egui::Rect::from_min_max(egui::pos2(ui.max_rect().left(), top), egui::pos2(ui.max_rect().right(), ui.cursor().top()));
                ui.scroll_to_rect(rect, Some(Align::BOTTOM));
            }
            ui.add_space(8.0);
        }
        if let Some((i, opt)) = answer {
            if let Some(note) = opt.strip_prefix("note:") {
                // Отказ с заметкой: отклоняем запрос, а заметка уходит агенту следующим сообщением.
                let deny = reqs[i].options.iter().find(|o| o.kind == OptKind::Deny).map(|o| o.id.clone()).unwrap_or_else(|| "deny".into());
                self.answer(id, i, &deny);
                let saved = std::mem::replace(&mut self.composer, note.to_string());
                self.send();
                self.composer = saved;
            } else {
                self.answer(id, i, &opt);
            }
        }
    }

    /// Кнопка диктовки: нажал — идёт запись, текст появляется в поле по ходу речи; нажал ещё раз — готово.
    fn dictation_button(&mut self, ui: &mut Ui) {
        use crate::dictation::Phase;
        match self.dictation.phase {
            Phase::Idle => {
                if square_button(ui, icon::MIC, true).on_hover_text(t("Надиктовать сообщение", "Dictate a message")).clicked() {
                    self.toggle_dictation();
                }
            }
            Phase::Loading | Phase::Finishing => {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(widgets::PILL_H, widgets::PILL_H), Sense::click());
                ui.painter().rect_filled(rect, 10, CARD);
                ui.put(egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0)), egui::Spinner::new().size(16.0).color(TEXT2));
                let tip = if self.dictation.phase == Phase::Loading { t("Загружаю распознавание… (клик — отмена)", "Loading speech model… (click to cancel)") } else { t("Дописываю…", "Finishing…") };
                if hand(resp).on_hover_text(tip).clicked() && self.dictation.phase == Phase::Loading {
                    self.toggle_dictation();
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
            }
            Phase::Recording { started } => {
                let secs = started.elapsed().as_secs();
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(widgets::PILL_H, widgets::PILL_H), Sense::click());
                // Пульсирующая красная кнопка: идёт запись.
                let pulse = (ui.input(|i| i.time) * 3.0).sin() as f32 * 0.5 + 0.5;
                ui.painter().rect_filled(rect, 10, BAD.gamma_multiply(0.75 + 0.25 * pulse));
                widgets::glyph(ui, rect.center(), icon::STOP, 11.0, ON_ACCENT);
                ui.label(RichText::new(format!("{}:{:02}", secs / 60, secs % 60)).size(12.5).color(BAD));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                if hand(resp).on_hover_text(t("Остановить (Esc — отмена)", "Stop (Esc to cancel)")).clicked() {
                    self.toggle_dictation();
                }
                if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                    self.cancel_dictation();
                }
            }
        }
    }

    /// Быстрые ответы в конце хода, как в Claude Desktop: плашка с чипами и крестиком «скрыть».
    /// Всё ставится по координатам, чтобы чипы и крестик стояли ровно по центру плашки. Enter выбирает первый чип.
    fn reply_chip_row(&mut self, ui: &mut Ui, id: &str, chips: &[String]) -> Option<String> {
        let n_msgs = self.live[id].s.messages.len();
        let mut pick: Option<usize> = None;
        let mut close = false;
        ui.add_space(10.0);
        // Enter выбирает первый чип только пока в поле пусто: если уже набран текст, Enter отправляет его.
        if self.composer.is_empty() && self.attachments.is_empty() && !self.quote.as_ref().is_some_and(|q| q.open) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter)) {
            pick = Some(0);
        }
        // Плашка прозрачная, только тонкая рамка; отступы по краям крупные.
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), CHIP_H + 26.0), Sense::hover());
        ui.painter().rect_stroke(row, 16, Stroke::new(1.0, BORDER.gamma_multiply(0.8)), egui::StrokeKind::Inside);
        let cy = row.center().y;
        let mut x = row.left() + 14.0;
        for (i, label) in chips.iter().enumerate() {
            let w = reply_chip_width(ui, label, i == 0);
            let rect = egui::Rect::from_min_size(egui::pos2(x, cy - CHIP_H / 2.0), egui::vec2(w, CHIP_H));
            let resp = ui.interact(rect, ui.id().with(("reply-chip", id, n_msgs, i)), Sense::click());
            reply_chip_paint(ui, rect, label, i == 0, resp.hovered());
            if hand(resp).clicked() {
                pick = Some(i);
            }
            x += w + 10.0;
        }
        let x_rect = egui::Rect::from_center_size(egui::pos2(row.right() - 16.0 - 15.0, cy), egui::vec2(30.0, 30.0));
        let x_resp = ui.interact(x_rect, ui.id().with(("reply-chip-x", id, n_msgs)), Sense::click());
        let hot = x_resp.hovered();
        if hot {
            ui.painter().rect_filled(x_rect, 9, CARD_HI);
        }
        widgets::glyph(ui, x_rect.center(), icon::CROSS, 12.0, if hot { TEXT } else { TEXT2 });
        if hand(x_resp).on_hover_text(t("Скрыть", "Dismiss")).clicked() {
            close = true;
        }
        if self.ask_seen.insert(format!("ro:{id}:{n_msgs}")) {
            ui.scroll_to_rect(row, Some(Align::BOTTOM));
        }
        if close {
            self.reply_dismissed = Some((id.to_string(), n_msgs));
        }
        pick.map(|i| chips[i].clone())
    }

    /// Варианты, которые агент перечислил списком в конце сообщения, — карточка в переписке, как в Claude.
    /// Появляется сразу вместе с ответом (никаких дополнительных запросов к модели).
    fn reply_options(&mut self, ui: &mut Ui, id: &str) {
        // Вопрос в конце хода с короткими ответами («да / нет») — компактные чипы внутри сообщения (`reply_chip_row`), как в Claude Desktop.
        // Большая карточка A/B/«Другое…» остаётся для вопросов посреди работы и для списка вариантов из текста.
        let Some(ro) = self.reply_options_for(id) else {
            self.reply_other = None;
            return;
        };
        let n_msgs = self.live[id].s.messages.len();
        let n = ro.options.len();
        let mut pick: Option<usize> = None;
        let mut close = false;
        ui.add_space(6.0);
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
            self.reply_cur = (self.reply_cur + 1) % n;
        }
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
            self.reply_cur = (self.reply_cur + n - 1) % n;
        }
        let typing = self.reply_other.is_some();
        if !typing && !self.quote.as_ref().is_some_and(|q| q.open) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::COMMAND, Key::Enter)) {
            pick = Some(self.reply_cur.min(n - 1));
        }
        self.reply_cur = self.reply_cur.min(n - 1);
        let mut other_send: Option<String> = None;
        let mut other_cancel = false;
        let mut other_open = false;
        let mut cur = self.reply_cur;
        let card = Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER_HI)).corner_radius(14).inner_margin(Margin { left: 6, right: 6, top: 10, bottom: 8 }).show(ui, |ui| {
            let card_w = (ui.available_width() - 14.0).min(CARD_W);
            ui.set_width(card_w);
            ui.set_max_width(card_w);
            if !ro.question.is_empty() {
                Frame::NONE.inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&ro.question).size(15.0).color(TEXT)).wrap().selectable(true));
                });
                ui.add_space(6.0);
            }
            for (oi, (label, desc)) in ro.options.iter().enumerate() {
                let (resp, _) = option_row(ui, oi, label, desc, cur == oi, false);
                if resp.hovered() {
                    cur = oi;
                }
                if hand(resp).clicked() {
                    pick = Some(oi);
                }
            }
            // «Другое…»: строка превращается в поле, куда вводится свой ответ на вопрос.
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect, 10, CARD_HI);
            }
            let badge = egui::Rect::from_center_size(egui::pos2(rect.left() + 26.0, rect.center().y), egui::vec2(28.0, 28.0));
            ui.painter().rect_filled(badge, 8, CARD_HI);
            widgets::glyph(ui, badge.center(), icon::PENCIL, 12.0, TEXT2);
            let tx = rect.left() + 52.0;
            if let Some(text) = self.reply_other.as_mut() {
                let er = egui::Rect::from_min_max(egui::pos2(tx, rect.top() + 6.0), egui::pos2(rect.right() - 12.0, rect.bottom() - 6.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(er).layout(Layout::left_to_right(Align::Center)));
                let te = egui::TextEdit::singleline(text).hint_text(t("Другое…", "Something else")).frame(Frame::NONE).desired_width(er.width()).min_size(er.size()).vertical_align(Align::Center);
                let r = child.add(te);
                if text.is_empty() && !r.has_focus() && !r.lost_focus() {
                    r.request_focus();
                }
                let esc = r.has_focus() && child.input(|inp| inp.key_pressed(Key::Escape));
                if r.lost_focus() && child.input(|inp| inp.key_pressed(Key::Enter)) && !text.trim().is_empty() {
                    other_send = Some(text.trim().to_string());
                } else if esc || (r.lost_focus() && text.trim().is_empty()) {
                    other_cancel = true;
                }
            } else {
                widgets::text_at(ui, tx, rect.center().y, t("Другое…", "Something else"), 15.0, FAINT, rect.width() - 70.0);
                if hand(resp).clicked() {
                    other_open = true;
                }
            }
        });
        self.reply_cur = cur;
        let key = format!("ro:{id}:{n_msgs}");
        if self.ask_seen.insert(key) {
            card.response.scroll_to_me(Some(Align::BOTTOM));
        }
        if other_open {
            self.reply_other = Some(String::new());
        }
        if other_cancel {
            self.reply_other = None;
        }
        if close {
            self.reply_dismissed = Some((id.to_string(), n_msgs));
        }
        if let Some(text) = other_send {
            self.reply_other = None;
            self.record_reply_answer(id, &ro, &text);
            self.composer = text;
            self.reply_cur = 0;
            self.send();
            return;
        }
        if let Some(i) = pick {
            self.reply_other = None;
            let (label, _) = &ro.options[i];
            self.record_reply_answer(id, &ro, label);
            self.composer = label.clone();
            self.reply_cur = 0;
            self.send();
        }
    }

    /// Ответ на вопрос из текста агента: вопрос со списком в сообщении заменяется приглушённой карточкой «вопрос — ответ».
    fn record_reply_answer(&mut self, id: &str, ro: &crate::app::ReplyOptions, answer: &str) {
        if ro.question.is_empty() {
            return;
        }
        let Some(l) = self.live.get_mut(id) else { return };
        let Some(Msg::Assistant { parts, .. }) = l.s.last_assistant() else { return };
        if let Some(i) = parts.iter().rposition(|p| matches!(p, Part::Text { text, .. } if !text.trim().is_empty())) {
            if let Part::Text { text, .. } = &mut parts[i] {
                if let Some(cut) = cut_for_card(text, ro) {
                    if cut.is_empty() {
                        parts.remove(i);
                    } else {
                        *text = cut;
                    }
                }
            }
        }
        parts.push(Part::Asked { question: ro.question.clone(), answer: answer.to_string() });
        let _ = l.s.save();
    }

    /// Поле ввода. `chat` = None — новый чат в выбранной папке.
    pub fn composer(&mut self, ui: &mut Ui, chat: Option<&str>) {
        let running = chat.and_then(|c| self.live.get(c)).is_some_and(|l| l.running);
        let can_steer = chat.is_some_and(|c| self.can_steer_chat(c));
        let pick = self.current_pick();
        let mut send = false;
        // Файлы, брошенные на окно, — во вложения.
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for d in dropped {
            if !self.attachments.contains(&d) {
                self.attachments.push(d);
            }
        }
        Frame::NONE.fill(INPUT).stroke(Stroke::new(1.0, BORDER)).corner_radius(18).inner_margin(Margin { left: 14, right: 10, top: 12, bottom: 8 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            // Вложения над полем ввода (ровная сетка по строкам, без сползания Frame в horizontal_wrapped).
            if !self.attachments.is_empty() {
                let (remove, open) = attachment_chips(ui, &self.attachments);
                if let Some(i) = remove {
                    self.attachments.remove(i);
                } else if let Some(i) = open {
                    self.open_in_viewer(self.attachments[i].clone());
                }
                ui.add_space(6.0);
            }
            // Подсказка команд и навыков, пока набирается «/имя» (в начале или в любом месте сообщения).
            let te_id = egui::Id::unique(("composer_te", chat));
            let cursor_chars: usize = egui::TextEdit::load_state(ui.ctx(), te_id)
                .and_then(|st| st.cursor.char_range())
                .map(|cr| usize::from(cr.primary.index))
                .unwrap_or_else(|| self.composer.chars().count());
            let slash_range = crate::app::active_slash_token(&self.composer, cursor_chars).map(|(s, e, _)| (s, e));
            let items = self.command_matches(pick.provider, cursor_chars);
            let popup_open = !items.is_empty() && ui.memory(|m| m.has_focus(te_id));
            let mut insert: Option<String> = None;
            let mut moved = false;
            if popup_open {
                let n = items.len();
                self.cmd_sel = self.cmd_sel.min(n - 1);
                let (down, up, take) = ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::NONE, Key::Enter)));
                if down {
                    self.cmd_sel = (self.cmd_sel + 1) % n;
                    moved = true;
                }
                if up {
                    self.cmd_sel = (self.cmd_sel + n - 1) % n;
                    moved = true;
                }
                if take {
                    insert = Some(items[self.cmd_sel].0.clone());
                }
            } else {
                self.cmd_sel = 0;
            }
            if let Some(name) = insert.take() {
                let (next_text, next_cursor) = match slash_range {
                    Some((s, e)) => crate::app::replace_slash_token(&self.composer, s, e, &name),
                    None => {
                        let t = format!("/{name} ");
                        let c = t.chars().count();
                        (t, c)
                    }
                };
                self.composer = next_text;
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), te_id) {
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(next_cursor))));
                    egui::TextEdit::store_state(ui.ctx(), te_id, st);
                }
            }
            // Диктовка вписала текст: каретка — в конец, чтобы можно было продолжить печатать.
            if std::mem::take(&mut self.dictation.cursor_dirty) {
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), te_id) {
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(self.composer.chars().count()))));
                    egui::TextEdit::store_state(ui.ctx(), te_id, st);
                    keep_caret_visible(ui.ctx(), te_id);
                }
            }
            // Enter и Shift+Enter в строке списка («1. », «- ») продолжают список, а не отправляют.
            let focused = ui.memory(|m| m.has_focus(te_id));
            let list_handled = focused && !popup_open && list_enter(ui, te_id, &mut self.composer);
            if focused && !popup_open {
                // Shift+Insert: вставка из буфера, где может лежать картинка.
                if ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Insert)) {
                    self.paste_clipboard(ui, te_id);
                }
            }
            // Серая подсказка следующего сообщения: Tab или → вставляют её, пока поле пустое.
            let chips_shown = chat.is_some_and(|c| self.reply_chips_for(c).is_some() || self.reply_options_for(c).is_some());
            let ghost: Option<String> = if self.composer.is_empty() && !running && self.attachments.is_empty() && !chips_shown {
                self.suggest.as_ref().filter(|sg| Some(sg.chat.as_str()) == chat).and_then(|sg| sg.text.clone())
            } else {
                None
            };
            if let Some(g) = &ghost {
                if focused && !popup_open && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab) || i.consume_key(Modifiers::NONE, Key::ArrowRight)) {
                    self.composer = g.clone();
                    self.suggest = None;
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), te_id) {
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(g.chars().count()))));
                        egui::TextEdit::store_state(ui.ctx(), te_id, st);
                        keep_caret_visible(ui.ctx(), te_id);
                    }
                }
            }
            let ghost = ghost.filter(|_| self.composer.is_empty());
            if let Some(c) = chat {
                if focused && !popup_open {
                    self.history_nav(ui, te_id, c, cursor_chars);
                }
            }
            let hint = if let Some(g) = &ghost {
                g.as_str()
            } else if !running {
                crate::i18n::t("Напиши сообщение…  Enter — отправить, Shift+Enter — новая строка", "Write a message…  Enter to send, Shift+Enter for a new line")
            } else if can_steer {
                crate::i18n::t("Дописать агенту на лету…  Enter — отправить, Shift+Enter — новая строка", "Steer the agent…  Enter to send, Shift+Enter for a new line")
            } else {
                crate::i18n::t("Написать следующее сообщение…  Enter — в очередь, Shift+Enter — новая строка", "Write next message…  Enter to queue, Shift+Enter for a new line")
            };
            // Ctrl+V из браузера (WhatsApp Web и т. п.): буфер держит и image/png, и text/html
            // или blob:-ссылку (иногда в UTF-16LE с NUL-байтами). egui-winit отдаёт Event::Paste,
            // поэтому перехватываем его до TextEdit и при наличии картинки прикладываем её.
            if focused {
                let pasted = ui.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::Paste(s) => Some(s.clone()),
                        _ => None,
                    })
                });
                if let Some(text) = pasted {
                    let types = wl_paste_types();
                    if clipboard_prefers_image(&types, Some(&text)) {
                        if let Some(p) = paste_image() {
                            ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_))));
                            self.attachments.push(p);
                        }
                    } else if text.contains('\0') {
                        ui.input_mut(|i| {
                            for e in &mut i.events {
                                if let egui::Event::Paste(s) = e {
                                    *s = clean_pasted_text(s);
                                }
                            }
                        });
                    }
                }
            }
            let r = multiline_text_edit(ui, te_id, &mut self.composer, 2, Some(hint)).response;
            if popup_open && !self.composer.is_empty() {
                let clicked = command_popup(ui, &r, &items, self.cmd_sel, moved);
                if let Some(name) = clicked {
                    let (next_text, next_cursor) = match slash_range {
                        Some((s, e)) => crate::app::replace_slash_token(&self.composer, s, e, &name),
                        None => {
                            let t = format!("/{name} ");
                            let c = t.chars().count();
                            (t, c)
                        }
                    };
                    self.composer = next_text;
                    r.request_focus();
                    if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), te_id) {
                        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(next_cursor))));
                        egui::TextEdit::store_state(ui.ctx(), te_id, st);
                    }
                }
            }
            if !list_handled && r.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift) {
                send = true;
            }
            // Ctrl+V: egui-winit сам не пускает клавишу V дальше. С текстом в буфере приходит
            // Event::Paste (его вставит поле), с одной картинкой — Event::PasteImage.
            if r.has_focus() {
                let image = ui.input(|i| i.events.iter().find_map(|e| if let egui::Event::PasteImage(img) = e { Some(img.clone()) } else { None }));
                if let Some(img) = image {
                    match paste_image().or_else(|| save_color_image(&img)) {
                        Some(p) => self.attachments.push(p),
                        None => self.toast(t("Не удалось взять картинку из буфера", "Could not read image from clipboard")),
                    }
                }
            }
            if self.composer.is_empty() && !r.has_focus() && !ui.ctx().memory(|m| m.focused().is_some()) && !egui_commonmark::chat_select::has_selection(ui.ctx()) {
                r.request_focus();
            }
            ui.add_space(6.0);
            let has_input = !self.composer.trim().is_empty() || !self.attachments.is_empty();
            ui.horizontal(|ui| {
                let right_w = (if running { 82.0 } else { 42.0 }) + if self.dictation.is_recording() { 84.0 } else { 38.0 };
                let left = (ui.available_width() - right_w).max(60.0);
                // Ширина названия папки подбирается по факту: если кнопки не влезли в одну строку, в следующем кадре папка уже.
                let fw_id = egui::Id::new("composer_folder_w");
                let (fw_left, mut fw): (f32, f32) = ui.ctx().data(|d| d.get_temp(fw_id)).unwrap_or((left, 190.0));
                if (fw_left - left).abs() > 1.0 {
                    fw = 190.0;
                }
                let bar = ui.allocate_ui_with_layout(egui::vec2(left, 0.0), Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                    let plus = square_button(ui, icon::PLUS, true).on_hover_text(t("Приложить файлы или фото", "Attach files or photos"));
                    if plus.clicked() {
                        self.pick_attachments();
                    }
                    if chat.is_none() {
                        // Название папки сжимается, чтобы кнопки не переносились на вторую строку.
                        self.folder_picker(ui, fw);
                    }
                    self.model_picker(ui, &pick, running);
                    self.effort_picker(ui, &pick, running);
                    self.mode_picker(ui, &pick, running);
                });
                if chat.is_none() && bar.response.rect.height() > widgets::PILL_H * 1.5 && fw > 90.0 {
                    fw = (fw - 14.0).max(90.0);
                    ui.ctx().request_repaint();
                }
                ui.ctx().data_mut(|d| d.insert_temp(fw_id, (left, fw)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let send_hint = if !running {
                        t("Отправить (Enter)", "Send (Enter)")
                    } else if can_steer {
                        t("Отправить агенту на лету (Enter)", "Steer agent now (Enter)")
                    } else {
                        t("Поставить в очередь (Enter)", "Queue message (Enter)")
                    };
                    let send_btn = egui::Button::new(RichText::new(icon::SEND).color(if has_input { ON_ACCENT } else { FAINT }).size(13.5))
                        .fill(if has_input { ACCENT } else { CARD_HI })
                        .corner_radius(15)
                        .min_size(egui::vec2(widgets::PILL_H, widgets::PILL_H));
                    let sresp = ui.add_enabled(has_input, send_btn).on_hover_text(send_hint);
                    let sresp = if has_input { hand(sresp) } else { sresp };
                    if sresp.clicked() {
                        send = true;
                    }
                    if running {
                        let stop_btn = egui::Button::new(RichText::new(icon::STOP).color(TEXT).size(13.5))
                            .fill(CARD_HI)
                            .corner_radius(15)
                            .min_size(egui::vec2(widgets::PILL_H, widgets::PILL_H));
                        if hand(ui.add(stop_btn)).on_hover_text(t("Остановить", "Stop")).clicked() {
                            self.stop();
                        }
                    }
                    self.dictation_button(ui);
                });
            });
        });
        if send && (!self.composer.trim().is_empty() || !self.attachments.is_empty()) {
            self.send();
        }
    }

    fn model_picker(&mut self, ui: &mut Ui, pick: &Pick, running: bool) {
        let name = self.model_name(pick.provider, pick.model.as_deref());
        let r = Pill::new(&name).logo(pick.provider).enabled(!running).max_w(220.0).show(ui);
        let mut chosen: Option<Pick> = None;
        let mut login: Option<String> = None;
        let active_providers: Vec<_> = crate::config::Provider::ALL.into_iter().filter(|p| !self.pool(*p).is_empty()).collect();
        egui::Popup::menu(&r).width(310.0).show(|ui| {
            menu_width(ui, 310.0);
            for (pi, p) in active_providers.iter().copied().enumerate() {
                if pi > 0 {
                    menu_sep(ui);
                }
                let pool = self.pool(p);
                let ready = pool.iter().filter(|a| self.logged_in(&a.id) == Some(true)).count();
                let free = pool.iter().filter(|a| self.usable(a) && self.exhausted(a, None).is_none()).count();
                // Заголовок провайдера: логотип, название, состояние, при необходимости «Войти».
                let (hrect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::hover());
                let cy = hrect.center().y;
                theme::paint_badge(ui, egui::Rect::from_center_size(egui::pos2(hrect.left() + 20.0, cy), egui::vec2(20.0, 20.0)), p);
                let nw = widgets::text_at(ui, hrect.left() + 39.0, cy, p.name(), 14.5, TEXT, 120.0);
                let note = if ready == 0 {
                    t("вход не выполнен", "not signed in").to_string()
                } else if free == 0 {
                    t("лимиты исчерпаны", "limits reached").to_string()
                } else {
                    format!("{free} {} {} {}", t("из", "of"), pool.len(), t("акк.", "acc."))
                };
                let note_right = if ready == 0 { hrect.right() - 88.0 } else { hrect.right() - 10.0 };
                widgets::text_at(ui, hrect.left() + 39.0 + nw + 8.0, cy + 0.5, &note, 11.5, FAINT, (note_right - (hrect.left() + 39.0 + nw + 8.0)).max(20.0));
                if ready == 0 {
                    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(hrect.shrink2(egui::vec2(6.0, 0.0))).layout(Layout::right_to_left(Align::Center)));
                    if hand(c.add(egui::Button::new(RichText::new(format!("{}  {}", icon::SIGNIN, t("Войти", "Sign in"))).size(12.0).color(TEXT)).fill(CARD_HI).corner_radius(7).min_size(egui::vec2(0.0, 24.0)))).clicked() {
                        login = pool.first().map(|a| a.id.clone());
                        ui.close();
                    }
                }
                let (main, more) = self.split_models(p);
                if main.is_empty() {
                    Frame::NONE.inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                        ui.label(RichText::new(t("Список моделей ещё не получен", "Model list not loaded yet")).size(12.0).color(FAINT));
                    });
                }
                let mut row = |ui: &mut Ui, m: &crate::proto::ModelInfo| {
                    let sel = pick.provider == p && pick.model.as_deref() == Some(m.id.as_str());
                    let resp = MenuItem::new(&m.name).checked(sel).show(ui);
                    let resp = if m.description.is_empty() { resp } else { resp.on_hover_text(&m.description) };
                    if resp.clicked() {
                        let effort = match &pick.effort {
                            Some(e) if m.efforts.contains(e) => Some(e.clone()),
                            _ => m.default_effort.clone(),
                        };
                        let mode = if p == pick.provider { pick.mode } else { self.mode_for_provider(p) };
                        chosen = Some(Pick { provider: p, model: Some(m.id.clone()), effort, mode, ultra: pick.ultra && p == crate::config::Provider::Claude, fast: pick.fast && m.fast });
                        ui.close();
                    }
                };
                for m in &main {
                    row(ui, m);
                }
                if !more.is_empty() {
                    let label = format!("{} ({})", t("Больше моделей", "More models"), more.len());
                    submenu(ui, ("more-models", p), &label, 250.0, |ui| {
                        egui::ScrollArea::vertical().max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                            for m in &more {
                                row(ui, m);
                            }
                        });
                    });
                }
            }
        });
        if let Some(p) = chosen {
            self.set_pick(p);
        }
        if let Some(a) = login {
            self.start_login(&a);
        }
    }

    fn effort_picker(&mut self, ui: &mut Ui, pick: &Pick, running: bool) {
        let model = self.catalog(pick.provider).into_iter().find(|m| Some(m.id.as_str()) == pick.model.as_deref());
        let efforts = model.as_ref().map(|m| m.efforts.clone()).unwrap_or_default();
        let can_ultra = pick.provider == crate::config::Provider::Claude;
        let can_fast = model.as_ref().is_some_and(|m| m.fast);
        if efforts.is_empty() && !can_ultra && !can_fast {
            return;
        }
        let mut cur = pick.effort.clone().unwrap_or_else(|| "—".into());
        if pick.ultra {
            cur.push_str(" · ultracode");
        }
        if pick.fast {
            cur.push_str(" · fast");
        }
        let col = if pick.ultra || pick.fast { TEXT } else { TEXT2 };
        let r = Pill::new(&cur).icon(icon::BULB).color(col).enabled(!running).max_w(210.0).show(ui).on_hover_text(t("Уровень рассуждения и режимы этой модели", "Reasoning effort and modes for this model"));
        let mut next = pick.clone();
        egui::Popup::menu(&r).width(280.0).show(|ui| {
            menu_width(ui, 280.0);
            if !efforts.is_empty() {
                menu_header(ui, t("УРОВЕНЬ РАССУЖДЕНИЯ", "REASONING EFFORT"));
            }
            for e in &efforts {
                let sel = pick.effort.as_deref() == Some(e.as_str());
                if MenuItem::new(e).checked(sel).show(ui).clicked() {
                    next.effort = Some(e.clone());
                    ui.close();
                }
            }
            if can_ultra {
                if !efforts.is_empty() {
                    menu_sep(ui);
                }
                switch_row(
                    ui,
                    icon::BOLT,
                    "Ultracode",
                    t("Claude сам раздаёт работу субагентам и ведёт её по шагам. Тратит лимит быстрее.", "Claude delegates work to subagents step by step. Uses limit faster."),
                    &mut next.ultra,
                );
            }
            if can_fast {
                if !efforts.is_empty() || can_ultra {
                    menu_sep(ui);
                }
                switch_row(
                    ui,
                    icon::BOLT,
                    t("Быстрый режим", "Fast mode"),
                    t("Codex: ответы примерно вдвое быстрее, но лимит расходуется сильнее.", "Codex: replies about twice as fast, using more of your limit."),
                    &mut next.fast,
                );
            }
        });
        if next != *pick {
            self.set_pick(next);
        }
    }

    fn mode_picker(&mut self, ui: &mut Ui, pick: &Pick, running: bool) {
        let cur = pick.mode.normalize_for(pick.provider);
        let r = Pill::new(cur.label_for(pick.provider)).icon(icon::SHIELD).color(TEXT2).enabled(!running).max_w(190.0).show(ui).on_hover_text(cur.hint_for(pick.provider));
        let mut chosen = None;
        egui::Popup::menu(&r).width(350.0).show(|ui| {
            menu_width(ui, 350.0);
            let header = format!("{} · {}", pick.provider.cli(), t("РЕЖИМ РАЗРЕШЕНИЙ", "PERMISSION MODE"));
            menu_header(ui, &header);
            for &m in Mode::for_provider(pick.provider) {
                if MenuItem::new(m.label_for(pick.provider)).sub(m.hint_for(pick.provider)).checked(cur == m).show(ui).clicked() {
                    chosen = Some(m);
                    ui.close();
                }
            }
        });
        if let Some(m) = chosen {
            let mut p = pick.clone();
            p.mode = m;
            self.set_pick(p);
        }
    }
}

/// Выпадающий список команд над полем ввода; возвращает выбранное мышью имя.
fn command_popup(ui: &mut Ui, te: &egui::Response, items: &[(String, String)], sel: usize, moved: bool) -> Option<String> {
    let mut clicked = None;
    let width = te.rect.width().clamp(320.0, 640.0);
    egui::Area::new(egui::Id::unique("cmd_popup")).order(egui::Order::Foreground).pivot(egui::Align2::LEFT_BOTTOM).fixed_pos(te.rect.left_top() - egui::vec2(8.0, 14.0)).show(ui.ctx(), |ui| {
        Frame::NONE
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(12)
            .shadow(ui.style().visuals.popup_shadow)
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(width);
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, (name, desc)) in items.iter().enumerate() {
                        let on = i == sel;
                        let h = if desc.is_empty() { 30.0 } else { 44.0 };
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
                        let hot = resp.hovered();
                        if on {
                            ui.painter().rect_filled(rect, 8, CARD_HI);
                        } else if hot {
                            ui.painter().rect_filled(rect, 8, Color32::from_white_alpha(12));
                        }
                        let x = rect.left() + 10.0;
                        let max_w = (rect.width() - 20.0).max(40.0);
                        let cmd_text = format!("/{name}");
                        let cmd_g = ui.fonts_mut(|f| {
                            let mut job = egui::text::LayoutJob::simple_singleline(cmd_text, FontId::monospace(13.5), ACCENT);
                            job.wrap = egui::text::TextWrapping::truncate_at_width(max_w);
                            f.layout_job(job)
                        });
                        if desc.is_empty() {
                            ui.painter().galley(egui::pos2(x, rect.center().y - cmd_g.size().y / 2.0), cmd_g, ACCENT);
                        } else {
                            ui.painter().galley(egui::pos2(x, rect.top() + 5.0), cmd_g, ACCENT);
                            widgets::text_at(ui, x, rect.bottom() - 12.0, desc, 12.0, TEXT2, max_w);
                        }
                        if on && moved {
                            resp.scroll_to_me(None);
                        }
                        if hand(resp).clicked() {
                            clicked = Some(name.clone());
                        }
                    }
                });
                menu_sep(ui);
                Frame::NONE.inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
                    ui.label(RichText::new(t("↑↓ — выбор, Tab или Enter — вставить", "↑↓ to select, Tab or Enter to insert")).size(11.0).color(FAINT));
                });
            });
    });
    clicked
}

fn is_blank_thinking(p: &Part) -> bool {
    matches!(p, Part::Thinking { text } if text.trim().is_empty())
}

/// Чек-лист плана или списка дел агента.
fn plan_card(ui: &mut Ui, items: &[crate::proto::PlanItem]) {
    use crate::proto::PlanStatus;
    let done = items.iter().filter(|i| i.status == PlanStatus::Done).count();
    Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(12).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::LIST).size(13.0).color(TEXT2));
            ui.label(RichText::new(t("План", "Plan")).size(13.5).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(format!("{done} {} {}", t("из", "of"), items.len())).size(12.0).color(FAINT));
            });
        });
        ui.add_space(4.0);
        for it in items {
            ui.horizontal_top(|ui| {
                let (ic, col) = match it.status {
                    PlanStatus::Done => (icon::DONE, TEXT),
                    PlanStatus::InProgress => (icon::DOING, ACCENT),
                    PlanStatus::Pending => (icon::TODO, FAINT),
                };
                ui.add_sized([18.0, 18.0], egui::Label::new(RichText::new(ic).size(13.0).color(col)));
                let mut rt = RichText::new(&it.text).size(13.5).color(match it.status {
                    PlanStatus::Done => FAINT,
                    PlanStatus::InProgress => TEXT,
                    PlanStatus::Pending => TEXT2,
                });
                if it.status == PlanStatus::Done {
                    rt = rt.strikethrough();
                }
                ui.add(egui::Label::new(rt).wrap());
            });
        }
    });
}

/// Плашка с датой по центру ленты: «Сегодня», «Вчера», «12 декабря».
fn day_chip(ui: &mut Ui, text: &str) {
    let w = widgets::layout(ui, text, 12.5, TEXT2, 300.0).size().x + 26.0;
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::hover());
    let pill = egui::Rect::from_center_size(row.center(), egui::vec2(w, 26.0));
    ui.painter().rect_filled(pill, 13, CARD);
    widgets::glyph(ui, pill.center(), text, 12.5, TEXT2);
}

/// Время сообщения рядом с кнопками под ним; полная дата — в подсказке.
fn time_label(ui: &mut Ui, at: &chrono::DateTime<chrono::Utc>) {
    let clock = at.with_timezone(&chrono::Local).format("%H:%M").to_string();
    let w = widgets::layout(ui, &clock, 12.0, FAINT, 80.0).size().x + 6.0;
    // Время стоит почти вплотную к значкам: стандартный промежуток между виджетами здесь лишний.
    ui.spacing_mut().item_spacing.x = 0.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, ACT_H), Sense::hover());
    widgets::glyph(ui, rect.center(), &clock, 12.0, FAINT);
    resp.on_hover_text(crate::store::fmt_full(at));
}

fn divider(ui: &mut Ui, text: &str, sub: Option<String>) {
    ui.vertical_centered(|ui| {
        Frame::NONE.fill(CARD).corner_radius(14).inner_margin(Margin::symmetric(14, 6)).stroke(Stroke::new(1.0, BORDER)).show(ui, |ui| {
            ui.label(RichText::new(text).size(12.5).color(TEXT2));
            if let Some(s) = sub {
                ui.label(RichText::new(s).size(11.0).color(FAINT));
            }
        });
    });
}

fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
    let (m10, m100) = (n % 10, n % 100);
    if m10 == 1 && m100 != 11 {
        one.into()
    } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        few.into()
    } else {
        many.into()
    }
}

/// Инструменты, которыми агент отправляет файлы пользователю.
fn is_send_tool(title: &str) -> bool {
    let t = title.to_lowercase();
    t.contains("senduserfile") || t.contains("send_file") || t.contains("sendfile") || t.contains("картинка")
}

/// Значок файла по расширению.
pub fn file_icon(path: &std::path::Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => icon::IMAGE,
        "mp4" | "mov" | "webm" | "mkv" | "avi" | "m4v" | "ogv" | "flv" | "wmv" | "3gp" | "mpg" | "mpeg" => icon::VIDEO,
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "opus" | "wma" => icon::AUDIO,
        "pdf" => icon::FILE_PDF,
        "doc" | "docx" | "odt" | "rtf" => icon::FILE_WORD,
        "xls" | "xlsx" | "xlsm" | "ods" | "csv" | "tsv" => icon::FILE_EXCEL,
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "c" | "cpp" | "h" | "hpp" | "java" | "kt" | "rb" | "php" | "sh" | "bash" | "zsh" | "sql" | "html" | "css" | "scss" | "json" | "toml" | "yaml" | "yml" | "xml" => icon::FILE_CODE,
        "md" | "markdown" | "txt" | "log" | "ini" | "conf" => icon::FILE_TEXT,
        _ => icon::FILE,
    }
}

/// Картинки с подписями прямо под каждой (а не свалкой мелкого текста) и кликабельные файлы.
/// Использует фоновый кэш уменьшенных миниатюр и отсечение вне экрана, чтобы прокрутка не лагала.
/// Возвращает путь файла, если пользователь нажал открыть его.
pub fn media_grid(ui: &mut Ui, files: &[String], captions: &[String], max: f32) -> Option<String> {
    let mut clicked: Option<String> = None;
    let mut imgs: Vec<(&str, &str)> = vec![];
    let mut others: Vec<(&str, &str)> = vec![];
    for (i, f) in files.iter().enumerate() {
        let cap = captions.get(i).map(|s| s.trim()).unwrap_or("");
        if crate::proto::is_image(f) && super::media::is_file_cached(std::path::Path::new(f)) {
            imgs.push((f.as_str(), cap));
        } else {
            others.push((f.as_str(), cap));
        }
    }

    if !imgs.is_empty() {
        let avail = ui.available_width().max(80.0);
        let gap = 8.0;
        let cols = if imgs.len() >= 3 {
            ((avail / 130.0).floor() as usize).clamp(1, 3)
        } else if imgs.len() == 2 {
            if avail >= 190.0 { 2 } else { 1 }
        } else {
            1
        };
        let outer_w = if cols == 1 {
            max.min(avail)
        } else {
            ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(60.0)
        };
        let inner_w = (outer_w - 14.0).max(46.0);
        let img_h = if cols >= 2 { inner_w * 0.95 } else { (inner_w * 0.75).min(320.0) };

        for chunk in imgs.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &(f, cap) in chunk {
                    let mut frame = Frame::NONE
                        .fill(CARD)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(11)
                        .inner_margin(Margin::same(6))
                        .begin(ui);
                    {
                        let ui = &mut frame.content_ui;
                        ui.allocate_ui_with_layout(egui::vec2(inner_w, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(inner_w);
                            ui.set_max_width(inner_w);
                            let (box_rect, resp) = ui.allocate_exact_size(egui::vec2(inner_w, img_h), Sense::click());
                            if ui.is_rect_visible(box_rect) {
                                ui.painter().rect_filled(box_rect, 8, Color32::from_rgb(0x1b, 0x1b, 0x1a));
                                match super::media::thumb_texture(ui.ctx(), f) {
                                    super::media::Thumb::Ready(tex, sz) => {
                                        let scale = (box_rect.width() / sz.x.max(1.0)).min(box_rect.height() / sz.y.max(1.0));
                                        let fit = egui::vec2(sz.x * scale, sz.y * scale);
                                        let draw = egui::Rect::from_center_size(box_rect.center(), fit);
                                        egui::Image::from_texture(&tex).corner_radius(8).paint_at(ui, draw);
                                    }
                                    super::media::Thumb::Loading => {
                                        widgets::glyph(ui, box_rect.center(), icon::IMAGE, 18.0, FAINT);
                                    }
                                    super::media::Thumb::Failed => {
                                        widgets::glyph(ui, box_rect.center(), icon::WARN, 16.0, FAINT);
                                    }
                                }
                            }
                            let mut copy_now = false;
                            // Ctrl+C над картинкой копирует её, если в чате не выделен текст.
                            if resp.hovered() && !egui_commonmark::chat_select::has_selection(ui.ctx()) && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                                copy_now = true;
                            }
                            let resp = hand(resp).on_hover_text(f);
                            if resp.clicked() {
                                clicked = Some(f.to_string());
                            }
                            resp.context_menu(|ui| {
                                widgets::menu_width(ui, 220.0);
                                if MenuItem::new(t("Копировать картинку", "Copy image")).icon(icon::COPY).show(ui).clicked() {
                                    copy_now = true;
                                    ui.close();
                                }
                                if MenuItem::new(t("Открыть", "Open")).icon(icon::EXTERNAL).show(ui).clicked() {
                                    clicked = Some(f.to_string());
                                    ui.close();
                                }
                            });
                            if copy_now {
                                let ok = super::media::copy_image(std::path::Path::new(f)).is_ok();
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("img-copy-result"), ok));
                            }
                            if !cap.is_empty() {
                                ui.add_space(5.0);
                                ui.add(egui::Label::new(RichText::new(cap).size(12.5).color(TEXT2)).wrap());
                            }
                        });
                    }
                    let resp = frame.allocate_space(ui);
                    if ui.rect_contains_pointer(resp.rect) {
                        frame.frame.stroke = Stroke::new(1.0, BORDER_HI);
                    }
                    frame.paint(ui);
                }
            });
            ui.add_space(gap);
        }
    }

    if !others.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            for (f, cap) in others {
                let path = std::path::Path::new(f);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.to_string());
                let missing = !super::media::is_file_cached(path);
                let ic = file_icon(path);
                let label = if !cap.is_empty() && cap != name { format!("{cap} ({name})") } else { name };
                let (txt, col) = if missing { (format!("{ic}  {label} — {}", t("файл удалён", "file deleted")), FAINT) } else { (format!("{ic}  {label}"), TEXT) };
                let hint = if missing {
                    format!("{f}\n{}", t("Файл был во временной папке и уже удалён", "The file was in a temporary folder and has already been deleted"))
                } else {
                    format!("{f}\n{}", t("Нажми, чтобы открыть и редактировать", "Click to open and edit"))
                };
                let r = ui
                    .add(egui::Button::new(RichText::new(txt).size(13.0).color(col)).fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(9).min_size(egui::vec2(0.0, 30.0)))
                    .on_hover_text(hint);
                let r = if !missing { hand(r) } else { r };
                if r.clicked() && !missing {
                    clicked = Some(f.to_string());
                }
            }
        });
    }
    clicked
}

/// Картинки — превью (клик открывает), остальные файлы — значки с именем.
pub fn files_grid(ui: &mut Ui, files: &[String], max: f32) -> Option<String> {
    media_grid(ui, files, &[], max)
}

/// Полоса кнопок под сообщением: всегда занимает ровно `ACT_H`,
/// а сами кнопки рисуются внутри дочернего `Ui` только при наведении на `msg_rect ∪ row`.
fn hover_action_row(ui: &mut Ui, msg_rect: egui::Rect, layout: Layout, draw: impl FnOnce(&mut Ui)) {
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ACT_H), Sense::hover());
    let hover = ui.rect_contains_pointer(msg_rect.union(row));
    if hover {
        let mut c = ui.new_child(egui::UiBuilder::new().id_salt("hover_acts").max_rect(row).layout(layout));
        draw(&mut c);
    }
}

/// Маленькая кнопка-значок под сообщением; true — нажата.
fn act_button(ui: &mut Ui, ic: &str, hint: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(28.0, ACT_H), Sense::click());
    let hot = resp.hovered();
    if hot {
        ui.painter().rect_filled(rect.shrink2(egui::vec2(0.0, 1.0)), CornerRadius::same(7), CARD_HI);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    widgets::glyph(ui, rect.center(), ic, 13.0, if hot { TEXT } else { TEXT2 });
    resp.on_hover_text(hint).clicked()
}

/// Текст ответа для копирования: итоговый текст после хода работы, а если его нет — весь.
fn answer_text(parts: &[Part]) -> String {
    let texts = |ps: &[Part]| ps.iter().filter_map(|p| if let Part::Text { text, .. } = p { Some(text.trim().to_string()) } else { None }).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    let k = parts.iter().rposition(|p| !matches!(p, Part::Text { .. })).map(|x| x + 1).unwrap_or(0);
    let fin = texts(&parts[k..]);
    if fin.is_empty() {
        texts(parts)
    } else {
        fin
    }
}

/// Сообщение пользователя как markdown: списки, код, жирный. Одиночные переносы строк
/// остаются переносами (в markdown они склеились бы в пробел).
fn user_markdown(text: &str) -> String {
    let block_start = |l: &str| {
        let t = l.trim_start();
        t.starts_with("```") || t.starts_with("~~~") || t.starts_with('#') || t.starts_with('>') || t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || list_marker(l).is_some()
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut fenced = false;
    for (i, l) in lines.iter().enumerate() {
        out.push_str(l);
        let t = l.trim_start();
        let fence = t.starts_with("```") || t.starts_with("~~~");
        if fence {
            fenced = !fenced;
        }
        if i + 1 < lines.len() {
            let next = lines[i + 1];
            let hard = !fenced && !fence && !l.trim().is_empty() && !next.trim().is_empty() && !l.ends_with("  ") && !block_start(next);
            if hard {
                out.push_str("  ");
            }
            out.push('\n');
        }
    }
    out
}

/// Разбор строки списка: (отступ, маркер следующего пункта, текст этого пункта).
fn list_marker(line: &str) -> Option<(String, String, String)> {
    let body = line.trim_start_matches([' ', '\t']);
    let indent = line[..line.len() - body.len()].to_string();
    for m in ["- ", "* ", "+ "] {
        if let Some(rest) = body.strip_prefix(m) {
            // Пункт с галочкой: «- [x] дело» продолжается пустой галочкой.
            for b in ["[ ] ", "[x] ", "[X] "] {
                if let Some(r) = rest.strip_prefix(b) {
                    return Some((indent, format!("{m}[ ] "), r.to_string()));
                }
            }
            return Some((indent, m.to_string(), rest.to_string()));
        }
    }
    let digits = body.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let delim = body[digits..].chars().next().filter(|c| *c == '.' || *c == ')')?;
    let rest = body[digits + 1..].strip_prefix(' ')?;
    let n: u64 = body[..digits].parse().ok()?;
    Some((indent, format!("{}{delim} ", n + 1), rest.to_string()))
}

/// Enter в конце строки списка: следующая строка получает следующий маркер, а на пустом
/// пункте список заканчивается (маркер убирается). `cursor` — позиция каретки в символах.
/// None — это не строка списка (или каретка не в конце строки): Enter работает как обычно.
fn continue_list(text: &str, cursor: usize) -> Option<(String, usize)> {
    let byte = text.char_indices().nth(cursor).map(|(b, _)| b).unwrap_or(text.len());
    if text[byte..].chars().next().is_some_and(|c| c != '\n') {
        return None;
    }
    let line_start = text[..byte].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let (indent, next, rest) = list_marker(&text[line_start..byte])?;
    if rest.trim().is_empty() {
        let out = format!("{}{}", &text[..line_start], &text[byte..]);
        return Some((out, text[..line_start].chars().count()));
    }
    let ins = format!("\n{indent}{next}");
    let out = format!("{}{}{}", &text[..byte], ins, &text[byte..]);
    Some((out, cursor + ins.chars().count()))
}

/// Нажат Shift+Enter в поле со списком: добавляет следующий пункт и ставит каретку.
/// Обычный Enter не трогаем — он отправляет сообщение. true — клавиша съедена.
fn list_enter(ui: &Ui, id: egui::Id, text: &mut String) -> bool {
    let shift = ui.input(|i| i.modifiers.shift);
    let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.command && !i.modifiers.alt);
    if !enter || !shift {
        return false;
    }
    let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) else { return false };
    let Some(range) = st.cursor.char_range().filter(|r| r.primary == r.secondary) else { return false };
    let Some((new, pos)) = continue_list(text, range.primary.index.0) else { return false };
    ui.input_mut(|i| {
        i.consume_key(Modifiers::SHIFT, Key::Enter);
    });
    *text = new;
    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(pos))));
    st.store(ui.ctx(), id);
    keep_caret_visible(ui.ctx(), id);
    true
}

const CHAT_LINE_SPACING: f32 = 5.0;

/// Ширина карточки вопроса: как в Claude, не на всю колонку чата.
const CARD_W: f32 = 520.0;

/// Каретку поставили программно (новый пункт списка, диктовка, вставка): в этом кадре
/// прокрутить поле так, чтобы она была видна. Сам TextEdit так делает только для своих правок.
fn keep_caret_visible(ctx: &egui::Context, id: egui::Id) {
    ctx.data_mut(|d| d.insert_temp(id.with("caret-visible"), true));
    ctx.request_repaint();
}

/// Многострочное поле ввода в чате с увеличенным межстрочным расстоянием.
fn multiline_text_edit(ui: &mut Ui, id: egui::Id, text: &mut String, desired_rows: usize, hint: Option<&str>) -> egui::text_edit::TextEditOutput {
    ui.scope(|ui| {
        ui.style_mut().spacing.extra_text_line_spacing = CHAT_LINE_SPACING;
        let mut te = egui::TextEdit::multiline(text)
            .id(id)
            .frame(Frame::NONE)
            .desired_rows(desired_rows)
            .desired_width(f32::INFINITY)
            .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
            .font(FontId::proportional(15.0));
        if let Some(h) = hint {
            te = te.hint_text(RichText::new(h).color(FAINT));
        }
        // Длинный текст не растягивает поле на весь экран: выше предела — прокрутка внутри поля,
        // а кнопки под ним остаются на виду. Высоту берём из прошлого кадра и при её изменении
        // сразу перерисовываемся, иначе поле отставало бы на строку и каретка уезжала за край.
        let max_h = (ui.ctx().content_rect().height() * 0.5).clamp(160.0, 560.0);
        let key = id.with("te-content-h");
        let prev_h: f32 = ui.ctx().data(|d| d.get_temp(key)).unwrap_or(0.0);
        let view_h = prev_h.clamp(0.0, max_h);
        let out = egui::ScrollArea::vertical()
            .id_salt(("te-scroll", id))
            .max_height(max_h)
            .min_scrolled_height(view_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let o = te.show(ui);
                // Строка каретки и число строк — для листания истории стрелками (нужны «каретка на первой/последней строке»).
                if let Some(c) = o.cursor_range {
                    let row = o.galley.layout_from_cursor(c.primary).row;
                    let rows = o.galley.rows.len();
                    ui.ctx().data_mut(|d| d.insert_temp(id.with("cursor-rows"), (row, rows)));
                }
                if ui.ctx().data_mut(|d| d.remove_temp::<bool>(id.with("caret-visible"))).unwrap_or(false) {
                    if let Some(c) = o.cursor_range {
                        let r = o.galley.pos_from_cursor(c.primary).translate(o.galley_pos.to_vec2());
                        ui.scroll_to_rect_animation(r.expand2(egui::vec2(0.0, 8.0)), None, egui::style::ScrollAnimation::none());
                    }
                }
                o
            });
        let content_h = out.content_size.y;
        if (content_h - prev_h).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(key, content_h));
            ui.ctx().request_repaint();
        }
        out.inner
    })
    .inner
}

/// Вставка `ins` вместо выделения `sel` (в символах): новый текст и позиция каретки.
fn splice(text: &str, sel: (usize, usize), ins: &str) -> (String, usize) {
    let (a, b) = (sel.0.min(sel.1), sel.0.max(sel.1));
    let at = |n: usize| text.char_indices().nth(n).map(|(i, _)| i).unwrap_or(text.len());
    (format!("{}{}{}", &text[..at(a)], ins, &text[at(b)..]), a + ins.chars().count())
}

impl App {
    /// ↑/↓ в поле ввода листают прошлые сообщения пользователя в этом чате, как история в терминале.
    /// ↑ начинает листание, когда поле пустое или каретка в самом начале; дальше ↑/↓ работают, пока каретка
    /// на первой/последней строке, иначе стрелки двигают каретку по тексту. ↓ после самого нового возвращает черновик.
    fn history_nav(&mut self, ui: &Ui, te_id: egui::Id, chat: &str, cursor_chars: usize) {
        // Листание сбрасывается, если сменили чат или поправили подставленный текст.
        if self.input_hist.as_ref().is_some_and(|h| h.chat != chat || h.shown != self.composer) {
            self.input_hist = None;
        }
        let (up, down) = ui.input(|i| (i.modifiers.is_none() && i.key_pressed(Key::ArrowUp), i.modifiers.is_none() && i.key_pressed(Key::ArrowDown)));
        if !up && !down {
            return;
        }
        let (row, rows): (usize, usize) = ui.ctx().data(|d| d.get_temp(te_id.with("cursor-rows"))).unwrap_or((0, 1));
        let browsing = self.input_hist.is_some();
        let allowed = if up { if browsing { row == 0 } else { self.composer.is_empty() || cursor_chars == 0 } } else { browsing && row + 1 >= rows };
        if !allowed {
            return;
        }
        let hist: Vec<String> = {
            let mut v: Vec<String> = Vec::new();
            if let Some(l) = self.live.get(chat) {
                for m in l.s.messages.iter().rev() {
                    if let Msg::User { text, .. } = m {
                        if !text.trim().is_empty() && v.last() != Some(text) {
                            v.push(text.clone());
                        }
                    }
                }
            }
            v
        };
        let cur = self.input_hist.as_ref().map(|h| h.pos);
        let Some(next) = history_step(hist.len(), cur, up) else {
            // Дошли до самого старого сообщения: стрелка ничего не делает, каретка не прыгает.
            if browsing {
                ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, if up { Key::ArrowUp } else { Key::ArrowDown }));
            }
            return;
        };
        ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, if up { Key::ArrowUp } else { Key::ArrowDown }));
        let text = match next {
            Some(p) => {
                let draft = self.input_hist.take().map(|h| h.draft).unwrap_or_else(|| self.composer.clone());
                let text = hist[p].clone();
                self.input_hist = Some(crate::app::InputHist { chat: chat.to_string(), pos: p, draft, shown: text.clone() });
                text
            }
            None => self.input_hist.take().map(|h| h.draft).unwrap_or_default(),
        };
        let end = text.chars().count();
        self.composer = text;
        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), te_id) {
            st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
            egui::TextEdit::store_state(ui.ctx(), te_id, st);
        }
        keep_caret_visible(ui.ctx(), te_id);
    }

    /// Вставка из буфера по Shift+Insert: картинка (если нет обычного текста или скопирована
    /// картинка из браузера с blob:/html) уходит во вложения, текст вставляется на место каретки.
    fn paste_clipboard(&mut self, ui: &Ui, te_id: egui::Id) {
        let types = wl_paste_types();
        let plain = wl_paste_text(&types);
        if clipboard_prefers_image(&types, plain.as_deref()) {
            match paste_image() {
                Some(p) => self.attachments.push(p),
                None => self.toast(t("Не удалось взять картинку из буфера", "Could not read image from clipboard")),
            }
            return;
        }
        let Some(ins) = plain else { return };
        let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), te_id) else { return };
        let len = self.composer.chars().count();
        let sel = st.cursor.char_range().map(|r| (r.primary.index.0, r.secondary.index.0)).unwrap_or((len, len));
        let (new, pos) = splice(&self.composer, sel, &ins);
        self.composer = new;
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(pos))));
        st.store(ui.ctx(), te_id);
    }
}

/// Список MIME-типов буфера Wayland.
fn wl_paste_types() -> String {
    std::process::Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Убирает NUL-байты (бывают при чтении UTF-16LE как UTF-8) и нормализует переносы строк.
fn clean_pasted_text(raw: &str) -> String {
    raw.replace('\0', "").replace("\r\n", "\n")
}

/// Читает обычный текст из буфера Wayland, предпочитая UTF-8 `text/plain` вместо `text/x-moz-url`.
fn wl_paste_text(types: &str) -> Option<String> {
    let preferred = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"];
    let offered: Vec<&str> = types.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    let mime = preferred
        .iter()
        .copied()
        .find(|p| offered.iter().any(|o| o.eq_ignore_ascii_case(p)))
        .unwrap_or("text");
    let out = std::process::Command::new("wl-paste")
        .args(["--no-newline", "--type", mime])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(clean_pasted_text(&String::from_utf8_lossy(&out.stdout)))
}

/// Лучший MIME-тип картинки из списка типов буфера.
fn pick_image_mime(types: &str) -> Option<String> {
    let offered: Vec<&str> = types.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    for pref in ["image/png", "image/webp", "image/jpeg", "image/gif"] {
        if let Some(m) = offered.iter().find(|t| t.eq_ignore_ascii_case(pref)) {
            return Some((*m).to_string());
        }
    }
    offered.iter().find(|t| t.to_ascii_lowercase().starts_with("image/")).map(|s| (*s).to_string())
}

/// Решает, нужно ли при вставке приложить картинку из буфера вместо вставки текста.
/// Браузеры (в частности Chromium / WhatsApp Web) при копировании картинки кладут и `image/png`,
/// и `text/html` / `text/x-moz-url` / `blob:`-ссылку.
fn clipboard_prefers_image(types: &str, pasted_text: Option<&str>) -> bool {
    if pick_image_mime(types).is_none() {
        return false;
    }
    let offered: Vec<&str> = types.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    let has_plain = offered.iter().any(|t| {
        let lower = t.to_ascii_lowercase();
        lower == "text/plain" || lower.starts_with("text/plain;") || *t == "UTF8_STRING" || *t == "STRING"
    });
    if !has_plain {
        return true;
    }
    let clean = clean_pasted_text(pasted_text.unwrap_or(""));
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("blob:") || lower.starts_with("data:image/") || lower.starts_with("<img") || lower.contains("<img ") {
        return true;
    }
    if lower.starts_with("file://") && !trimmed.contains('\n') && crate::proto::is_image(trimmed.trim_start_matches("file://")) {
        return true;
    }
    let has_html = offered.iter().any(|t| t.to_ascii_lowercase().starts_with("text/html"));
    if has_html && !trimmed.contains(char::is_whitespace) && (lower.starts_with("http://") || lower.starts_with("https://")) {
        return true;
    }
    false
}

/// Шаг по истории ввода. `pos` — текущая позиция (0 — самое новое), `None` — не листаем.
/// Результат: `None` — ничего не делать; `Some(Some(p))` — показать сообщение `p`; `Some(None)` — вернуть черновик.
fn history_step(len: usize, pos: Option<usize>, up: bool) -> Option<Option<usize>> {
    match (pos, up) {
        (None, true) => (len > 0).then_some(Some(0)),
        (Some(p), true) => (p + 1 < len).then_some(Some(p + 1)),
        (None, false) => None,
        (Some(0), false) => Some(None),
        (Some(p), false) => Some(Some(p - 1)),
    }
}

/// Картинка, которую egui отдал при Ctrl+V, — во временный PNG (запасной путь, если wl-paste не сработал).
fn save_color_image(img: &egui::ColorImage) -> Option<std::path::PathBuf> {
    let bytes: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    let rgba = image::RgbaImage::from_raw(img.width() as u32, img.height() as u32, bytes)?;
    let dir = crate::config::data_dir().join("pasted");
    std::fs::create_dir_all(&dir).ok()?;
    let p = dir.join(format!("вставка-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")));
    rgba.save_with_format(&p, image::ImageFormat::Png).ok()?;
    Some(p)
}

/// Картинка из буфера обмена (Wayland: wl-paste) — во временный файл.
fn paste_image() -> Option<std::path::PathBuf> {
    let types = wl_paste_types();
    let mime = pick_image_mime(&types)?;
    let out = std::process::Command::new("wl-paste").args(["--type", &mime]).output().ok()?;
    if out.stdout.is_empty() {
        return None;
    }
    let ext = mime
        .to_ascii_lowercase()
        .trim_start_matches("image/")
        .split(';')
        .next()
        .unwrap_or("png")
        .replace("jpeg", "jpg");
    let dir = crate::config::data_dir().join("pasted");
    std::fs::create_dir_all(&dir).ok()?;
    let p = dir.join(format!("вставка-{}.{ext}", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")));
    std::fs::write(&p, out.stdout).ok()?;
    Some(p)
}

/// Ровные ряды миниатюр/файлов-вложений над полем ввода: ручной перенос по строкам
/// с точными координатами, без `Frame::show` внутри `horizontal_wrapped` (который в egui
/// сдвигает каждый следующий чип вниз лесенкой). Возвращает индексы вложений:
/// (нажали «×», нажали на сам чип — открыть в просмотрщике).
fn attachment_chips(ui: &mut Ui, attachments: &[std::path::PathBuf]) -> (Option<usize>, Option<usize>) {
    struct Chip {
        idx: usize,
        path: String,
        name: String,
        is_img: bool,
        galley: Option<std::sync::Arc<egui::Galley>>,
        w: f32,
        h: f32,
    }
    let max_w = ui.available_width().max(120.0);
    let pad_x = 6.0;
    let pad_y = 5.0;
    let gap_x = 8.0;
    let gap_y = 6.0;
    let inner_gap = 6.0;
    let close_sz = 20.0;
    let thumb_sz = 44.0;
    let file_icon_w = 15.0;
    let mut rows: Vec<(f32, Vec<(f32, Chip)>)> = vec![];
    let mut cur_x = 0.0_f32;
    let mut cur_row: Vec<(f32, Chip)> = vec![];
    let mut cur_h = 0.0_f32;

    for (idx, a) in attachments.iter().enumerate() {
        let path = a.to_string_lossy().into_owned();
        let name = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let is_img = crate::proto::is_image(&path);
        let (galley, w, h) = if is_img {
            (None, pad_x + thumb_sz + inner_gap + close_sz + pad_x, pad_y + thumb_sz + pad_y)
        } else {
            let text_max = (max_w - pad_x * 2.0 - file_icon_w - inner_gap * 2.0 - close_sz).clamp(40.0, 220.0);
            let g = widgets::layout(ui, &name, 12.5, TEXT, text_max);
            let w = (pad_x + file_icon_w + inner_gap + g.size().x + inner_gap + close_sz + pad_x).min(max_w);
            (Some(g), w, 32.0)
        };
        if !cur_row.is_empty() && cur_x + w > max_w {
            rows.push((cur_h, std::mem::take(&mut cur_row)));
            cur_x = 0.0;
            cur_h = 0.0;
        }
        cur_h = cur_h.max(h);
        cur_row.push((cur_x, Chip { idx, path, name, is_img, galley, w, h }));
        cur_x += w + gap_x;
    }
    if !cur_row.is_empty() {
        rows.push((cur_h, cur_row));
    }
    let total_h: f32 = rows.iter().map(|(h, _)| *h).sum::<f32>() + gap_y * rows.len().saturating_sub(1) as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(max_w, total_h), Sense::hover());

    let mut remove = None;
    let mut open = None;
    let mut y = rect.top();
    for (row_h, row) in rows {
        for (x, chip) in row {
            let cy = y + row_h / 2.0;
            let cr = egui::Rect::from_min_size(egui::pos2(rect.left() + x, cy - chip.h / 2.0), egui::vec2(chip.w, chip.h));
            let body = ui.interact(cr, ui.make_persistent_id(("att-open", chip.idx, &chip.path)), Sense::click());
            ui.painter().rect_filled(cr, 10, CARD_HI);
            if body.hovered() {
                ui.painter().rect_stroke(cr, 10, Stroke::new(1.0, BORDER_HI), egui::StrokeKind::Inside);
            }
            if hand(body).on_hover_text(t("Открыть", "Open")).clicked() {
                open = Some(chip.idx);
            }
            if chip.is_img {
                let tr = egui::Rect::from_min_size(egui::pos2(cr.left() + pad_x, cr.top() + pad_y), egui::vec2(thumb_sz, thumb_sz));
                if ui.is_rect_visible(tr) {
                    match super::media::thumb_texture(ui.ctx(), &chip.path) {
                        super::media::Thumb::Ready(tex, _) => {
                            egui::Image::from_texture(&tex).corner_radius(7).paint_at(ui, tr);
                        }
                        _ => {
                            ui.painter().rect_filled(tr, 7, CARD);
                        }
                    }
                }
            } else {
                widgets::glyph(ui, egui::pos2(cr.left() + pad_x + file_icon_w / 2.0, cr.center().y), icon::FILE, 15.0, TEXT2);
                if let Some(g) = chip.galley {
                    ui.painter().galley(egui::pos2(cr.left() + pad_x + file_icon_w + inner_gap, cr.center().y - g.size().y / 2.0), g, TEXT);
                }
            }
            let xr = egui::Rect::from_center_size(egui::pos2(cr.right() - pad_x - close_sz / 2.0, cr.center().y), egui::vec2(close_sz, close_sz));
            let xresp = ui.interact(xr, ui.make_persistent_id(("att-rm", chip.idx, &chip.path)), Sense::click());
            if xresp.hovered() {
                ui.painter().rect_filled(xr, 6, Color32::from_white_alpha(18));
            }
            widgets::glyph(ui, xr.center(), icon::CROSS, 10.0, if xresp.hovered() { TEXT } else { TEXT2 });
            if hand(xresp).on_hover_text(format!("{} {}", t("Убрать", "Remove"), chip.name)).clicked() {
                remove = Some(chip.idx);
            }
        }
        y += row_h + gap_y;
    }
    (remove, open)
}

fn approval_display(title: &str, detail: &str) -> (String, String) {
    let t_trim = title.trim();
    let d_trim = detail.trim();
    if t_trim.contains('\n') || t_trim.chars().count() > 80 {
        let first = t_trim.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(t_trim);
        let short = if first.chars().count() > 72 {
            format!("{}…", first.chars().take(72).collect::<String>())
        } else {
            first.to_string()
        };
        let body = if d_trim.is_empty() || (!d_trim.contains('\n') && t_trim.contains('\n') && t_trim.len() > d_trim.len()) {
            t_trim.to_string()
        } else {
            d_trim.to_string()
        };
        (short, body)
    } else if d_trim == t_trim {
        (t_trim.to_string(), String::new())
    } else {
        (t_trim.to_string(), d_trim.to_string())
    }
}

/// Текст сообщения без вопроса и списка, которые уже показаны карточкой вариантов.
/// None — это сообщение не то, из которого сделана карточка.
fn cut_for_card(text: &str, card: &crate::app::ReplyOptions) -> Option<String> {
    let shown = if text.contains('[') { crate::proto::split_reply_tag(text).0 } else { text.to_string() };
    let t = shown.trim();
    (crate::app::parse_reply_options(t).as_ref() == Some(card)).then(|| t.lines().take(card.keep_lines).collect::<Vec<_>>().join("\n").trim_end().to_string())
}

/// Вопрос, на который уже ответили, как в Claude: приглушённая карточка с вопросом и выбранным ответом.
fn asked_card(ui: &mut Ui, question: &str, answer: &str) {
    ui.add_space(6.0);
    Frame::NONE.fill(CARD.gamma_multiply(0.6)).stroke(Stroke::new(1.0, BORDER)).corner_radius(14).inner_margin(Margin { left: 6, right: 6, top: 10, bottom: 6 }).show(ui, |ui| {
        let w = (ui.available_width() - 14.0).min(CARD_W);
        ui.set_width(w);
        ui.set_max_width(w);
        Frame::NONE.inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(question).size(14.0).color(TEXT2)).wrap());
        });
        ui.add_space(6.0);
        if answer.is_empty() {
            Frame::NONE.inner_margin(Margin::symmetric(10, 0)).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(t("Ответ в чате", "Replied in chat")).size(13.5).color(FAINT)));
            });
            ui.add_space(4.0);
        } else {
            let h = 40.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::hover());
            ui.painter().rect_filled(rect, 10, CARD_HI);
            widgets::text_at(ui, rect.left() + 14.0, rect.center().y, strip_for_card(answer), 15.0, TEXT, rect.width() - 56.0);
            widgets::glyph(ui, egui::pos2(rect.right() - 20.0, rect.center().y), icon::CHECK, 12.0, TEXT2);
        }
    });
    ui.add_space(6.0);
}

fn strip_for_card(s: &str) -> &str {
    crate::app::strip_list_number(s)
}

/// Строка варианта в карточке вопроса: буква-значок, заголовок, пояснение, шеврон (или галочка).
const CHIP_H: f32 = 32.0;

/// Ширина чипа: текст и, у первого, подсказка клавиш «Ctrl ⏎».
fn reply_chip_width(ui: &Ui, label: &str, primary: bool) -> f32 {
    let text_w = chip_text(ui, label, TEXT).size().x;
    let kbd = if primary { 10.0 + chip_kbd_width(ui) } else { 0.0 };
    CHIP_PAD + text_w + kbd + if primary { 12.0 } else { CHIP_PAD }
}

/// Левый (и у второго чипа правый) отступ текста внутри чипа.
const CHIP_PAD: f32 = 18.0;

/// Расстояние от верха строки до середины заглавной буквы. Шрифт чата с большим межстрочным зазором
/// при центрировании по высоте строки уезжает от середины чипа, поэтому центрируем по заглавной.
fn cap_center(ui: &Ui, font: FontId) -> f32 {
    let g = ui.fonts_mut(|f| f.layout_no_wrap("H".to_string(), font, Color32::WHITE));
    let b = g.mesh_bounds;
    if b.is_finite() && b.height() > 0.0 { b.center().y } else { g.size().y / 2.0 }
}

/// Текст чипа обычным шрифтом чата (а не плотным шрифтом интерфейса), чтобы не выглядел жирным.
fn chip_text(ui: &Ui, label: &str, color: Color32) -> std::sync::Arc<egui::Galley> {
    ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), FontId::new(14.0, theme::chat_font_family()), color))
}

fn chip_kbd_width(ui: &Ui) -> f32 {
    widgets::layout(ui, "Ctrl", 11.0, TEXT, 60.0).size().x + 10.0 + 4.0 + 20.0
}

/// Чип быстрого ответа как в Claude: первый (рекомендуемый) светлый с клавишами «Ctrl ⏎», остальные тёмные.
fn reply_chip_paint(ui: &mut Ui, rect: egui::Rect, label: &str, primary: bool, hot: bool) {
    let (fill, ink) = if primary {
        (if hot { Color32::from_rgb(0xee, 0xec, 0xe6) } else { ACCENT }, ON_ACCENT)
    } else {
        // Второй чип серый, как «Не нужно» в Claude.
        (if hot { Color32::from_rgb(0x52, 0x51, 0x4d) } else { Color32::from_rgb(0x45, 0x44, 0x41) }, TEXT)
    };
    ui.painter().rect_filled(rect, 10, fill);
    let cy = rect.center().y;
    // Тёмный текст на светлой плашке выглядит жирнее, чем светлый на тёмной, поэтому у светлого чипа
    // подпись мягче почти-чёрного, а значки клавиш берут цвет от `ink`.
    let label_ink = if primary { Color32::from_rgb(0x4a, 0x49, 0x45) } else { ink };
    let g = chip_text(ui, label, label_ink);
    let tw = g.size().x;
    let ty = cy - cap_center(ui, FontId::new(14.0, theme::chat_font_family()));
    ui.painter().galley(egui::pos2(rect.left() + CHIP_PAD, ty), g, label_ink);
    if primary {
        let soft = ink.gamma_multiply(0.55);
        let stroke = Stroke::new(1.0, ink.gamma_multiply(0.35));
        let ctrl_w = widgets::layout(ui, "Ctrl", 11.0, soft, 60.0).size().x + 10.0;
        let x0 = rect.left() + CHIP_PAD + tw + 10.0;
        let ctrl = egui::Rect::from_min_size(egui::pos2(x0, cy - 9.0), egui::vec2(ctrl_w, 18.0));
        ui.painter().rect_stroke(ctrl, 5, stroke, egui::StrokeKind::Inside);
        let kg = widgets::layout(ui, "Ctrl", 11.0, soft, 60.0);
        let ky = cy - cap_center(ui, FontId::proportional(11.0));
        ui.painter().galley(egui::pos2(ctrl.left() + 5.0, ky), kg, soft);
        // Стрелка «Enter»: вниз и влево с наконечником.
        let enter = egui::Rect::from_min_size(egui::pos2(ctrl.right() + 4.0, cy - 9.0), egui::vec2(20.0, 18.0));
        ui.painter().rect_stroke(enter, 5, stroke, egui::StrokeKind::Inside);
        let c = enter.center();
        let line = Stroke::new(1.3, soft);
        let (a, b, d) = (egui::pos2(c.x + 4.0, c.y - 3.5), egui::pos2(c.x + 4.0, c.y + 1.5), egui::pos2(c.x - 4.0, c.y + 1.5));
        ui.painter().line_segment([a, b], line);
        ui.painter().line_segment([b, d], line);
        ui.painter().line_segment([d, egui::pos2(c.x - 1.5, c.y - 1.0)], line);
        ui.painter().line_segment([d, egui::pos2(c.x - 1.5, c.y + 4.0)], line);
    }
}

fn option_row(ui: &mut Ui, oi: usize, label: &str, desc: &str, hot: bool, checked: bool) -> (egui::Response, egui::Rect) {
    let label = crate::app::strip_list_number(label);
    let h = if desc.is_empty() { 44.0 } else { 56.0 };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), Sense::click());
    let hot = hot || resp.hovered();
    if hot {
        ui.painter().rect_filled(rect, 10, CARD_HI);
    }
    let cy = rect.center().y;
    let badge = egui::Rect::from_center_size(egui::pos2(rect.left() + 26.0, cy), egui::vec2(28.0, 28.0));
    ui.painter().rect_filled(badge, 8, if hot { CARD } else { CARD_HI });
    let letter = char::from(b'A' + (oi % 26) as u8).to_string();
    ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, letter, FontId::proportional(13.5), if hot { TEXT } else { TEXT2 });
    let tx = rect.left() + 52.0;
    let max_w = (rect.right() - tx - 40.0).max(40.0);
    if desc.is_empty() {
        widgets::text_at(ui, tx, cy, label, 15.0, TEXT, max_w);
    } else {
        widgets::text_at(ui, tx, rect.top() + 20.0, label, 15.0, TEXT, max_w);
        widgets::text_at(ui, tx, rect.top() + 39.0, desc, 12.5, FAINT, max_w);
    }
    let ic = if checked { icon::CHECK } else { "\u{f061}" };
    widgets::glyph(ui, egui::pos2(rect.right() - 20.0, cy), ic, 11.0, if hot { TEXT } else { FAINT });
    (resp, rect)
}

/// Заголовок запроса на разрешение «как в Claude»: что именно агент хочет сделать.
fn approval_headline(who: &str, title: &str) -> String {
    let tool = title.trim();
    let what = match tool {
        "Bash" | "BashOutput" | "PowerShell" | "Команда" | "Command" | "Выполнить команду" | "Run command" => Some(t("выполнить эту команду", "run this command")),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Some(t("изменить этот файл", "edit this file")),
        "Правка файлов" | "File changes" | "Edit files" => Some(t("изменить файлы", "edit files")),
        "Дополнительные права" | "Additional permissions" => Some(t("получить дополнительные права", "get extra permissions")),
        "Read" | "NotebookRead" => Some(t("прочитать этот файл", "read this file")),
        "WebFetch" => Some(t("открыть этот адрес", "fetch this page")),
        "WebSearch" => Some(t("поискать в интернете", "search the web")),
        _ => None,
    };
    match what {
        Some(w) => format!("{} {who} {w}?", t("Разрешить", "Allow")),
        None => format!("{who}: {tool}"),
    }
}

/// Карточка разрешения как в Claude: вопрос, пояснение, команда в блоке кода и кнопки справа:
/// «Добавить заметку», «Отклонить», «Разрешить Ctrl ↵». Заметка — это отказ с пояснением:
/// возвращается `note:<текст>`.
fn approval_card(ui: &mut Ui, id: &str, idx: usize, who: &str, r: &crate::proto::ApprovalReq) -> Option<String> {
    let mut chosen = None;
    let (short_title, body) = approval_display(&r.title, &r.detail);
    let is_tool = matches!(r.title.trim(), "Bash" | "BashOutput" | "PowerShell" | "Команда" | "Command" | "Выполнить команду" | "Run command");
    let headline = approval_headline(who, &short_title);
    let description = r.raw.get("input").and_then(|i| i.get("description")).and_then(|d| d.as_str()).map(str::trim).filter(|d| !d.is_empty()).map(str::to_string);
    let note_key = ui.make_persistent_id(("approval-note", id, idx));
    let mut note_open: bool = ui.data(|d| d.get_temp(note_key)).unwrap_or(false);
    let mut note_text: String = ui.data(|d| d.get_temp(egui::Id::new(("approval-note-text", id, idx)))).unwrap_or_default();
    let allow = r.options.iter().find(|o| o.kind == OptKind::Allow);
    let deny = r.options.iter().find(|o| o.kind == OptKind::Deny);
    let always = r.options.iter().find(|o| o.kind == OptKind::AllowAlways);
    // Ctrl+Enter — «Разрешить» для самого первого запроса.
    if idx == 0 && !note_open {
        if let Some(a) = allow {
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
                chosen = Some(a.id.clone());
            }
        }
    }
    Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER_HI)).corner_radius(14).show(ui, |ui| {
        let card_w = ui.available_width();
        ui.set_width(card_w);
        ui.set_max_width(card_w);
        Frame::NONE.inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 10 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(&headline).size(15.0).color(TEXT)).wrap());
        });
        ui.painter().hline(ui.min_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, BORDER));
        Frame::NONE.inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 12 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(d) = &description {
                ui.add(egui::Label::new(RichText::new(d).size(13.5).color(TEXT2)).wrap());
                ui.add_space(8.0);
            }
            if !body.is_empty() {
                Frame::NONE.fill(Color32::from_rgb(0x1f, 0x1f, 0x1d)).stroke(Stroke::new(1.0, BORDER)).corner_radius(8).inner_margin(Margin::same(10)).show(ui, |ui| {
                    let inner_w = ui.available_width();
                    ui.set_width(inner_w);
                    ui.set_max_width(inner_w);
                    egui::ScrollArea::vertical().id_salt(("approval-detail", id, idx)).max_height(140.0).auto_shrink([false, true]).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let text = if is_tool { format!("$ {body}") } else { body.clone() };
                        ui.add(egui::Label::new(RichText::new(text).monospace().size(12.5).color(Color32::from_rgb(0xa8, 0xd8, 0x9c))).wrap().selectable(true));
                    });
                });
            }
            ui.add_space(10.0);
            if note_open {
                let te = egui::TextEdit::multiline(&mut note_text).hint_text(t("Что сделать иначе?", "What should it do instead?")).desired_rows(2).desired_width(f32::INFINITY);
                let resp = ui.add(te);
                if !resp.has_focus() && note_text.is_empty() {
                    resp.request_focus();
                }
                ui.add_space(6.0);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                    let ready = !note_text.trim().is_empty();
                    if primary_button(ui, t("Отклонить с заметкой", "Deny with note"), ready).clicked() {
                        chosen = Some(format!("note:{}", note_text.trim()));
                    }
                    if soft_button(ui, t("Назад", "Back")).clicked() {
                        note_open = false;
                    }
                });
            } else {
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                    if let Some(a) = allow {
                        let mut job = egui::text::LayoutJob::default();
                        job.append(&a.label, 0.0, egui::TextFormat { font_id: FontId::proportional(14.0), color: ON_ACCENT, ..Default::default() });
                        if idx == 0 {
                            job.append("   Ctrl ↵", 0.0, egui::TextFormat { font_id: FontId::proportional(11.5), color: ON_ACCENT.gamma_multiply(0.6), ..Default::default() });
                        }
                        if hand(ui.add(egui::Button::new(job).fill(ACCENT).corner_radius(9).min_size(egui::vec2(0.0, 32.0)))).clicked() {
                            chosen = Some(a.id.clone());
                        }
                    }
                    if let Some(d) = deny {
                        if hand(ui.add(egui::Button::new(RichText::new(&d.label).color(TEXT)).fill(CARD_HI).corner_radius(9).min_size(egui::vec2(0.0, 32.0)))).clicked() {
                            chosen = Some(d.id.clone());
                        }
                        if hand(ui.add(egui::Button::new(RichText::new(t("Добавить заметку", "Add note")).color(TEXT)).fill(CARD_HI).corner_radius(9).min_size(egui::vec2(0.0, 32.0)))).clicked() {
                            note_open = true;
                        }
                    }
                    if let Some(a) = always {
                        if soft_button(ui, &a.label).clicked() {
                            chosen = Some(a.id.clone());
                        }
                    }
                });
            }
        });
    });
    ui.data_mut(|d| {
        d.insert_temp(note_key, note_open);
        d.insert_temp(egui::Id::new(("approval-note-text", id, idx)), note_text);
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(text: &str) -> Option<(String, usize)> {
        continue_list(text, text.chars().count())
    }

    #[test]
    fn continues_bullets_and_numbers() {
        assert_eq!(enter("- первый"), Some(("- первый\n- ".into(), 11)));
        assert_eq!(enter("* a"), Some(("* a\n* ".into(), 6)));
        assert_eq!(enter("1. купить хлеб"), Some(("1. купить хлеб\n2. ".into(), 18)));
        assert_eq!(enter("9) x").unwrap().0, "9) x\n10) ");
        assert_eq!(enter("intro\n3. три").unwrap().0, "intro\n3. три\n4. ");
        // отступ вложенного пункта сохраняется, галочка снимается
        assert_eq!(enter("  - вложенный").unwrap().0, "  - вложенный\n  - ");
        assert_eq!(enter("- [x] готово").unwrap().0, "- [x] готово\n- [ ] ");
    }

    #[test]
    fn empty_item_ends_the_list() {
        assert_eq!(enter("- a\n- "), Some(("- a\n".into(), 4)));
        assert_eq!(enter("1. "), Some(("".into(), 0)));
        assert_eq!(enter("1. a\n2.  "), Some(("1. a\n".into(), 5)));
        assert_eq!(enter("- [ ] "), Some(("".into(), 0)));
    }

    #[test]
    fn plain_lines_and_mid_line_cursor_are_not_lists() {
        assert_eq!(enter("обычный текст"), None);
        assert_eq!(enter("**жирный** текст"), None);
        assert_eq!(enter("---"), None);
        assert_eq!(enter("-тире"), None);
        assert_eq!(enter("1.5 литра"), None);
        assert_eq!(enter(""), None);
        // каретка не в конце строки: обычное поведение
        assert_eq!(continue_list("- abc", 3), None);
        // а в конце строки посреди текста — продолжаем и сдвигаем остальное
        assert_eq!(continue_list("- a\nхвост", 3), Some(("- a\n- \nхвост".into(), 6)));
        // кириллица считается символами, не байтами
        assert_eq!(continue_list("- жжж", 5).unwrap().1, 8);
    }

    #[test]
    fn markdown_keeps_line_breaks() {
        assert_eq!(user_markdown("a\nb"), "a  \nb");
        assert_eq!(user_markdown("a\n\nb"), "a\n\nb");
        assert_eq!(user_markdown("- a\n- b"), "- a\n- b");
        assert_eq!(user_markdown("1. a\n2. b"), "1. a\n2. b");
        assert_eq!(user_markdown("```\nx\ny\n```"), "```\nx\ny\n```");
        assert_eq!(user_markdown("список:\n- a"), "список:\n- a");
        assert_eq!(user_markdown("- a\nпродолжение"), "- a  \nпродолжение");
    }

    #[test]
    fn splice_replaces_selection() {
        assert_eq!(splice("abcdef", (2, 4), "XY"), ("abXYef".into(), 4));
        assert_eq!(splice("привет", (6, 6), "!"), ("привет!".into(), 7));
        assert_eq!(splice("ab", (1, 1), ""), ("ab".into(), 1));
    }

    #[test]
    fn copies_final_answer_only() {
        let t = |s: &str| Part::Text { key: "k".into(), text: s.into() };
        let tool = Part::Tool { id: "i".into(), title: "Bash".into(), detail: String::new(), status: ToolStatus::Ok, output: String::new(), files: vec![] };
        assert_eq!(answer_text(&[t("заметка"), tool, t("Итог"), t("Ещё")]), "Итог\n\nЕщё");
        assert_eq!(answer_text(&[t("только это")]), "только это");
    }

    #[test]
    fn composer_line_spacing_increases_line_height() {
        let ctx = egui::Context::default();
        let mut default_h = 0.0;
        let mut spaced_h = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut s1 = "строка 1\nстрока 2".to_string();
            let out1 = egui::TextEdit::multiline(&mut s1).desired_rows(1).font(FontId::proportional(15.0)).show(ui);
            default_h = out1.galley.size().y;

            let mut s2 = "строка 1\nстрока 2".to_string();
            let out2 = multiline_text_edit(ui, egui::Id::unique("test_te"), &mut s2, 1, None);
            spaced_h = out2.galley.size().y;
        });
        out.textures_delta.clear();
        assert!(spaced_h > default_h + 4.0, "expected spaced_h ({spaced_h}) > default_h ({default_h})");
    }

    #[test]
    fn composer_field_grows_with_text_up_to_a_cap_without_lagging() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let id = egui::Id::new("grow_te");
        let mut text = String::new();
        let mut heights = vec![];
        for lines in [1usize, 5, 12, 200] {
            text = (1..=lines).map(|i| format!("строка {i}")).collect::<Vec<_>>().join("\n");
            let mut h = 0.0;
            // Два кадра на каждое изменение: второй — тот, на который поле «догоняет» высоту.
            for _ in 0..2 {
                let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    multiline_text_edit(ui, id, &mut text, 2, None);
                    h = ui.min_rect().height();
                });
                out.textures_delta.clear();
            }
            heights.push(h);
        }
        assert!(heights[1] > heights[0] + 30.0, "5 lines must be taller than 1: {heights:?}");
        assert!(heights[2] > heights[1] + 60.0, "12 lines must be taller than 5: {heights:?}");
        let cap = 300.0;
        assert!(heights[3] <= cap + 2.0 && heights[3] >= cap - 40.0, "200 lines must stop at the cap ~{cap}: {heights:?}");
    }

    #[test]
    fn programmatic_caret_move_scrolls_the_composer_to_the_caret() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let id = egui::Id::new("caret_te");
        let mut text: String = (1..=60).map(|i| format!("{i}. пункт")).collect::<Vec<_>>().join("\n");
        let mut frame = |text: &mut String| {
            let mut res = None;
            let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let o = multiline_text_edit(ui, id, text, 2, None);
                let caret = o.cursor_range.map(|c| o.galley.pos_from_cursor(c.primary).translate(o.galley_pos.to_vec2()));
                res = Some((caret, ui.min_rect()));
            });
            out.textures_delta.clear();
            res.unwrap()
        };
        ctx.memory_mut(|m| m.request_focus(id));
        for _ in 0..3 {
            frame(&mut text);
        }
        // Каретку ставим в конец «снаружи», как это делает продолжение списка.
        let mut st = egui::TextEdit::load_state(&ctx, id).expect("state");
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(text.chars().count()))));
        st.store(&ctx, id);
        keep_caret_visible(&ctx, id);
        let mut last = None;
        for _ in 0..4 {
            last = Some(frame(&mut text));
        }
        let (caret, field) = last.unwrap();
        let caret = caret.expect("caret");
        assert!(caret.bottom() <= field.bottom() + 2.0 && caret.top() >= field.top() - 2.0, "caret {caret:?} must be inside the field {field:?}");
    }

    #[test]
    fn attachment_chips_align_on_same_row_without_drift() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 200.0))),
            ..Default::default()
        };
        let files: Vec<std::path::PathBuf> = (0..4).map(|i| std::path::PathBuf::from(format!("/tmp/nonexistent-shot-{i}.png"))).collect();
        let mut out = ctx.run_ui(raw, |ui| {
            let _ = attachment_chips(ui, &files);
        });
        let mut chip_tops: Vec<f32> = vec![];
        fn collect(shape: &egui::epaint::Shape, tops: &mut Vec<f32>) {
            match shape {
                egui::epaint::Shape::Rect(r) if r.fill == CARD_HI && (r.rect.height() - 54.0).abs() < 0.5 => {
                    tops.push(r.rect.top());
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect(s, tops)),
                _ => {}
            }
        }
        for cs in &out.shapes {
            collect(&cs.shape, &mut chip_tops);
        }
        out.textures_delta.clear();
        assert_eq!(chip_tops.len(), 4, "expected 4 attachment chip rects, got {chip_tops:?}");
        for &top in &chip_tops[1..] {
            assert!((top - chip_tops[0]).abs() < 0.01, "chips drifted vertically: {chip_tops:?}");
        }
    }

    #[test]
    fn history_step_walks_back_and_forth_like_a_terminal() {
        // Пустая история: стрелка вверх ничего не делает.
        assert_eq!(history_step(0, None, true), None);
        // Вверх: от самого нового к старым, на самом старом останавливаемся.
        assert_eq!(history_step(3, None, true), Some(Some(0)));
        assert_eq!(history_step(3, Some(0), true), Some(Some(1)));
        assert_eq!(history_step(3, Some(2), true), None);
        // Вниз: к новым, после самого нового — черновик; без листания вниз ничего не делает.
        assert_eq!(history_step(3, Some(2), false), Some(Some(1)));
        assert_eq!(history_step(3, Some(0), false), Some(None));
        assert_eq!(history_step(3, None, false), None);
    }

    #[test]
    fn hover_action_row_keeps_constant_height() {
        let run = |pointer: Option<egui::Pos2>| -> f32 {
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            if let Some(p) = pointer {
                raw.events.push(egui::Event::PointerMoved(p));
            }
            let mut end_y = 0.0;
            let mut out = ctx.run_ui(raw, |ui| {
                let start = ui.cursor().min;
                ui.label("сообщение");
                hover_action_row(ui, egui::Rect::from_min_max(start, start), Layout::left_to_right(Align::Center), |c| {
                    let _ = act_button(c, icon::COPY, "Copy");
                    let _ = act_button(c, icon::UNDO, "Retry");
                });
                end_y = ui.cursor().min.y;
            });
            out.textures_delta.clear();
            end_y
        };
        let idle = run(None);
        let hovered = run(Some(egui::pos2(10.0, 10.0)));
        assert_eq!(idle, hovered, "hovering action row must not shift layout height");
    }

    #[test]
    fn multiline_approval_card_stays_bounded_in_width_and_height() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let max_w = 560.0_f32;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(max_w, 700.0))),
            ..Default::default()
        };
        let huge_cmd = (0..35)
            .map(|i| format!("    line_{i} = \"http://127.0.0.1:8788/very/long/argument/that/must/wrap/cleanly/{i}\""))
            .collect::<Vec<_>>()
            .join("\n");
        let req = crate::proto::ApprovalReq {
            id: serde_json::json!(1),
            title: format!("python3 -c '\n{huge_cmd}\n'"),
            detail: format!("python3 -c ' {huge_cmd}'"),
            options: vec![
                crate::proto::ApprovalOption { id: "allow".into(), label: "Разрешить".into(), kind: OptKind::Allow },
                crate::proto::ApprovalOption { id: "deny".into(), label: "Отклонить".into(), kind: OptKind::Deny },
            ],
            raw: serde_json::Value::Null,
        };
        let mut card_rect = egui::Rect::NOTHING;
        let mut out = ctx.run_ui(raw, |ui| {
            ui.set_max_width(max_w);
            let r = ui.scope(|ui| {
                ui.set_max_width(max_w);
                let _ = approval_card(ui, "chat-1", 0, "Gemini", &req);
            });
            card_rect = r.response.rect;
        });
        out.textures_delta.clear();
        assert!(
            card_rect.width() <= max_w + 1.0,
            "approval card width {} must not overflow max_w {}",
            card_rect.width(),
            max_w
        );
        assert!(
            card_rect.height() <= 280.0,
            "approval card height {} must stay compact and scrollable",
            card_rect.height()
        );
    }

    #[test]
    fn whatsapp_clipboard_image_preferred_over_blob_url_and_html() {
        let html_only = "text/html\nimage/png\nchromium/x-web-custom-data\n";
        assert!(clipboard_prefers_image(html_only, Some("blob:https://web.whatsapp.com/abc")));

        let with_utf16_blob = "text/plain;charset=utf-8\ntext/html\nimage/png\n";
        let nul_blob = "b\0l\0o\0b\0:\0h\0t\0t\0p\0s\0:\0/\0/\0w\0e\0b\0.\0w\0h\0a\0t\0s\0a\0p\0p\0.\0c\0o\0m\0/\0123";
        assert!(clipboard_prefers_image(with_utf16_blob, Some(nul_blob)));
        assert_eq!(clean_pasted_text(nul_blob), "blob:https://web.whatsapp.com/123");

        let plain_text_only = "text/plain;charset=utf-8\ntext/html\n";
        assert!(!clipboard_prefers_image(plain_text_only, Some("обычный текст")));

        let plain_sentence_with_img = "text/plain\nimage/png\n";
        assert!(!clipboard_prefers_image(plain_sentence_with_img, Some("просто текст с пробелами")));

        assert_eq!(pick_image_mime("image/bmp\nimage/png\nimage/jpeg\n").as_deref(), Some("image/png"));
    }

    #[test]
    fn multi_image_files_grid_never_overflows_narrow_bubble() {
        let ctx = egui::Context::default();
        super::theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 600.0))),
            ..Default::default()
        };
        let files = vec!["/tmp/a.jpg".to_string(), "/tmp/b.jpg".to_string(), "/tmp/c.jpg".to_string()];
        let mut grid_right = 0.0_f32;
        let mut col_right = 0.0_f32;
        let mut out = ctx.run_ui(raw, |ui| {
            ui.allocate_ui_with_layout(egui::vec2(560.0, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(560.0);
                ui.set_max_width(560.0);
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    let bubble = Frame::NONE.inner_margin(Margin::same(14)).show(ui, |ui| {
                        ui.set_width(150.0);
                        ui.set_max_width(150.0);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            let _ = files_grid(ui, &files, 140.0);
                        });
                    });
                    grid_right = bubble.response.rect.right();
                });
                col_right = ui.max_rect().right();
            });
        });
        out.textures_delta.clear();
        assert!(grid_right <= 562.0, "3-image bubble overflowed right edge: {grid_right}");
        assert!(col_right <= 562.0, "column max_rect expanded after 3-image bubble: {col_right}");
    }
}


/// Круглая кнопка «вниз» над полем ввода: стрелка; пока агент работает — бегущие точки,
/// при наведении снова стрелка. Возвращает true по нажатию.
fn scroll_down_button(ui: &mut Ui, area: egui::Rect, running: bool) -> bool {
    let r = 19.0;
    let center = egui::pos2(area.center().x, area.bottom() - r - 12.0);
    let rect = egui::Rect::from_center_size(center, egui::vec2(r * 2.0, r * 2.0));
    let mut clicked = false;
    egui::Area::new(ui.make_persistent_id("scroll-down-btn"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ui.ctx(), |ui| {
            let (rect, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
            let resp = hand(resp);
            clicked = resp.clicked();
            let hovered = resp.hovered();
            let p = ui.painter();
            p.circle(rect.center(), r, if hovered { CARD_HI } else { CARD }, Stroke::new(1.0, BORDER_HI));
            let c = rect.center();
            if running && !hovered {
                // Три точки с бегущей яркостью.
                let time = ui.input(|i| i.time);
                for k in 0..3 {
                    let phase = ((time * 2.2 - k as f64 * 0.35).sin() * 0.5 + 0.5) as f32;
                    let col = TEXT2.gamma_multiply(0.35 + 0.65 * phase);
                    p.circle_filled(egui::pos2(c.x + (k as f32 - 1.0) * 8.0, c.y), 2.4, col);
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
            } else {
                let st = Stroke::new(1.8, if hovered { TEXT } else { TEXT2 });
                p.line_segment([egui::pos2(c.x, c.y - 6.0), egui::pos2(c.x, c.y + 6.0)], st);
                p.line_segment([egui::pos2(c.x - 5.0, c.y + 1.0), egui::pos2(c.x, c.y + 6.0)], st);
                p.line_segment([egui::pos2(c.x + 5.0, c.y + 1.0), egui::pos2(c.x, c.y + 6.0)], st);
            }
        });
    clicked
}
