//! Единое выделение текста в ленте чата:
//! - не сбрасывается при прокрутке, когда начало или конец выделения уходит за экран;
//! - работает по всей длине ответа (абзацы, списки, ссылки, встроенный код, блоки кода, таблицы);
//! - автопрокрутка при перетягивании выделения к верхнему или нижнему краю;
//! - двойной клик (слово), тройной клик (блок), Shift+клик, Ctrl+C и контекстное меню.

use std::sync::Arc;

use egui::{
    Align, Color32, Context, CornerRadius, CursorIcon, Direction, Event, FontId, FontSelection,
    Galley, Id, Key, LayerId, Pos2, Rect, Response, RichText, Sense, Stroke, TextStyle,
    TextWrapMode, Ui, WidgetText, pos2, vec2,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPos {
    pub run: usize,
    pub char_idx: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    Char,
    Word(TextPos, TextPos),
    Block(u64),
}

#[derive(Clone)]
struct TextRun {
    pos: Pos2,
    rect: Rect,
    galley: Arc<Galley>,
    block_id: u64,
    /// Высота первой строки (для оценки разрыва между абзацами при копировании).
    row_h: f32,
}

#[derive(Clone)]
struct ChatSelectState {
    chat_id: String,
    active: bool,
    viewport: Rect,
    layer_id: LayerId,
    block_seq: u64,
    anchor: Option<TextPos>,
    head: Option<TextPos>,
    dragging: bool,
    drag_mode: DragMode,
    press_origin: Option<Pos2>,
    /// Была ли нажата кнопка мыши именно на текстовом фрагменте в этом кадре.
    pressed_run: Option<(usize, Pos2, u8)>,
    /// Прошлое нажатие на тексте: время, место и номер в серии (1, 2, 3) — для двойного/тройного клика.
    last_press: Option<(f64, Pos2, u8)>,
    /// Наведён ли курсор на какой-либо текстовый фрагмент.
    any_hovered: bool,
    /// Фрагмент-ссылка, по которому кликнули в этом кадре.
    clicked_link: Option<String>,
    /// Все текстовые фрагменты чата в порядке чтения (включая ушедшие за экран).
    runs: Vec<TextRun>,
    /// Скопировано через Ctrl+C или меню в этом кадре.
    just_copied: bool,
}

impl Default for ChatSelectState {
    fn default() -> Self {
        Self {
            chat_id: String::new(),
            active: false,
            viewport: Rect::NOTHING,
            layer_id: LayerId::background(),
            block_seq: 0,
            anchor: None,
            head: None,
            dragging: false,
            drag_mode: DragMode::Char,
            press_origin: None,
            pressed_run: None,
            last_press: None,
            any_hovered: false,
            clicked_link: None,
            runs: Vec::new(),
            just_copied: false,
        }
    }
}

/// Максимальная пауза и сдвиг курсора между нажатиями одной серии (двойной/тройной клик).
const MULTI_CLICK_SECS: f64 = 0.5;
const MULTI_CLICK_DIST: f32 = 6.0;

fn state_id() -> Id {
    Id::unique("egui_commonmark_chat_select_v1")
}

fn with_state<R>(ctx: &Context, f: impl FnOnce(&mut ChatSelectState) -> R) -> R {
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<ChatSelectState>(state_id());
        f(st)
    })
}

pub fn is_active(ctx: &Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<ChatSelectState>(state_id())
            .is_some_and(|s| s.active)
    })
}

pub fn has_selection(ctx: &Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<ChatSelectState>(state_id())
            .is_some_and(|s| s.anchor.is_some() && s.head.is_some() && s.anchor != s.head)
    })
}

pub fn take_just_copied(ctx: &Context) -> bool {
    with_state(ctx, |s| std::mem::take(&mut s.just_copied))
}

pub fn clear(ctx: &Context) {
    with_state(ctx, |s| {
        s.anchor = None;
        s.head = None;
        s.dragging = false;
        s.press_origin = None;
    });
}

/// Начать кадр сбора текстовых фрагментов внутри `ScrollArea` ленты чата.
pub fn begin_frame(ui: &mut Ui, chat_id: &str, viewport: Rect) {
    let layer_id = ui.layer_id();
    with_state(ui.ctx(), |s| {
        if s.chat_id != chat_id {
            s.chat_id = chat_id.to_string();
            s.anchor = None;
            s.head = None;
            s.dragging = false;
            s.press_origin = None;
        }
        s.active = true;
        s.viewport = viewport;
        s.layer_id = layer_id;
        s.block_seq = 1;
        s.runs.clear();
        s.pressed_run = None;
        s.any_hovered = false;
        s.clicked_link = None;
        s.just_copied = false;
    });
}

