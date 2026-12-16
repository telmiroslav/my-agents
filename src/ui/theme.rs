//! Тёмная тема в духе приложения Claude: тёплые серые тона, оранжевый акцент,
//! шрифт Adwaita Sans (на основе Inter) и JetBrains Mono для кода и значков.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Visuals};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x26, 0x26, 0x24);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x1f, 0x1e, 0x1d);
pub const CARD: Color32 = Color32::from_rgb(0x30, 0x30, 0x2e);
pub const CARD_HI: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x37);
pub const INPUT: Color32 = Color32::from_rgb(0x30, 0x30, 0x2d);
pub const BORDER: Color32 = Color32::from_rgb(0x3e, 0x3d, 0x39);
pub const BORDER_HI: Color32 = Color32::from_rgb(0x5e, 0x5d, 0x57);
pub const TEXT: Color32 = Color32::from_rgb(0xf0, 0xee, 0xe7);
pub const TEXT2: Color32 = Color32::from_rgb(0xb5, 0xb2, 0xa8);
pub const FAINT: Color32 = Color32::from_rgb(0x7d, 0x7a, 0x72);
/// Нейтральный акцент (светло-серебристый) и тёмный текст поверх него.
pub const ACCENT: Color32 = Color32::from_rgb(0xdc, 0xdb, 0xd6);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x18, 0x18, 0x17);
pub const OK: Color32 = Color32::from_rgb(0x6c, 0xc4, 0x8c);
pub const WARN: Color32 = Color32::from_rgb(0xe3, 0xb3, 0x4f);
pub const BAD: Color32 = Color32::from_rgb(0xe0, 0x6c, 0x5f);

/// Значки из Nerd Font (JetBrains Mono NF).
pub mod icon {
    pub const FOLDER: &str = "\u{f07b}";
    pub const FOLDER_OPEN: &str = "\u{f07c}";
    pub const CHAT: &str = "\u{f075}";
    pub const PLUS: &str = "\u{f067}";
    pub const REFRESH: &str = "\u{f021}";
    pub const SEND: &str = "\u{f062}";
    pub const PLAY: &str = "\u{f04b}";
    pub const PAUSE: &str = "\u{f04c}";
    pub const STOP: &str = "\u{f04d}";
    pub const VOLUME: &str = "\u{f028}";
    pub const VOLUME_OFF: &str = "\u{f026}";
    pub const VIDEO: &str = "\u{f03d}";
    pub const AUDIO: &str = "\u{f001}";
    pub const LOCK: &str = "\u{f023}";
    pub const RIGHT: &str = "\u{f054}";
    pub const DOWN: &str = "\u{f078}";
    pub const CHECK: &str = "\u{f00c}";
    pub const CROSS: &str = "\u{f00d}";
    pub const TERMINAL: &str = "\u{f120}";
    pub const EDIT: &str = "\u{f044}";
    pub const SEARCH: &str = "\u{f422}";
    pub const GLOBE: &str = "\u{f0ac}";
    pub const TOOL: &str = "\u{f0ad}";
    pub const BULB: &str = "\u{f0eb}";
    pub const GAUGE: &str = "\u{f0e4}";
    pub const SIGNIN: &str = "\u{f090}";
    pub const TRASH: &str = "\u{f1f8}";
    pub const PENCIL: &str = "\u{f040}";
    pub const SWAP: &str = "\u{f0ec}";
    pub const SHIELD: &str = "\u{f132}";
    pub const WARN: &str = "\u{f071}";
    pub const LINK: &str = "\u{f0c1}";
    pub const FILE: &str = "\u{f15b}";
    pub const LAYERS: &str = "\u{f0e8}";
    pub const UP: &str = "\u{f077}";
    pub const DOWNLOAD: &str = "\u{f019}";
    pub const LIST: &str = "\u{f03a}";
    pub const DOTS: &str = "\u{f141}";
    pub const PIN: &str = "\u{f08d}";
    pub const CLIP: &str = "\u{f0c6}";
    pub const IMAGE: &str = "\u{f03e}";
    pub const INBOX: &str = "\u{f01c}";
    pub const BOLT: &str = "\u{f0e7}";
    pub const MIC: &str = "\u{f130}";
    pub const QUESTION: &str = "\u{f128}";
    pub const DONE: &str = "\u{f058}";
    pub const TODO: &str = "\u{f10c}";
    pub const DOING: &str = "\u{f192}";
    pub const COPY: &str = "\u{f0c5}";
    pub const UNDO: &str = "\u{f0e2}";
    pub const GEAR: &str = "\u{f013}";
    pub const BACK: &str = "\u{f060}";
    pub const PLUG: &str = "\u{f1e6}";
    pub const USER: &str = "\u{f007}";
    pub const INFO: &str = "\u{f129}";
    pub const PUZZLE: &str = "\u{f12e}";
    pub const EYE: &str = "\u{f06e}";
    pub const HOME: &str = "\u{f015}";
    pub const EXTERNAL: &str = "\u{f08e}";
    pub const COLUMNS: &str = "\u{f0db}";
    pub const EXPAND: &str = "\u{f065}";
    pub const COMPRESS: &str = "\u{f066}";
    pub const MINUS: &str = "\u{f068}";
    pub const FILE_TEXT: &str = "\u{f15c}";
    pub const FILE_CODE: &str = "\u{f1c9}";
    pub const FILE_PDF: &str = "\u{f1c1}";
    pub const FILE_EXCEL: &str = "\u{f1c3}";
    pub const FILE_WORD: &str = "\u{f1c2}";
    pub const MOBILE: &str = "\u{f10b}";
    pub const BELL: &str = "\u{f0f3}";
    pub const QRCODE: &str = "\u{f029}";
}

