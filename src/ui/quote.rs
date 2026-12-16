//! Цитирование выделенного в чате текста, как в Claude Desktop.
//!
//! Выделил текст ответа — над ним всплывает панель «Цитировать». Нажатие открывает мини-поле «Ответить»
//! с цитатой наверху; Enter отправляет ответ вместе с цитатой (markdown-блок `> …`), агент видит, к чему он относится.

use super::theme::{icon, *};
use super::widgets::{self, hand};
use crate::app::App;
use crate::i18n::t;
use egui::{Color32, FontId, Id, Key, KeyboardShortcut, Modifiers, Order, Rect, Sense, Stroke, Ui, pos2, vec2};

/// Состояние всплывающей панели цитирования.
#[derive(Default)]
pub struct QuoteUi {
    /// Снимок цитаты на момент нажатия «Цитировать».
    pub text: String,
    /// Что пользователь пишет в ответ.
    pub reply: String,
    /// Открыто ли поле ответа (иначе над выделением только панель с кнопкой).
    pub open: bool,
    /// Поставить курсор в поле ответа в этом кадре.
    pub focus: bool,
}

/// Цитата в виде markdown-блока: каждая строка с «> », пустые строки — просто «>».
pub fn format_quote(sel: &str) -> String {
    sel.trim()
        .lines()
        .map(|l| if l.trim().is_empty() { ">".to_string() } else { format!("> {}", l.trim_end()) })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Текст цитаты в одну строку для превью в поле ответа.
fn flatten(sel: &str) -> String {
    sel.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Стрелка «Enter» (вниз и влево с наконечником) по центру `c`.
fn enter_arrow(painter: &egui::Painter, c: egui::Pos2, color: Color32) {
    let line = Stroke::new(1.4, color);
    let (a, b, d) = (pos2(c.x + 4.5, c.y - 4.0), pos2(c.x + 4.5, c.y + 1.5), pos2(c.x - 4.5, c.y + 1.5));
    painter.line_segment([a, b], line);
    painter.line_segment([b, d], line);
    painter.line_segment([d, pos2(c.x - 1.5, c.y - 1.5)], line);
    painter.line_segment([d, pos2(c.x - 1.5, c.y + 4.5)], line);
}

const PANEL_FILL: Color32 = Color32::from_rgb(0x2b, 0x2a, 0x28);

impl App {
    /// Панель цитирования над выделенным текстом чата. `viewport` — видимая область ленты.
    pub fn quote_overlay(&mut self, ui: &mut Ui, id: &str, viewport: Rect) {
        let ctx = ui.ctx().clone();
        let Some(info) = egui_commonmark::chat_select::selection_info(&ctx) else {
            // Выделение снято (клик мимо, Esc, смена чата) — панель закрывается.
            if self.quote.take().is_some() && self.quote_dictating {
                self.cancel_dictation();
            }
            return;
        };
        let open = self.quote.as_ref().is_some_and(|q| q.open);
        // Пока выделение ещё тянут, панели нет: она появляется, когда кнопку мыши отпустили.
        if info.dragging && !open {
            return;
        }
        // Выделение целиком за краем экрана.
        if info.last.bottom() < viewport.top() || info.first.top() > viewport.bottom() {
            return;
        }

        let font = FontId::proportional(14.0);
        let row_h = ui.fonts_mut(|f| f.layout_no_wrap("Hg".into(), font.clone(), TEXT)).size().y;
        let lbl = t("Цитировать", "Quote");
        let lbl_g = widgets::layout(ui, lbl, 13.5, TEXT, 240.0);
        let btn_w = lbl_g.size().x + 26.0;
        let (w, h, quote_g, in_w, rows) = if open {
            let w = 380.0_f32.min((viewport.width() - 16.0).max(240.0));
            let quote_w = w - 28.0 - 14.0;
            let mut job = egui::text::LayoutJob::simple(flatten(&self.quote.as_ref().map(|q| q.text.clone()).unwrap_or_default()), FontId::proportional(13.0), TEXT2, quote_w);
            job.wrap.max_rows = 2;
            job.wrap.break_anywhere = true;
            job.wrap.overflow_character = Some('…');
            let g = ui.fonts_mut(|f| f.layout_job(job));
            let in_w = w - 16.0 - 14.0 - 30.0 * 2.0 - 4.0;
            let reply = self.quote.as_ref().map(|q| q.reply.clone()).unwrap_or_default();
            let rows = ui.fonts_mut(|f| f.layout(if reply.is_empty() { " ".into() } else { reply }, font.clone(), TEXT, in_w)).rows.len().clamp(1, 5);
            let h = 14.0 + g.size().y + 12.0 + (rows as f32 * row_h).max(26.0) + 12.0;
            (w, h, Some(g), in_w, rows)
        } else {
            (5.0 + btn_w + 13.0 + 34.0 + 5.0, 38.0, None, 0.0, 1)
        };

        // Над началом выделения; если сверху нет места — под его концом.
        let gap = 8.0;
        let min_x = viewport.left() + 8.0;
        let x = (info.first.left() - 10.0).clamp(min_x, (viewport.right() - w - 8.0).max(min_x));
        let min_y = viewport.top() + 4.0;
        let mut y = info.first.top() - gap - h;
        if y < min_y {
            y = info.last.bottom() + gap;
        }
        y = y.clamp(min_y, (viewport.bottom() - h - 4.0).max(min_y));
        let panel = Rect::from_min_size(pos2(x, y), vec2(w, h));

        let mut do_open = false;
        let mut do_mic = false;
        let mut do_send = false;
        let mut do_stop_mic = false;
        let edit_id = Id::unique("quote-reply-edit");
        egui::Area::new(Id::unique("quote-overlay")).order(Order::Foreground).fixed_pos(panel.min).constrain(false).show(&ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(panel.size(), Sense::hover());
            let rr = if open { 18 } else { 14 };
            ui.painter().add(egui::Shadow { offset: [0, 6], blur: 22, spread: 0, color: Color32::from_black_alpha(120) }.as_shape(rect, rr));
            ui.painter().rect_filled(rect, rr, PANEL_FILL);
            ui.painter().rect_stroke(rect, rr, Stroke::new(1.0, BORDER_HI.gamma_multiply(0.7)), egui::StrokeKind::Inside);

            if !open {
                // Панель: «Цитировать | микрофон».
                let by = rect.top() + 5.0;
                let b1 = Rect::from_min_size(pos2(rect.left() + 5.0, by), vec2(btn_w, 28.0));
                let r1 = ui.interact(b1, Id::unique("quote-btn"), Sense::click());
                if r1.hovered() {
                    ui.painter().rect_filled(b1, 9, CARD_HI);
                }
                widgets::text_at(ui, b1.left() + 13.0, b1.center().y, lbl, 13.5, TEXT, 240.0);
                let sep_x = b1.right() + 6.5;
                ui.painter().line_segment([pos2(sep_x, rect.top() + 11.0), pos2(sep_x, rect.bottom() - 11.0)], Stroke::new(1.0, BORDER));
                let b2 = Rect::from_min_size(pos2(sep_x + 6.5, by), vec2(34.0, 28.0));
                let r2 = ui.interact(b2, Id::unique("quote-mic"), Sense::click());
                if r2.hovered() {
                    ui.painter().rect_filled(b2, 9, CARD_HI);
                }
                widgets::glyph(ui, b2.center(), icon::MIC, 13.0, if r2.hovered() { TEXT } else { TEXT2 });
                if hand(r1).clicked() {
                    do_open = true;
                }
                if hand(r2).on_hover_text(t("Надиктовать ответ", "Dictate a reply")).clicked() {
                    do_open = true;
                    do_mic = true;
                }
                return;
            }

            // Цитата: полоска слева и два первых ряда текста.
            let top = rect.top() + 14.0;
            if let Some(g) = quote_g {
                let qh = g.size().y;
                ui.painter().rect_filled(Rect::from_min_size(pos2(rect.left() + 16.0, top), vec2(2.5, qh)), 1, BORDER_HI);
                ui.painter().galley(pos2(rect.left() + 28.0, top), g, TEXT2);
                let in_top = top + qh + 12.0;
                let in_h = (rows as f32 * row_h).max(26.0);
                let in_rect = Rect::from_min_size(pos2(rect.left() + 16.0, in_top + (in_h - rows as f32 * row_h) / 2.0), vec2(in_w, rows as f32 * row_h));
                let focused = ui.ctx().memory(|m| m.has_focus(edit_id));
                // Enter отправляет, Shift+Enter — новая строка.
                if focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                    do_send = true;
                }
                let mut reply = self.quote.as_ref().map(|q| q.reply.clone()).unwrap_or_default();
                let before = reply.clone();
                let provider_name = self.current_pick().provider.name();
                let reply_hint = format!("{} {provider_name}", t("Ответить", "Reply to"));
                ui.scope_builder(egui::UiBuilder::new().max_rect(in_rect), |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut reply)
                            .id(edit_id)
                            .frame(egui::Frame::NONE)
                            .margin(egui::Margin::ZERO)
                            .desired_rows(1)
                            .desired_width(in_w)
                            .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
                            .font(FontId::proportional(14.0))
                            .hint_text(egui::RichText::new(reply_hint).color(FAINT)),
                    );
                });
                if reply != before {
                    if let Some(q) = self.quote.as_mut() {
                        q.reply = reply.clone();
                    }
                }
                if self.quote.as_mut().is_some_and(|q| std::mem::take(&mut q.focus)) {
                    ui.ctx().memory_mut(|m| m.request_focus(edit_id));
                    ui.ctx().request_repaint();
                }
                // Микрофон и отправка у первой строки поля.
                let cy = in_top + (in_h / 2.0).min(row_h / 2.0 + 6.0);
                let send_c = pos2(rect.right() - 14.0 - 15.0, cy);
                let mic_c = pos2(send_c.x - 30.0, cy);
                use crate::dictation::Phase;
                let mic_rect = Rect::from_center_size(mic_c, vec2(28.0, 28.0));
                let mic_resp = ui.interact(mic_rect, Id::unique("quote-mic2"), Sense::click());
                let mine = self.quote_dictating;
                let foreign = self.dictation.is_busy() && !mine;
                match (self.dictation.phase, mine) {
                    (Phase::Recording { .. }, true) => {
                        ui.painter().rect_filled(mic_rect.shrink(2.0), 8, BAD.gamma_multiply(0.85));
                        widgets::glyph(ui, mic_c, icon::STOP, 10.0, ON_ACCENT);
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                        if hand(mic_resp).on_hover_text(t("Остановить (Esc — отмена)", "Stop (Esc to cancel)")).clicked() {
                            do_stop_mic = true;
                        }
                    }
                    (Phase::Loading | Phase::Finishing, true) => {
                        ui.put(Rect::from_center_size(mic_c, vec2(14.0, 14.0)), egui::Spinner::new().size(14.0).color(TEXT2));
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
                        if hand(mic_resp).clicked() && self.dictation.phase == Phase::Loading {
                            do_stop_mic = true;
                        }
                    }
                    _ => {
                        if mic_resp.hovered() && !foreign {
                            ui.painter().rect_filled(mic_rect, 8, CARD_HI);
                        }
                        widgets::glyph(ui, mic_c, icon::MIC, 13.0, if foreign { FAINT.gamma_multiply(0.6) } else if mic_resp.hovered() { TEXT } else { TEXT2 });
                        if !foreign && hand(mic_resp).on_hover_text(t("Надиктовать ответ", "Dictate a reply")).clicked() {
                            do_mic = true;
                        }
                    }
                }
                let send_rect = Rect::from_center_size(send_c, vec2(28.0, 28.0));
                let send_resp = ui.interact(send_rect, Id::unique("quote-send"), Sense::click());
                let ready = self.quote.as_ref().is_some_and(|q| !q.reply.trim().is_empty());
                if send_resp.hovered() && ready {
                    ui.painter().rect_filled(send_rect, 8, CARD_HI);
                }
                enter_arrow(ui.painter(), send_c, if ready { TEXT } else { FAINT });
                if hand(send_resp).on_hover_text(t("Отправить (Enter)", "Send (Enter)")).clicked() {
                    do_send = true;
                }
            }
        });

        if do_open {
            self.quote = Some(QuoteUi { text: info.text.clone(), reply: String::new(), open: true, focus: true });
            ctx.request_repaint();
        }
        if do_mic || do_stop_mic {
            self.toggle_dictation_for_quote();
        }
        if do_send {
            self.send_quote(id);
        }
    }

    /// Отправить ответ вместе с цитатой: уходит отдельным сообщением, черновик в основном поле остаётся.
    fn send_quote(&mut self, id: &str) {
        let Some((quoted, reply)) = self.quote.as_ref().map(|q| (q.text.clone(), q.reply.trim().to_string())) else { return };
        if reply.is_empty() || self.open.as_deref() != Some(id) {
            return;
        }
        if self.quote_dictating {
            self.cancel_dictation();
        }
        let text = format!("{}\n\n{}", format_quote(&quoted), reply);
        self.quote = None;
        egui_commonmark::chat_select::clear(&self.ctx);
        let draft = std::mem::replace(&mut self.composer, text);
        let files = std::mem::take(&mut self.attachments);
        self.send();
        self.composer = draft;
        self.attachments = files;
        self.scroll_to_bottom = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_becomes_markdown_blockquote() {
        assert_eq!(format_quote("one\ntwo"), "> one\n> two");
        assert_eq!(format_quote("  a  \n\nb\n"), "> a\n>\n> b");
    }

    #[test]
    fn flatten_collapses_whitespace() {
        assert_eq!(flatten("a\n- b   c\n"), "a - b c");
    }
}
