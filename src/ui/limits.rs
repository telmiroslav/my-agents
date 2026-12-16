//! Правая панель: общие лимиты каждого провайдера (по всем его аккаунтам)
//! и заполненность контекста открытого чата.

use super::sidebar::section_label;
use super::theme::{self, icon, *};
use super::widgets::{self, hand, icon_button};
use crate::app::{fmt_reset, App};
use crate::config::Provider;
use crate::i18n::t;
use chrono::{DateTime, Utc};
use egui::{Align, Color32, Frame, Layout, Margin, RichText, Sense, Stroke, Ui};

/// Общий лимит пула: средняя загрузка по аккаунтам (у всех аккаунтов один
/// тариф, поэтому среднее = доля израсходованного общего запаса).
struct PoolLimit {
    label: String,
    used: f32,
    /// Ближайший сброс среди аккаунтов.
    reset: Option<DateTime<Utc>>,
}

impl App {
    fn pool_limits(&self, p: Provider) -> (Vec<PoolLimit>, usize, usize) {
        let pool = self.pool(p);
        let mut order: Vec<String> = vec![];
        let mut sums: std::collections::HashMap<String, (f32, usize, Option<DateTime<Utc>>)> = Default::default();
        let mut with_data = 0;
        let logged: Vec<_> = pool.iter().filter(|a| self.logged_in(&a.id) == Some(true)).collect();
        for a in &logged {
            let Some(st) = self.accounts.get(&a.id) else { continue };
            if !st.limits.is_empty() {
                with_data += 1;
            }
            for l in &st.limits {
                if !order.contains(&l.label) {
                    order.push(l.label.clone());
                }
                let e = sums.entry(l.label.clone()).or_insert((0.0, 0, None));
                e.0 += l.used_pct;
                e.1 += 1;
                if let Some(t) = l.resets_at {
                    e.2 = Some(e.2.map_or(t, |x: DateTime<Utc>| x.min(t)));
                }
            }
        }
        // Среднее считаем только по аккаунтам, которые сообщили этот лимит: если у аккаунта
        // нет, например, 5-часового окна (недельный уже исчерпан), он не должен занижать цифру.
        let out = order
            .into_iter()
            .map(|label| {
                let (sum, n, reset) = sums[&label];
                PoolLimit { used: sum / n.max(1) as f32, reset, label }
            })
            .collect();
        (out, logged.len(), with_data)
    }