/// Пометить границу логического блока (абзац, пункт списка, блок кода, сообщение),
/// чтобы при копировании между ними ставился перенос строки.
pub fn next_block(ctx: &Context) {
    with_state(ctx, |s| {
        if s.active {
            s.block_seq = s.block_seq.saturating_add(1);
        }
    });
}

fn paint_selection_bg(
    ui: &Ui,
    galley_pos: Pos2,
    galley: &Galley,
    start_char: usize,
    end_char: usize,
) {
    if start_char >= end_char {
        return;
    }
    let fill = ui.visuals().selection.bg_fill;
    let c0 = egui::text::CCursor::new(start_char);
    let c1 = egui::text::CCursor::new(end_char);
    let rc0 = galley.layout_from_cursor(c0);
    let rc1 = galley.layout_from_cursor(c1);
    let painter = ui.painter();

    for row_idx in rc0.row..=rc1.row {
        let Some(placed) = galley.rows.get(row_idx) else {
            continue;
        };
        let row_rect = placed.rect().translate(galley_pos.to_vec2());
        let x_min = if row_idx == rc0.row {
            galley_pos.x + placed.pos.x + placed.row.x_offset(rc0.column)
        } else {
            row_rect.left()
        };
        let x_max = if row_idx == rc1.row {
            galley_pos.x + placed.pos.x + placed.row.x_offset(rc1.column)
        } else {
            row_rect.right().max(x_min + 4.0)
        };
        if x_max > x_min {
            let r = Rect::from_min_max(pos2(x_min, row_rect.top()), pos2(x_max, row_rect.bottom()));
            painter.rect_filled(r, CornerRadius::same(2), fill);
        }
    }
}

fn run_selection_chars(
    sel: Option<(TextPos, TextPos)>,
    run_idx: usize,
    char_len: usize,
) -> Option<(usize, usize)> {
    let (start, end) = sel?;
    if run_idx < start.run || run_idx > end.run {
        return None;
    }
    let s = if run_idx == start.run {
        start.char_idx.min(char_len)
    } else {
        0
    };
    let e = if run_idx == end.run {
        end.char_idx.min(char_len)
    } else {
        char_len
    };
    (s < e).then_some((s, e))
}

fn layout_widget_text(
    ui: &mut Ui,
    text: WidgetText,
    wrap_mode: Option<TextWrapMode>,
    sense: Sense,
) -> (Pos2, Arc<Galley>, Response) {
    let valign = ui.text_valign();
    let mut layout_job = Arc::unwrap_or_clone(text.into_layout_job(
        ui.style(),
        FontSelection::Default,
        valign,
    ));

    let available_width = ui.available_width();
    let wrap_mode = wrap_mode.unwrap_or_else(|| ui.wrap_mode());
    if wrap_mode == TextWrapMode::Wrap
        && ui.layout().main_dir() == Direction::LeftToRight
        && ui.layout().main_wrap()
        && available_width.is_finite()
    {
        let cursor = ui.cursor();
        let first_row_indentation = (available_width - ui.available_size_before_wrap().x).max(0.0);
        layout_job.wrap.max_width = available_width;
        layout_job.first_row_min_height = cursor.height();
        layout_job.halign = Align::Min;
        layout_job.justify = false;
        if let Some(first_section) = layout_job.sections.first_mut() {
            first_section.leading_space = first_row_indentation;
        }
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(layout_job));
        let pos = pos2(ui.max_rect().left(), ui.cursor().top());
        let rect0 = galley.rows[0]
            .rect_without_leading_space()
            .translate(pos.to_vec2());
        let mut response = ui.allocate_rect(rect0, sense);
        response.set_intrinsic_size(galley.intrinsic_size());
        for placed_row in galley.rows.iter().skip(1) {
            let rect = placed_row.rect().translate(pos.to_vec2());
            response |= ui.allocate_rect(rect, sense);
        }
        (pos, galley, response)
    } else {
        match wrap_mode {
            TextWrapMode::Extend => {
                layout_job.wrap.max_width = f32::INFINITY;
            }
            TextWrapMode::Wrap => {
                layout_job.wrap.max_width = available_width;
            }
            TextWrapMode::Truncate => {
                layout_job.wrap.max_width = available_width;
                layout_job.wrap.max_rows = 1;
                layout_job.wrap.break_anywhere = true;
            }
        }
        layout_job.halign = ui.layout().horizontal_placement();
        layout_job.justify = ui.layout().horizontal_justify();
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(layout_job));
        let (rect, mut response) = ui.allocate_exact_size(galley.size(), sense);
        response.set_intrinsic_size(galley.intrinsic_size());
        let galley_pos = match galley.job.halign {
            Align::LEFT => rect.left_top(),
            Align::Center => rect.center_top(),
            Align::RIGHT => rect.right_top(),
        };
        (galley_pos, galley, response)
    }
}