pub fn install(ctx: &egui::Context) {
    install_fonts(ctx);
    load_logos(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let mut v = Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = Color32::from_rgb(0x1c, 0x1c, 0x1b);
        v.faint_bg_color = CARD;
        v.override_text_color = Some(TEXT);
        v.hyperlink_color = Color32::from_rgb(0x8a, 0xb4, 0xf8);
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(0xc8, 0xc7, 0xc0, 70);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::same(14);
        // Рука над всем, на что можно нажать.
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(110) };
        v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(100) };
        let r = CornerRadius::same(8);
        v.widgets.noninteractive.bg_fill = CARD;
        v.widgets.noninteractive.weak_bg_fill = CARD;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT2);
        v.widgets.noninteractive.corner_radius = r;
        v.widgets.inactive.bg_fill = CARD;
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.inactive.corner_radius = r;
        v.widgets.hovered.bg_fill = CARD_HI;
        v.widgets.hovered.weak_bg_fill = CARD_HI;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.corner_radius = r;
        v.widgets.active.bg_fill = Color32::from_rgb(0x45, 0x44, 0x40);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(0x45, 0x44, 0x40);
        v.widgets.active.bg_stroke = Stroke::new(1.0, BORDER_HI);
        v.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.active.corner_radius = r;
        v.widgets.open = v.widgets.active;
        s.visuals = v;

        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.menu_margin = Margin::same(8);
        s.spacing.window_margin = Margin::same(16);
        s.spacing.interact_size.y = 26.0;
        s.spacing.scroll.bar_width = 6.0;
        s.spacing.scroll.floating = true;
        s.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(15.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
        ]
        .into();
    });
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let read = |paths: &[&str]| paths.iter().find_map(|p| std::fs::read(p).ok());
    let sans = read(&["/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf", "/usr/share/fonts/inter/Inter-Regular.ttf", "/usr/share/fonts/noto/NotoSans-Regular.ttf"]);
    let mono = read(&["/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf", "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf", "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf"]);
    let icons = read(&["/usr/share/fonts/TTF/JetBrainsMonoNerdFontPropo-Regular.ttf", "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf"]);
    if let Some(b) = sans {
        let chat_b = with_extra_line_gap(&b, 0.36);
        fonts.font_data.insert("sans".into(), Arc::new(FontData::from_owned(b)));
        fonts.font_data.insert("chat_sans".into(), Arc::new(FontData::from_owned(chat_b)));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "sans".into());
    }
    if let Some(b) = mono {
        fonts.font_data.insert("mono".into(), Arc::new(FontData::from_owned(b)));
        fonts.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, "mono".into());
    }
    if let Some(b) = icons {
        fonts.font_data.insert("icons".into(), Arc::new(FontData::from_owned(b).tweak(egui::FontTweak { y_offset_factor: 0.05, ..Default::default() })));
        let prop = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
        let at = if prop.first().is_some_and(|n| n == "sans") { 1 } else { 0 };
        prop.insert(at, "icons".into());
        fonts.families.get_mut(&FontFamily::Monospace).unwrap().push("icons".into());
    }
    // Запасные шрифты, чтобы не было квадратиков: значки, символы, иероглифы,
    // кириллица/латиница с расширениями. Берём всё, что есть в системе.
    let fallbacks: [(&str, &[&str]); 5] = [
        ("symbols", &["/usr/share/fonts/TTF/SymbolsNerdFont-Regular.ttf"]),
        ("dejavu", &["/usr/share/fonts/TTF/DejaVuSans.ttf", "/usr/share/fonts/dejavu/DejaVuSans.ttf"]),
        ("noto", &["/usr/share/fonts/noto/NotoSans-Regular.ttf"]),
        ("noto-symbols", &["/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf", "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf"]),
        ("cjk", &[
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
            "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
            "/usr/share/fonts/adobe-source-han-sans/SourceHanSansCN-Regular.otf",
        ]),
    ];
    for (name, paths) in fallbacks {
        if let Some(b) = read(paths) {
            fonts.font_data.insert(name.into(), Arc::new(FontData::from_owned(b)));
            fonts.families.get_mut(&FontFamily::Proportional).unwrap().push(name.into());
            fonts.families.get_mut(&FontFamily::Monospace).unwrap().push(name.into());
        }
    }
    // Отдельное семейство для текста ответов агента: тот же шрифт, но с увеличенным
    // межстрочным интервалом (lineGap в метриках TTF), чтобы списки и абзацы читались свободнее.
    let mut chat_fam = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if fonts.font_data.contains_key("chat_sans") {
        if let Some(first) = chat_fam.first_mut() {
            if first == "sans" {
                *first = "chat_sans".into();
            } else {
                chat_fam.insert(0, "chat_sans".into());
            }
        } else {
            chat_fam.push("chat_sans".into());
        }
    }
    fonts.families.insert(FontFamily::Name("chat".into()), chat_fam);
    ctx.set_fonts(fonts);
}