    pub fn limits_panel(&mut self, ui: &mut Ui) {
        let (hrect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), Sense::hover());
        {
            let mut h = ui.new_child(egui::UiBuilder::new().max_rect(hrect).layout(Layout::left_to_right(Align::Center)));
            h.label(RichText::new(format!("{}  {}", icon::GAUGE, t("Лимиты", "Limits"))).size(16.0).color(TEXT));
            h.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icon::REFRESH, t("Обновить лимиты всех аккаунтов", "Refresh the limits of all accounts"), false).clicked() {
                    for a in self.cfg.accounts.clone() {
                        self.probe(&a.id);
                    }
                }
            });
        }
        ui.add_space(8.0);

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            self.limits_content(ui);
        });
    }

    /// Карточки лимитов без собственной прокрутки (используется и в правой панели, и в Настройках).
    pub fn limits_content(&mut self, ui: &mut Ui) {
            // Контекст открытого чата: текущая модель, обновляется во время ответа.
            if let Some(l) = self.open.as_ref().and_then(|id| self.live.get(id)) {
                let prov = l.s.provider.unwrap_or(Provider::Claude);
                let model = self.model_name(prov, l.s.model.as_deref());
                let running = l.running;
                let ctx = l.context;
                section_label(ui, t("КОНТЕКСТ ЧАТА", "CHAT CONTEXT"));
                ui.add_space(4.0);
                card(ui, true, |ui| {
                    let pct_text = ctx.and_then(|(used, size)| (size > 0).then(|| format!("{:.0}%", used as f32 / size as f32 * 100.0)));
                    let (rrect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::hover());
                    let cy = rrect.center().y;
                    theme::paint_badge(ui, egui::Rect::from_center_size(egui::pos2(rrect.left() + 10.0, cy), egui::vec2(20.0, 20.0)), prov);
                    let mut right_x = rrect.right();
                    if let Some(pt) = &pct_text {
                        let g = widgets::layout(ui, pt, 18.0, TEXT, 80.0);
                        right_x -= g.size().x;
                        ui.painter().galley(egui::pos2(right_x, cy - g.size().y / 2.0), g, TEXT);
                        right_x -= 8.0;
                    }
                    if running {
                        let sp = egui::Rect::from_center_size(egui::pos2(right_x - 7.0, cy), egui::vec2(14.0, 14.0));
                        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(sp).layout(Layout::centered_and_justified(egui::Direction::LeftToRight)));
                        c.add(egui::Spinner::new().size(11.0).color(ACCENT));
                        right_x -= 20.0;
                    }
                    widgets::text_at(ui, rrect.left() + 28.0, cy, &model, 13.5, TEXT, (right_x - (rrect.left() + 28.0)).max(24.0));
                    ui.add_space(4.0);
                    match ctx {
                        Some((used, size)) if size > 0 => {
                            let pct = used as f32 / size as f32 * 100.0;
                            theme::bar(ui, pct / 100.0, theme::level_color(pct));
                            ui.add_space(2.0);
                            ui.label(RichText::new(format!("{} {} {} {}", kilo(used), t("из", "of"), kilo(size), t("токенов", "tokens"))).size(11.5).color(FAINT));
                            if pct >= 80.0 {
                                ui.label(RichText::new(t("Скоро агент сожмёт контекст сам", "The agent will compact context soon")).size(11.5).color(WARN));
                            }
                        }
                        Some((used, _)) => {
                            theme::bar(ui, 0.0, OK);
                            ui.add_space(2.0);
                            ui.label(RichText::new(format!("{} {} · {}", kilo(used), t("токенов", "tokens"), t("размер окна узнаю после ответа", "window size appears after reply"))).size(11.5).color(FAINT));
                        }
                        None => {
                            theme::bar(ui, 0.0, OK);
                            ui.add_space(2.0);
                            ui.label(RichText::new(t("Появится после первого ответа агента", "Appears after the agent's first reply")).size(11.5).color(FAINT));
                        }
                    }
                });
                ui.add_space(12.0);
            }

            section_label(ui, t("ОБЩИЕ ПО ВСЕМ АККАУНТАМ", "SHARED ACROSS ALL ACCOUNTS"));
            ui.add_space(4.0);
            // Текущий провайдер активного чата всегда первым, остальные — следом.
            let current = self.current_pick().provider;
            let mut order = Vec::with_capacity(Provider::ALL.len());
            order.push(current);
            for p in Provider::ALL {
                if p != current {
                    order.push(p);
                }
            }
            for p in order {
                let pool = self.pool(p);
                if pool.is_empty() {
                    continue;
                }
                let (limits, logged, _with_data) = self.pool_limits(p);
                let free = pool.iter().filter(|a| self.usable(a) && self.exhausted(a, None).is_none() && self.logged_in(&a.id) == Some(true)).count();
                let free_3p = if p == Provider::Gemini {
                    pool.iter().filter(|a| self.usable(a) && self.exhausted(a, Some("claude")).is_none() && self.logged_in(&a.id) == Some(true)).count()
                } else {
                    0
                };
                let probing = pool.iter().any(|a| self.accounts.get(&a.id).is_some_and(|s| s.probing));
                let open = self.limits_details.contains(&p);
                let mut toggle = false;
                card(ui, p == current, |ui| {
                    let (hrect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::hover());
                    let cy = hrect.center().y;
                    theme::paint_badge(ui, egui::Rect::from_center_size(egui::pos2(hrect.left() + 11.0, cy), egui::vec2(22.0, 22.0)), p);
                    let nw = widgets::text_at(ui, hrect.left() + 30.0, cy, p.name(), 15.0, TEXT, 100.0);
                    let (txt, col) = if logged == 0 {
                        (t("нет входа", "not signed in").to_string(), FAINT)
                    } else if free == 0 && p == Provider::Gemini && free_3p > 0 {
                        (t("Gemini исчерпан · Claude/GPT есть", "Gemini used up · Claude/GPT left").to_string(), WARN)
                    } else if free == 0 {
                        (t("всё исчерпано", "all used up").to_string(), BAD)
                    } else {
                        (format!("{} {free} {} {logged}", t("доступно", "available"), t("из", "of")), TEXT2)
                    };
                    let right_x = if probing { hrect.right() - 20.0 } else { hrect.right() };
                    widgets::text_at(ui, hrect.left() + 30.0 + nw + 8.0, cy + 0.5, &txt, 11.5, col, (right_x - (hrect.left() + 30.0 + nw + 8.0)).max(20.0));
                    if probing {
                        let sp = egui::Rect::from_center_size(egui::pos2(hrect.right() - 7.0, cy), egui::vec2(14.0, 14.0));
                        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(sp).layout(Layout::centered_and_justified(egui::Direction::LeftToRight)));
                        c.add(egui::Spinner::new().size(11.0).color(FAINT));
                    }
                    if logged == 0 {
                        ui.add_space(4.0);
                        ui.label(RichText::new(t("Войди хотя бы в один аккаунт слева внизу", "Sign in to at least one account at the bottom left")).size(12.0).color(FAINT));
                        return;
                    }
                    if limits.is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new(t("Нет данных о лимитах", "No limit data")).size(12.0).color(FAINT));
                    }
                    for l in &limits {
                        ui.add_space(6.0);
                        row(ui, &l.label, &format!("{:.0}%", l.used), 12.5, TEXT2, TEXT);
                        theme::bar(ui, l.used / 100.0, theme::level_color(l.used));
                        if let Some(rt) = l.reset {
                            ui.label(RichText::new(format!("{} {}", t("ближайший сброс", "next reset"), fmt_reset(rt))).size(11.5).color(FAINT));
                        }
                    }
                    if pool.len() > 1 || open {
                        ui.add_space(6.0);
                        let (tr, tresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), Sense::click());
                        if tresp.hovered() {
                            ui.painter().rect_filled(tr, 6, Color32::from_white_alpha(10));
                        }
                        let tcy = tr.center().y;
                        widgets::glyph(ui, egui::pos2(tr.left() + 8.0, tcy), if open { icon::DOWN } else { icon::RIGHT }, 9.0, FAINT);
                        widgets::text_at(ui, tr.left() + 20.0, tcy, t("По аккаунтам", "By account"), 11.5, if tresp.hovered() { TEXT2 } else { FAINT }, tr.width() - 24.0);
                        toggle = hand(tresp).clicked();
                    }
                    if open {
                        for a in &pool {
                            let st = self.accounts.get(&a.id);
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&a.label).size(12.5).color(TEXT2));
                                if self.exhausted(a, None).is_some() {
                                    ui.label(RichText::new(t("исчерпан", "limit reached")).size(11.0).color(BAD));
                                } else if st.and_then(|s| s.status.logged_in) == Some(false) {
                                    ui.label(RichText::new(t("нет входа", "not signed in")).size(11.0).color(FAINT));
                                }
                            });
                            for l in st.map(|s| s.limits.clone()).unwrap_or_default() {
                                row(ui, &l.label, &format!("{:.0}%", l.used_pct), 11.0, FAINT, TEXT2);
                                theme::thin_bar(ui, l.used_pct / 100.0, theme::level_color(l.used_pct));
                            }
                        }
                    }
                });
                if toggle && !self.limits_details.remove(&p) {
                    self.limits_details.insert(p);
                }
                ui.add_space(8.0);
            }
    }
}

fn card(ui: &mut Ui, active: bool, f: impl FnOnce(&mut Ui)) {
    Frame::NONE
        .fill(CARD)
        .stroke(Stroke::new(1.0, if active { BORDER_HI } else { BORDER }))
        .corner_radius(12)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            f(ui);
        });
}

fn row(ui: &mut Ui, left: &str, right: &str, size: f32, left_col: Color32, right_col: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), size + 5.0), Sense::hover());
    let cy = rect.center().y;
    let rg = widgets::layout(ui, right, size, right_col, 64.0);
    let max_l = (rect.width() - rg.size().x - 8.0).max(20.0);
    widgets::text_at(ui, rect.left(), cy, left, size, left_col, max_l);
    ui.painter().galley(egui::pos2(rect.right() - rg.size().x, cy - rg.size().y / 2.0), rg, right_col);
}

fn kilo(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{:.0}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}