fn register_and_paint_run(
    ui: &Ui,
    galley_pos: Pos2,
    galley: Arc<Galley>,
    response: &Response,
    fallback_color: Color32,
    underline: Stroke,
    link_url: Option<String>,
    bg_pill: Option<(Rect, Color32, CornerRadius)>,
) {
    let char_len = galley.text().chars().count();
    let row_h = galley
        .rows
        .first()
        .map(|r| r.size.y)
        .unwrap_or_else(|| ui.text_style_height(&TextStyle::Body));
    let is_link = link_url.is_some();

    let hovered = response.hovered();
    // egui узнаёт о двойном клике только при отпускании кнопки, а выделение слова нужно
    // уже в момент второго нажатия, поэтому серию кликов считаем сами.
    let pressed_info = if response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
        ui.ctx().pointer_interact_pos()
    } else {
        None
    };
    let now = ui.input(|i| i.time);

    let (run_idx, sel, is_dragging) = with_state(ui.ctx(), |s| {
        let idx = s.runs.len();
        s.runs.push(TextRun {
            pos: galley_pos,
            rect: response.rect,
            galley: galley.clone(),
            block_id: s.block_seq,
            row_h,
        });
        if hovered {
            s.any_hovered = true;
        }
        if let Some(p) = pressed_info {
            let prev = s.last_press.filter(|(t, pos, _)| now - t <= MULTI_CLICK_SECS && pos.distance(p) <= MULTI_CLICK_DIST);
            let clicks = match prev {
                Some((_, _, n)) if n < 3 => n + 1,
                _ => 1,
            };
            s.last_press = Some((now, p, clicks));
            s.pressed_run = Some((idx, p, clicks));
        }
        let sel = match (s.anchor, s.head) {
            (Some(a), Some(b)) if a != b => Some(if a <= b { (a, b) } else { (b, a) }),
            _ => None,
        };
        (idx, sel, s.dragging)
    });

    if response.hovered() {
        if is_link && !is_dragging {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        } else {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
    }

    if ui.is_rect_visible(response.rect) {
        if let Some((pill_rect, pill_bg, pill_radius)) = bg_pill {
            ui.painter().rect_filled(pill_rect, pill_radius, pill_bg);
        }
        if let Some((s, e)) = run_selection_chars(sel, run_idx, char_len) {
            paint_selection_bg(ui, galley_pos, &galley, s, e);
        }
        ui.painter().add(
            egui::epaint::TextShape::new(galley_pos, galley, fallback_color)
                .with_underline(underline),
        );
    }
}

/// Обычный текст в чате (или fallback на `ui.label`, если сейчас не идёт проход ленты чата).
pub fn show_label(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
    let text = text.into();
    if !is_active(ui.ctx()) {
        return ui.label(text);
    }
    let sense = Sense::click_and_drag() - Sense::FOCUSABLE;
    let (galley_pos, galley, response) = layout_widget_text(ui, text, None, sense);
    let color = ui.style().visuals.text_color();
    register_and_paint_run(ui, galley_pos, galley, &response, color, Stroke::NONE, None, None);
    response
}

/// Многострочный переносимый текст (блоки кода, размышления, вывод мини-терминала).
pub fn show_wrapped_label(ui: &mut Ui, text: impl Into<WidgetText>) -> Response {
    let text = text.into();
    if !is_active(ui.ctx()) {
        return ui.add(egui::Label::new(text).wrap().selectable(true));
    }
    let sense = Sense::click_and_drag() - Sense::FOCUSABLE;
    let (galley_pos, galley, response) =
        layout_widget_text(ui, text, Some(TextWrapMode::Wrap), sense);
    let color = ui.style().visuals.text_color();
    register_and_paint_run(ui, galley_pos, galley, &response, color, Stroke::NONE, None, None);
    response
}