/// Семейство шрифта для ответов агента с увеличенным межстрочным интервалом.
pub fn chat_font_family() -> FontFamily {
    FontFamily::Name("chat".into())
}

/// Увеличивает `lineGap` (`hhea` и `OS/2.sTypoLineGap`) в копии TTF/OTF на `extra_em_ratio * unitsPerEm`.
/// Если шрифт не распознаётся как одиночный SFNT (например, TTC), возвращает копию без изменений.
fn with_extra_line_gap(ttf: &[u8], extra_em_ratio: f32) -> Vec<u8> {
    let mut buf = ttf.to_vec();
    if buf.len() < 12 {
        return buf;
    }
    let sfnt = &buf[0..4];
    if sfnt != [0x00, 0x01, 0x00, 0x00] && sfnt != b"OTTO" && sfnt != b"true" {
        return buf;
    }
    let num_tables = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    if buf.len() < 12 + num_tables * 16 {
        return buf;
    }
    let find_table = |data: &[u8], tag: &[u8; 4]| -> Option<(usize, usize, usize)> {
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if &data[rec..rec + 4] == tag {
                let off = u32::from_be_bytes(data[rec + 8..rec + 12].try_into().ok()?) as usize;
                let len = u32::from_be_bytes(data[rec + 12..rec + 16].try_into().ok()?) as usize;
                if off.checked_add(len).is_some_and(|e| e <= data.len()) {
                    return Some((rec, off, len));
                }
            }
        }
        None
    };
    let Some((_, head_off, head_len)) = find_table(&buf, b"head") else { return buf };
    if head_len < 20 {
        return buf;
    }
    let units_per_em = u16::from_be_bytes([buf[head_off + 18], buf[head_off + 19]]);
    if units_per_em == 0 {
        return buf;
    }
    let delta = (units_per_em as f32 * extra_em_ratio).round().clamp(0.0, i16::MAX as f32) as i16;
    let update_checksum = |data: &mut [u8], rec: usize, off: usize, len: usize| {
        let mut sum = 0u32;
        let mut p = off;
        let end = off + len;
        while p < end {
            let b0 = data.get(p).copied().unwrap_or(0);
            let b1 = if p + 1 < end { data[p + 1] } else { 0 };
            let b2 = if p + 2 < end { data[p + 2] } else { 0 };
            let b3 = if p + 3 < end { data[p + 3] } else { 0 };
            sum = sum.wrapping_add(u32::from_be_bytes([b0, b1, b2, b3]));
            p += 4;
        }
        data[rec + 4..rec + 8].copy_from_slice(&sum.to_be_bytes());
    };
    if let Some((rec, off, len)) = find_table(&buf, b"hhea") {
        if len >= 10 {
            let cur = i16::from_be_bytes([buf[off + 8], buf[off + 9]]);
            let next = cur.saturating_add(delta);
            buf[off + 8..off + 10].copy_from_slice(&next.to_be_bytes());
            update_checksum(&mut buf, rec, off, len);
        }
    }
    if let Some((rec, off, len)) = find_table(&buf, b"OS/2") {
        if len >= 74 {
            let cur = i16::from_be_bytes([buf[off + 72], buf[off + 73]]);
            let next = cur.saturating_add(delta);
            buf[off + 72..off + 74].copy_from_slice(&next.to_be_bytes());
            update_checksum(&mut buf, rec, off, len);
        }
    }
    buf
}

