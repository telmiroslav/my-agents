//! Окна: вход в аккаунт, дерево папок, импорт разговоров.

use super::theme::{self, icon, *};
use super::widgets::{self, danger_button, primary_button, soft_button, soft_button_enabled};
use crate::app::{App, TreeDlg};
use crate::config::Node;
use crate::i18n::t;
use crate::proto::proc::open_url;
use egui::{Align, Align2, Color32, Frame, Layout, Margin, RichText, Sense, Stroke};

fn backdrop(ctx: &egui::Context, id: &str) -> bool {
    let screen = ctx.content_rect();
    let mut clicked = false;
    egui::Area::new(egui::Id::unique(("dlg-backdrop", id)))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(rect, 0, Color32::from_black_alpha(120));
            clicked = resp.clicked();
        });
    clicked
}

fn window<'a>(ctx: &egui::Context, title: &'a str) -> egui::Window<'a> {
    let shadow = ctx.style_of(egui::Theme::Dark).visuals.window_shadow;
    egui::Window::new(title)
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .auto_sized()
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_CENTER, [0.0, -24.0])
        .frame(Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER_HI)).corner_radius(16).shadow(shadow).inner_margin(Margin::same(20)))
}

/// Полоса кнопок внизу диалога фиксированной высоты: `right_to_left(Align::Center)`
/// прямо внутри вертикального `Window` растягивает окно на всю высоту по умолчанию.
fn dialog_actions(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 34.0), Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
    });
}