/// Ссылка внутри чата: клик без перетягивания открывает URL, перетягивание выделяет текст.
pub fn show_link(ui: &mut Ui, url: &str, parts: &[RichText]) -> Response {
    let mut job = egui::text::LayoutJob::default();
    let link_color = ui.visuals().hyperlink_color;
    for t in parts {
        let mut rt = t.clone();
        rt = rt.color(link_color);
        rt.append_to(
            &mut job,
            ui.style(),
            FontSelection::Default,
            ui.text_valign(),
        );
    }
    let sense = Sense::click_and_drag() - Sense::FOCUSABLE;
    let (galley_pos, galley, response) =
        layout_widget_text(ui, WidgetText::LayoutJob(Arc::new(job)), None, sense);
    let dragging = ui.ctx().data(|d| {
        d.get_temp::<ChatSelectState>(state_id())
            .is_some_and(|s| s.dragging)
    });
    let underline = if response.hovered() && !dragging {
        Stroke::new(1.0, link_color)
    } else {
        Stroke::NONE
    };
    register_and_paint_run(
        ui,
        galley_pos,
        galley,
        &response,
        link_color,
        underline,
        Some(url.to_string()),
        None,
    );
    if response.clicked() {
        let dragged_far = ui.input(|i| {
            i.pointer
                .press_origin()
                .zip(i.pointer.interact_pos())
                .is_some_and(|(a, b)| a.distance(b) > 4.0)
        });
        if !dragged_far {
            let modifiers = ui.input(|i| i.modifiers);
            ui.ctx().open_url(egui::OpenUrl {
                url: url.to_string(),
                new_tab: modifiers.any(),
            });
        }
    }
    if ui.style().url_in_tooltip && !dragging {
        response.clone().on_hover_text(url)
    } else {
        response
    }
}

/// Вычисляет визуальную базовую линию шрифта (нижняя граница заглавной буквы «H» в координатах строки).
fn font_baseline_y(ui: &Ui, font: &FontId) -> f32 {
    ui.fonts_mut(|f| {
        let g = f.layout_no_wrap("H".to_string(), font.clone(), Color32::WHITE);
        let b = g.mesh_bounds;
        if b.is_finite() && b.height() > 0.0 {
            b.max.y
        } else {
            f.row_height(font) * 0.78
        }
    })
}