/// Цвет полоски лимита по заполненности.
pub fn level_color(pct: f32) -> Color32 {
    if pct >= 90.0 {
        BAD
    } else if pct >= 70.0 {
        WARN
    } else {
        OK
    }
}

static LOGOS: std::sync::OnceLock<std::collections::HashMap<crate::config::Provider, egui::TextureHandle>> = std::sync::OnceLock::new();
static APP_LOGO: std::sync::OnceLock<egui::TextureHandle> = std::sync::OnceLock::new();

/// Логотип приложения (assets/my-agents.svg, заранее показанный в PNG).
pub const APP_LOGO_PNG: &[u8] = include_bytes!("../../assets/my-agents.png");

/// Логотип приложения нужного размера.
pub fn app_logo(ui: &mut egui::Ui, size: f32) -> egui::Response {
    match APP_LOGO.get() {
        Some(t) => ui.add(egui::Image::from_texture(t).fit_to_exact_size(egui::vec2(size, size))),
        None => ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover()).1,
    }
}

/// Настоящие значки приложений: Claude, Codex, Antigravity (из их установщиков).
fn load_logos(ctx: &egui::Context) {
    use crate::config::Provider;
    let files: [(Provider, &[u8]); 3] = [
        (Provider::Claude, include_bytes!("../../assets/icons/claude.png")),
        (Provider::Codex, include_bytes!("../../assets/icons/codex.png")),
        (Provider::Gemini, include_bytes!("../../assets/icons/agy.png")),
    ];
    let mut map = std::collections::HashMap::new();
    for (p, bytes) in files {
        if let Ok(img) = image::load_from_memory_with_format(bytes, image::ImageFormat::Png) {
            let rgba = img.to_rgba8();
            let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            map.insert(p, ctx.load_texture(format!("logo-{p:?}"), ci, egui::TextureOptions::LINEAR));
        }
    }
    let _ = LOGOS.set(map);
    if let Ok(img) = image::load_from_memory_with_format(APP_LOGO_PNG, image::ImageFormat::Png) {
        let rgba = img.to_rgba8();
        let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
        let _ = APP_LOGO.set(ctx.load_texture("app-logo", ci, egui::TextureOptions::LINEAR));
    }
}

/// Значок провайдера (настоящий логотип; если не загрузился — кружок с буквой).
pub fn provider_badge(ui: &mut egui::Ui, p: crate::config::Provider, size: f32) -> egui::Response {
    if let Some(t) = LOGOS.get().and_then(|m| m.get(&p)) {
        return ui.add(egui::Image::from_texture(t).fit_to_exact_size(egui::vec2(size, size)).corner_radius((size * 0.22) as u8));
    }
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), size / 2.0, p.color().gamma_multiply(0.9));
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, p.glyph(), FontId::proportional(size * 0.55), Color32::WHITE);
    resp
}



/// Значок провайдера в заданном прямоугольнике (без выделения места в раскладке).
pub fn paint_badge(ui: &egui::Ui, rect: egui::Rect, p: crate::config::Provider) {
    paint_badge_alpha(ui, rect, p, 1.0);
}

pub fn paint_badge_alpha(ui: &egui::Ui, rect: egui::Rect, p: crate::config::Provider, alpha: f32) {
    let tint = Color32::WHITE.gamma_multiply(alpha);
    if let Some(t) = LOGOS.get().and_then(|m| m.get(&p)) {
        egui::Image::from_texture(t).corner_radius((rect.width() * 0.22) as u8).tint(tint).paint_at(ui, rect);
        return;
    }
    ui.painter().circle_filled(rect.center(), rect.width() / 2.0, p.color().gamma_multiply(0.9 * alpha));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, p.glyph(), FontId::proportional(rect.width() * 0.55), tint);
}

/// Полоса заполнения со скруглением.
pub fn bar(ui: &mut egui::Ui, frac: f32, color: Color32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, Color32::from_rgb(0x45, 0x44, 0x40));
    let mut fill = rect;
    fill.set_width((rect.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 6.0 } else { 0.0 }));
    p.rect_filled(fill, 3.0, color);
}

/// Тонкая полоса для подробностей по аккаунтам.
pub fn thin_bar(ui: &mut egui::Ui, frac: f32, color: Color32) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 3.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 1.5, Color32::from_rgb(0x45, 0x44, 0x40));
    let mut fill = rect;
    fill.set_width(rect.width() * frac.clamp(0.0, 1.0));
    p.rect_filled(fill, 1.5, color);
}