fn delete_chat_content(ui: &mut egui::Ui, title: &str) -> (bool, bool) {
    let (mut yes, mut no) = (false, false);
    ui.set_width(380.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (badge, _) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), Sense::hover());
        ui.painter().rect_filled(badge, 9, BAD.gamma_multiply(0.14));
        widgets::glyph(ui, badge.center(), icon::TRASH, 14.0, BAD);
        ui.label(RichText::new(t("Удалить чат?", "Delete chat?")).size(17.0).color(TEXT));
    });
    ui.add_space(10.0);
    ui.add(egui::Label::new(RichText::new(format!("«{title}» {}", t("будет удалён из оболочки. Это нельзя отменить.", "will be deleted from the app. This can't be undone."))).size(14.0).color(TEXT2)).wrap());
    ui.add_space(4.0);
    ui.add(egui::Label::new(RichText::new(t("Файлы в папке и родные истории агентов не трогаются.", "Files in the folder and the agents' own histories are not touched.")).size(12.0).color(FAINT)).wrap());
    ui.add_space(16.0);
    dialog_actions(ui, |ui| {
        yes = danger_button(ui, t("Удалить", "Delete"), true).clicked();
        no = soft_button(ui, t("Отмена", "Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
    });
    (yes, no)
}

impl App {
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        self.dlg_login_ui(ctx);
        self.dlg_tree_ui(ctx);
    }

    fn dlg_tree_ui(&mut self, ctx: &egui::Context) {
        if matches!(self.dlg_tree, Some(TreeDlg::Import { .. })) {
            return self.dlg_import_ui(ctx);
        }
        if let Some(TreeDlg::DeleteChat { folder, id, title }) = &self.dlg_tree {
            let (folder, id, title) = (folder.clone(), id.clone(), title.clone());
            let outside = backdrop(ctx, "delete-chat-dlg");
            let (mut yes, mut no) = (false, outside);
            window(ctx, "delete-chat-dlg").show(ctx, |ui| {
                let (y, n) = delete_chat_content(ui, &title);
                yes = y;
                no = no || n;
            });
            if yes {
                self.dlg_tree = None;
                self.delete_chat(&folder, &id);
            } else if no {
                self.dlg_tree = None;
            }
            return;
        }
        let Some(dlg) = &mut self.dlg_tree else { return };
        let (title, hint, field): (&str, &str, &mut String) = match dlg {
            TreeDlg::NewDiskFolder { name, .. } => (
                t("Новая папка на диске", "New folder on disk"),
                t("Папка создастся на диске внутри выбранной, а в дереве встанет рядом с ней", "The folder will be created on disk inside the selected one and placed next to it in the tree"),
                name,
            ),
            TreeDlg::Import { .. } | TreeDlg::DeleteChat { .. } => return,
        };
        let outside = backdrop(ctx, "new-disk-folder-dlg");
        let mut ok = false;
        let mut close = outside;
        window(ctx, "new-disk-folder-dlg").show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(title).size(17.5).color(TEXT));
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(hint).size(12.5).color(TEXT2)).wrap());
            ui.add_space(10.0);
            let r = ui.add(egui::TextEdit::singleline(field).hint_text(t("Имя папки", "Folder name")).desired_width(f32::INFINITY));
            r.request_focus();
            let valid = !field.trim().is_empty();
            ui.add_space(14.0);
            dialog_actions(ui, |ui| {
                ok = primary_button(ui, t("Создать", "Create"), valid).clicked() || (valid && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                close = close || soft_button(ui, t("Отмена", "Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if ok {
            let dlg = self.dlg_tree.take().unwrap();
            match dlg {
                TreeDlg::NewDiskFolder { parent, name } => {
                    let name = name.trim().to_string();
                    let base = self.cfg.node(&parent).and_then(|n| n.path.clone());
                    match base {
                        Some(_) if name.is_empty() || name.contains('/') || name.starts_with('.') => self.toast(t("Недопустимое имя папки", "Invalid folder name")),
                        Some(b) => {
                            let p = b.join(&name);
                            match std::fs::create_dir(&p) {
                                Ok(()) => {
                                    // Папки не вкладываются друг в друга: новая встаёт сразу после.
                                    let n = Node::new(name, Some(p));
                                    let id = n.id.clone();
                                    self.cfg.add_node(None, n);
                                    self.cfg.place_node(&id, &parent, true);
                                    self.save_cfg();
                                    self.select_node(&id);
                                }
                                Err(e) => self.toast(format!("{}: {e}", t("Не удалось создать папку", "Could not create folder"))),
                            }
                        }
                        None => {}
                    }
                }
                TreeDlg::Import { .. } | TreeDlg::DeleteChat { .. } => {}
            }
        } else if close {
            self.dlg_tree = None;
        }
    }

    fn dlg_import_ui(&mut self, ctx: &egui::Context) {
        let Some(TreeDlg::Import { node, folder, list, imported }) = &self.dlg_tree else { return };
        let (node, folder, list, imported) = (node.clone(), folder.clone(), list.clone(), imported.clone());
        let outside = backdrop(ctx, "import-claude-dlg");
        let mut close = outside;
        let mut pick = None;
        window(ctx, "import-claude-dlg").show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                theme::provider_badge(ui, crate::config::Provider::Claude, 24.0);
                ui.label(RichText::new(t("Перенести разговоры Claude Code", "Import Claude Code conversations")).size(17.5).color(TEXT));
            });
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(format!("{}: {}", t("Папка", "Folder"), folder.display())).size(12.0).color(FAINT)).truncate());
            ui.add(egui::Label::new(RichText::new(t("Сюда попадают и сессии из Claude Desktop. Переписка переносится в чат, а Claude продолжит этот же разговор у себя.", "Includes sessions from Claude Desktop too. The messages are copied into a chat and Claude continues the same conversation.")).size(12.5).color(TEXT2)).wrap());
            ui.add_space(10.0);
            if list.is_empty() {
                ui.label(RichText::new(t("В этой папке нет разговоров Claude Code.", "No Claude Code conversations in this folder.")).color(FAINT));
            }
            egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
                for c in &list {
                    Frame::NONE.fill(CARD_HI).corner_radius(10).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let done = imported.contains(&c.id);
                        ui.horizontal(|ui| {
                            let right_w = if done { 130.0 } else { 112.0 };
                            let left_w = (ui.available_width() - right_w - 8.0).max(120.0);
                            ui.allocate_ui_with_layout(egui::vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(left_w);
                                ui.spacing_mut().item_spacing.y = 2.0;
                                ui.add(egui::Label::new(RichText::new(&c.title).size(14.0).color(TEXT)).truncate());
                                let acc = self.account(&c.account).map(|a| a.label).unwrap_or_default();
                                let mb = c.size as f64 / 1_048_576.0;
                                ui.add(egui::Label::new(RichText::new(format!("{} · {:.1} {} · {acc}", crate::store::fmt_time(&c.modified), mb, t("МБ", "MB"))).size(11.5).color(FAINT)).truncate());
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if done {
                                    ui.label(RichText::new(format!("{}  {}", icon::CHECK, t("уже перенесён", "already imported"))).size(12.0).color(OK));
                                } else if primary_button(ui, t("Перенести", "Import"), true).clicked() {
                                    pick = Some(c.clone());
                                }
                            });
                        });
                    });
                    ui.add_space(4.0);
                }
            });
            ui.add_space(10.0);
            dialog_actions(ui, |ui| {
                close = close || soft_button(ui, t("Закрыть", "Close")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if let Some(c) = pick {
            self.import_session(&node, &folder, c);
        }
        if close {
            self.dlg_tree = None;
        }
    }

    fn dlg_login_ui(&mut self, ctx: &egui::Context) {
        let Some(acc_id) = self.dlg_login.clone() else { return };
        let Some(acc) = self.account(&acc_id) else {
            self.dlg_login = None;
            return;
        };
        let mut close = false;
        let mut cancel = false;
        let mut send_code: Option<String> = None;
        {
            let Some(l) = self.accounts.get_mut(&acc_id).and_then(|s| s.login.as_mut()) else {
                self.dlg_login = None;
                return;
            };
            let _ = backdrop(ctx, "login-dlg");
            window(ctx, "login-dlg").show(ctx, |ui| {
                ui.set_width(460.0);
                ui.label(RichText::new(format!("{} {}", t("Вход:", "Sign in:"), acc.label)).size(17.5).color(TEXT));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    theme::provider_badge(ui, acc.provider, 22.0);
                    ui.label(RichText::new(format!("{} {} {}", acc.provider.name(), t("через", "via"), acc.provider.cli())).color(TEXT2));
                });
                if let Some(h) = &acc.home {
                    ui.add(egui::Label::new(RichText::new(format!("{} {}", t("Отдельный профиль:", "Separate profile:"), h.display())).size(11.5).color(FAINT)).truncate());
                }
                ui.add_space(10.0);
                match l.done {
                    None => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                            ui.label(RichText::new(t("Жду входа в браузере…", "Waiting for browser sign-in…")).color(TEXT));
                        });
                    }
                    Some(true) => {
                        ui.label(RichText::new(format!("{}  {}", icon::CHECK, t("Вход выполнен", "Signed in"))).color(OK));
                    }
                    Some(false) => {
                        ui.label(RichText::new(format!("{}  {}", icon::WARN, t("Вход не завершён", "Sign-in did not complete"))).color(BAD));
                    }
                }
                if let Some(u) = &l.url {
                    ui.add_space(8.0);
                    if soft_button(ui, &format!("{}  {}", icon::LINK, t("Открыть страницу входа", "Open sign-in page"))).on_hover_text(u.as_str()).clicked() {
                        open_url(u);
                    }
                }
                if !l.lines.is_empty() {
                    ui.add_space(8.0);
                    Frame::NONE.fill(Color32::from_rgb(0x1a, 0x1a, 0x19)).corner_radius(8).inner_margin(Margin::same(8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical().max_height(140.0).stick_to_bottom(true).show(ui, |ui| {
                            for line in l.lines.iter().rev().take(14).rev() {
                                ui.add(egui::Label::new(RichText::new(line).monospace().size(11.5).color(TEXT2)).wrap().selectable(true));
                            }
                        });
                    });
                }
                if l.done.is_none() && l.proc.is_some() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t("Если браузер показал код, вставь его сюда:", "If the browser showed a code, paste it here:")).size(12.5).color(TEXT2));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let code_w = (ui.available_width() - 104.0).max(160.0);
                        ui.add(egui::TextEdit::singleline(&mut l.code).desired_width(code_w));
                        let has = !l.code.trim().is_empty();
                        if soft_button_enabled(ui, t("Отправить", "Submit"), has).clicked() {
                            send_code = Some(std::mem::take(&mut l.code));
                        }
                    });
                }
                ui.add_space(12.0);
                dialog_actions(ui, |ui| {
                    if l.done.is_some() {
                        close = primary_button(ui, t("Готово", "Done"), true).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    } else {
                        cancel = soft_button(ui, t("Отмена", "Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                    }
                });
            });
            if let (Some(code), Some(p)) = (&send_code, &l.proc) {
                p.send_raw(&format!("{}\n", code.trim()));
            }
        }
        if cancel {
            self.cancel_login(&acc_id);
        } else if close {
            if let Some(s) = self.accounts.get_mut(&acc_id) {
                s.login = None;
            }
            self.dlg_login = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_chat_dialog_is_compact_without_empty_void() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0))),
            ..Default::default()
        };
        let mut win_h = 0.0_f32;
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                let inner = window(ui.ctx(), "delete-chat-dlg").show(ui.ctx(), |ui| {
                    let _ = delete_chat_content(ui, "сделай картинку гор");
                });
                if let Some(ir) = inner {
                    win_h = ir.response.rect.height();
                }
            });
            out.textures_delta.clear();
        }
        assert!(win_h > 100.0 && win_h < 220.0, "dialog height should stay compact, got {win_h}");
    }
}