/// Встроенный код (`` `scr` ``): выровнен ровно по базовой линии основного шрифта строки,
/// чтобы не съезжал вниз из-за увеличенного `lineGap` шрифта чата и `Align::BOTTOM`.
pub fn show_inline_code(ui: &mut Ui, code: &str, heading_level: Option<u8>, strong: bool) -> Response {
    let body_font = if let Some(level) = heading_level {
        let max_h = ui
            .style()
            .text_styles
            .get(&TextStyle::Heading)
            .map_or(22.0, |d| d.size);
        let min_h = ui
            .style()
            .text_styles
            .get(&TextStyle::Body)
            .map_or(15.0, |d| d.size);
        let diff = max_h - min_h;
        let size = match level {
            0 => max_h,
            1 => min_h + diff * 0.835,
            2 => min_h + diff * 0.668,
            3 => min_h + diff * 0.501,
            4 => min_h + diff * 0.334,
            _ => min_h + diff * 0.167,
        };
        let fam = TextStyle::Body.resolve(ui.style()).family;
        FontId::new(size, fam)
    } else {
        TextStyle::Body.resolve(ui.style())
    };
    let mut code_font = TextStyle::Monospace.resolve(ui.style());
    if heading_level.is_some() {
        code_font.size = (body_font.size * 0.88).max(code_font.size);
    }

    let body_row_h = ui.fonts_mut(|f| f.row_height(&body_font));
    let body_base = font_baseline_y(ui, &body_font);
    let code_base = font_baseline_y(ui, &code_font);
    let color = if strong {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let bg = ui.visuals().code.bg_color;
    let pad_x = 4.0;
    let avail_total = ui.available_width();
    let avail_line = ui.available_size_before_wrap().x;

    // Измеряем в одну строку: если помещается на текущей или следующей строке — рисуем компактной плашкой.
    let single_galley = ui.fonts_mut(|f| f.layout_no_wrap(code.to_string(), code_font.clone(), color));
    let chip_w = single_galley.size().x + pad_x * 2.0;

    let active = is_active(ui.ctx());
    let sense = if active {
        Sense::click_and_drag() - Sense::FOCUSABLE
    } else {
        Sense::hover()
    };

    if chip_w <= avail_total || !avail_total.is_finite() {
        // Если на хвосте текущей строки не влезает, переносим на следующую строку.
        if chip_w > avail_line && ui.cursor().min.x > ui.max_rect().left() + 1.0 {
            ui.end_row();
        }
        let slot_h = body_row_h.max(single_galley.size().y + 2.0);
        let (slot_rect, response) = ui.allocate_exact_size(vec2(chip_w, slot_h), sense);
        let y_shift = (body_base - code_base).clamp(0.0, (slot_h - single_galley.size().y).max(0.0));
        let text_pos = pos2(slot_rect.left() + pad_x, slot_rect.top() + y_shift);
        let pill_rect = Rect::from_min_max(
            pos2(slot_rect.left(), (text_pos.y - 1.5).max(slot_rect.top())),
            pos2(
                slot_rect.right(),
                (text_pos.y + single_galley.size().y + 1.5).min(slot_rect.bottom()),
            ),
        );
        if active {
            register_and_paint_run(
                ui,
                text_pos,
                single_galley,
                &response,
                color,
                Stroke::NONE,
                None,
                Some((pill_rect, bg, CornerRadius::same(4))),
            );
        } else if ui.is_rect_visible(slot_rect) {
            ui.painter().rect_filled(pill_rect, CornerRadius::same(4), bg);
            ui.painter()
                .add(egui::epaint::TextShape::new(text_pos, single_galley, color));
        }
        return response;
    }

    // Очень длинный встроенный код (шире всей колонки) — переносим по строкам.
    let mut rt = RichText::new(code)
        .font(code_font)
        .color(color)
        .background_color(bg);
    if strong {
        rt = rt.strong();
    }
    if active {
        show_label(ui, rt)
    } else {
        ui.label(rt)
    }
}

fn hit_test_in_run(run: &TextRun, pos: Pos2) -> usize {
    let local = pos - run.pos;
    run.galley.cursor_from_pos(local).index.into()
}

fn run_char_len(run: &TextRun) -> usize {
    run.galley.text().chars().count()
}

/// Найти ближайшую позицию курсора в ленте к произвольной точке экрана (включая поля и зазоры).
fn hit_test_nearest(runs: &[TextRun], pos: Pos2) -> Option<TextPos> {
    if runs.is_empty() {
        return None;
    }
    // 1. Прямое попадание в прямоугольник фрагмента.
    for (idx, r) in runs.iter().enumerate() {
        if r.rect.contains(pos) {
            return Some(TextPos {
                run: idx,
                char_idx: hit_test_in_run(r, pos),
            });
        }
    }
    // 2. Попадание по вертикали в полосу строки: выбираем ближайший фрагмент по X.
    let mut band: Vec<(usize, &TextRun)> = runs
        .iter()
        .enumerate()
        .filter(|(_, r)| pos.y >= r.rect.top() - 2.0 && pos.y <= r.rect.bottom() + 2.0)
        .collect();
    if !band.is_empty() {
        band.sort_by(|a, b| a.1.rect.left().total_cmp(&b.1.rect.left()));
        if pos.x <= band.first().unwrap().1.rect.left() {
            return Some(TextPos {
                run: band.first().unwrap().0,
                char_idx: 0,
            });
        }
        if pos.x >= band.last().unwrap().1.rect.right() {
            let (idx, r) = band.last().unwrap();
            return Some(TextPos {
                run: *idx,
                char_idx: run_char_len(r),
            });
        }
        let mut best = (band[0].0, f32::INFINITY);
        for (idx, r) in &band {
            let dx = if pos.x < r.rect.left() {
                r.rect.left() - pos.x
            } else if pos.x > r.rect.right() {
                pos.x - r.rect.right()
            } else {
                0.0
            };
            if dx < best.1 {
                best = (*idx, dx);
            }
        }
        let r = &runs[best.0];
        return Some(TextPos {
            run: best.0,
            char_idx: hit_test_in_run(r, pos),
        });
    }
    // 3. Выше первого или ниже последнего фрагмента.
    let first = &runs[0];
    if pos.y < first.rect.top() {
        return Some(TextPos { run: 0, char_idx: 0 });
    }
    let last_idx = runs.len() - 1;
    let last = &runs[last_idx];
    if pos.y > last.rect.bottom() {
        return Some(TextPos {
            run: last_idx,
            char_idx: run_char_len(last),
        });
    }
    // 4. Зазор между строками/абзацами: выбираем конец предыдущего фрагмента сверху
    //    или начало следующего снизу (что ближе по Y).
    let mut above: Option<(usize, f32)> = None;
    let mut below: Option<(usize, f32)> = None;
    for (idx, r) in runs.iter().enumerate() {
        if r.rect.bottom() <= pos.y {
            let dist = pos.y - r.rect.bottom();
            if above.is_none_or(|(_, d)| dist <= d) {
                above = Some((idx, dist));
            }
        } else if r.rect.top() >= pos.y {
            let dist = r.rect.top() - pos.y;
            if below.is_none_or(|(_, d)| dist < d) {
                below = Some((idx, dist));
            }
        }
    }
    match (above, below) {
        (Some((ai, ad)), Some((bi, bd))) => {
            if ad <= bd {
                Some(TextPos {
                    run: ai,
                    char_idx: run_char_len(&runs[ai]),
                })
            } else {
                Some(TextPos {
                    run: bi,
                    char_idx: 0,
                })
            }
        }
        (Some((ai, _)), None) => Some(TextPos {
            run: ai,
            char_idx: run_char_len(&runs[ai]),
        }),
        (None, Some((bi, _))) => Some(TextPos {
            run: bi,
            char_idx: 0,
        }),
        (None, None) => Some(TextPos { run: 0, char_idx: 0 }),
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_bounds(text: &str, char_idx: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let idx = char_idx.min(chars.len().saturating_sub(1));
    let want_word = is_word_char(chars[idx]);
    let mut start = idx;
    while start > 0 && is_word_char(chars[start - 1]) == want_word {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word_char(chars[end]) == want_word {
        end += 1;
    }
    (start, end)
}

fn block_bounds(runs: &[TextRun], block_id: u64) -> Option<(TextPos, TextPos)> {
    let first = runs.iter().position(|r| r.block_id == block_id)?;
    let last = runs.iter().rposition(|r| r.block_id == block_id)?;
    Some((
        TextPos {
            run: first,
            char_idx: 0,
        },
        TextPos {
            run: last,
            char_idx: run_char_len(&runs[last]),
        },
    ))
}

fn slice_chars(s: &str, start: usize, end: usize) -> String {
    if start >= end {
        return String::new();
    }
    s.chars().skip(start).take(end - start).collect()
}

fn extract_selected_text(runs: &[TextRun], a: TextPos, b: TextPos) -> String {
    if runs.is_empty() || a == b {
        return String::new();
    }
    let (start, end) = if a <= b { (a, b) } else { (b, a) };
    let last_valid = runs.len() - 1;
    let r0 = start.run.min(last_valid);
    let r1 = end.run.min(last_valid);
    let mut out = String::new();
    let mut prev_run: Option<&TextRun> = None;

    for idx in r0..=r1 {
        let run = &runs[idx];
        let text = run.galley.text();
        let len = text.chars().count();
        let c0 = if idx == r0 { start.char_idx.min(len) } else { 0 };
        let c1 = if idx == r1 { end.char_idx.min(len) } else { len };
        if c0 >= c1 {
            continue;
        }
        let piece = slice_chars(text, c0, c1);
        if piece.is_empty() {
            continue;
        }
        if let Some(prev) = prev_run {
            let new_block = run.block_id != prev.block_id;
            let below_prev = run.rect.top() >= prev.rect.bottom() - 2.0;
            if new_block {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                let gap = run.rect.top() - prev.rect.bottom();
                if gap > prev.row_h * 0.45 && !out.ends_with("\n\n") {
                    out.push('\n');
                }
            } else if below_prev {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
        }
        out.push_str(&piece);
        prev_run = Some(run);
    }
    out
}

/// Завершить кадр ленты чата: обновить выделение, выполнить автопрокрутку и обработать Ctrl+C.
/// Вызывать внутри замыкания `ScrollArea::show`, чтобы работал `ui.scroll_with_delta`.
pub fn end_frame(ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
    let primary_down = ui.input(|i| i.pointer.primary_down());
    let primary_released = ui.input(|i| i.pointer.primary_released());
    let shift = ui.input(|i| i.modifiers.shift);
    let esc = ui.input(|i| i.key_pressed(Key::Escape));
    let copy_event = ui.input(|i| {
        i.events.iter().any(|e| {
            matches!(e, Event::Copy)
                || matches!(
                    e,
                    Event::Key {
                        key,
                        physical_key,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.command
                        && !modifiers.alt
                        && !modifiers.shift
                        && (*key == Key::C || *physical_key == Some(Key::C))
                )
        })
    });
    let already_copied = ctx.output(|o| {
        o.commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(_)))
    });
    let pointer_pos = ui.input(|i| i.pointer.latest_pos());
    let press_origin = ui.input(|i| i.pointer.press_origin());
    let focused_id = ui.memory(|m| m.focused());
    let dragged_id = ctx.dragged_id();
    let top_layer = pointer_pos.and_then(|p| ctx.layer_id_at(p));

    let mut scroll_delta_y = 0.0_f32;
    let mut need_repaint = false;
    let mut surrender_focus = false;
    let mut set_text_cursor = false;
    let mut copy_text: Option<String> = None;

    with_state(&ctx, |s| {
        s.active = false;

        // Подравниваем границы выделения, если список фрагментов изменился.
        if s.runs.is_empty() {
            s.anchor = None;
            s.head = None;
            s.dragging = false;
            return;
        }
        let max_run = s.runs.len() - 1;
        if let Some(a) = &mut s.anchor {
            if a.run > max_run {
                a.run = max_run;
                a.char_idx = run_char_len(&s.runs[max_run]);
            } else {
                a.char_idx = a.char_idx.min(run_char_len(&s.runs[a.run]));
            }
        }
        if let Some(h) = &mut s.head {
            if h.run > max_run {
                h.run = max_run;
                h.char_idx = run_char_len(&s.runs[max_run]);
            } else {
                h.char_idx = h.char_idx.min(run_char_len(&s.runs[h.run]));
            }
        }

        if esc {
            s.anchor = None;
            s.head = None;
            s.dragging = false;
            need_repaint = true;
        }

        // Начало выделения кликом по тексту.
        if let Some((run_idx, pos, clicks)) = s.pressed_run.take() {
            surrender_focus = true;
            let run = &s.runs[run_idx];
            let char_idx = hit_test_in_run(run, pos);
            let clicked = TextPos { run: run_idx, char_idx };
            s.press_origin = Some(pos);
            s.dragging = true;
            if clicks >= 3 {
                if let Some((b0, b1)) = block_bounds(&s.runs, run.block_id) {
                    s.anchor = Some(b0);
                    s.head = Some(b1);
                    s.drag_mode = DragMode::Block(run.block_id);
                }
            } else if clicks == 2 {
                let (w0, w1) = word_bounds(run.galley.text(), char_idx);
                let p0 = TextPos { run: run_idx, char_idx: w0 };
                let p1 = TextPos { run: run_idx, char_idx: w1 };
                s.anchor = Some(p0);
                s.head = Some(p1);
                s.drag_mode = DragMode::Word(p0, p1);
            } else if shift && s.anchor.is_some() {
                s.head = Some(clicked);
                s.drag_mode = DragMode::Char;
            } else {
                s.anchor = Some(clicked);
                s.head = Some(clicked);
                s.drag_mode = DragMode::Char;
            }
            need_repaint = true;
        } else if primary_pressed {
            let in_chat_layer = top_layer == Some(s.layer_id);
            let in_viewport = pointer_pos.is_some_and(|p| s.viewport.contains(p));
            if in_chat_layer && in_viewport {
                // Кликнули в пустое место чата (между абзацами или на поля):
                // запоминаем точку, чтобы при перетягивании начать выделение, а одиночный клик снимает выделение.
                s.press_origin = pointer_pos;
                if !shift && s.anchor.is_some() {
                    s.anchor = None;
                    s.head = None;
                    need_repaint = true;
                }
            } else if top_layer.is_some_and(|l| l.order == egui::Order::Background || l.order == egui::Order::Middle) {
                // Клик в другой панели (сайдбар, поле ввода, шапка) — снимаем выделение.
                s.anchor = None;
                s.head = None;
                s.dragging = false;
                s.press_origin = None;
            }
        }

        // Начало перетягивания с пустого места между абзацами (если никакой виджет не захватил drag).
        if !s.dragging
            && primary_down
            && dragged_id.is_none()
            && let (Some(origin), Some(cur)) = (s.press_origin.or(press_origin), pointer_pos)
            && s.viewport.contains(origin)
            && origin.distance(cur) > 4.0
            && top_layer == Some(s.layer_id)
        {
            if let Some(a) = hit_test_nearest(&s.runs, origin) {
                s.anchor = Some(a);
                s.head = hit_test_nearest(&s.runs, cur).or(Some(a));
                s.dragging = true;
                s.drag_mode = DragMode::Char;
                surrender_focus = true;
                need_repaint = true;
            }
        }

        // Продолжение перетягивания (работает даже когда курсор вышел за пределы текста или экрана,
        // а также если движение и отпускание кнопки пришли в одном кадре).
        if s.dragging && (primary_down || primary_released) {
            if let Some(pos) = pointer_pos {
                if let Some(cur) = hit_test_nearest(&s.runs, pos) {
                    let prev_head = s.head;
                    let prev_anchor = s.anchor;
                    match s.drag_mode {
                        DragMode::Char => {
                            s.head = Some(cur);
                        }
                        DragMode::Word(w0, w1) => {
                            let (cw0, cw1) =
                                word_bounds(s.runs[cur.run].galley.text(), cur.char_idx);
                            let c0 = TextPos { run: cur.run, char_idx: cw0 };
                            let c1 = TextPos { run: cur.run, char_idx: cw1 };
                            if cur >= w0 {
                                s.anchor = Some(w0);
                                s.head = Some(c1.max(w1));
                            } else {
                                s.anchor = Some(w1);
                                s.head = Some(c0);
                            }
                        }
                        DragMode::Block(orig_block) => {
                            if let (Some((o0, o1)), Some((c0, c1))) = (
                                block_bounds(&s.runs, orig_block),
                                block_bounds(&s.runs, s.runs[cur.run].block_id),
                            ) {
                                if cur >= o0 {
                                    s.anchor = Some(o0);
                                    s.head = Some(c1.max(o1));
                                } else {
                                    s.anchor = Some(o1);
                                    s.head = Some(c0);
                                }
                            }
                        }
                    }
                    if s.head != prev_head || s.anchor != prev_anchor {
                        need_repaint = true;
                    }
                }
                // Автопрокрутка, когда тянем выделение к верхнему или нижнему краю чата.
                let edge = 42.0_f32;
                let max_speed = 24.0_f32;
                if pos.y < s.viewport.top() + edge {
                    let k = ((s.viewport.top() + edge - pos.y) / edge).clamp(0.15, 2.5);
                    scroll_delta_y = max_speed * k;
                } else if pos.y > s.viewport.bottom() - edge {
                    let k = ((pos.y - (s.viewport.bottom() - edge)) / edge).clamp(0.15, 2.5);
                    scroll_delta_y = -max_speed * k;
                }
            }
            set_text_cursor = true;
        }

        if primary_released {
            s.dragging = false;
            s.press_origin = None;
            if s.anchor == s.head {
                s.anchor = None;
                s.head = None;
            }
        }

        // Ctrl+C копирует выделенный текст чата, если никакой TextEdit уже не скопировал своё выделение в этом кадре.
        if copy_event
            && !already_copied
            && let (Some(a), Some(b)) = (s.anchor, s.head)
            && a != b
        {
            let txt = extract_selected_text(&s.runs, a, b);
            if !txt.is_empty() {
                copy_text = Some(txt);
                s.just_copied = true;
            }
        }
    });

    if set_text_cursor {
        ctx.set_cursor_icon(CursorIcon::Text);
    }
    if surrender_focus {
        if let Some(fid) = focused_id {
            ui.memory_mut(|m| m.surrender_focus(fid));
        }
    }
    if scroll_delta_y.abs() > 0.01 {
        ui.scroll_with_delta(vec2(0.0, scroll_delta_y));
        ctx.request_repaint();
    } else if need_repaint {
        ctx.request_repaint();
    }
    if let Some(txt) = copy_text {
        ctx.copy_text(txt);
    }
}

/// Получить текущий выделенный текст (например, для контекстного меню «Копировать»).
pub fn selected_text(ctx: &Context) -> Option<String> {
    ctx.data(|d| {
        let s = d.get_temp::<ChatSelectState>(state_id())?;
        let (a, b) = (s.anchor?, s.head?);
        if a == b {
            return None;
        }
        let txt = extract_selected_text(&s.runs, a, b);
        (!txt.is_empty()).then_some(txt)
    })
}

/// Выделение для плавающей панели над текстом: сам текст, строки начала и конца
/// (в экранных координатах, с учётом прокрутки) и идёт ли ещё перетягивание.
pub struct SelectionInfo {
    pub text: String,
    pub first: Rect,
    pub last: Rect,
    pub dragging: bool,
}

pub fn selection_info(ctx: &Context) -> Option<SelectionInfo> {
    with_state(ctx, |s| {
        let (a, b) = (s.anchor?, s.head?);
        if a == b {
            return None;
        }
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let text = extract_selected_text(&s.runs, lo, hi);
        if text.is_empty() {
            return None;
        }
        let at = |p: TextPos| -> Option<Rect> {
            let run = s.runs.get(p.run)?;
            let r = run.galley.pos_from_cursor(egui::text::CCursor::new(p.char_idx));
            Some(r.translate(run.pos.to_vec2()))
        };
        Some(SelectionInfo { text, first: at(lo)?, last: at(hi)?, dragging: s.dragging })
    })
}
