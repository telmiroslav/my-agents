//! Минимальная локализация интерфейса: русский (по умолчанию) и английский.
//! Язык хранится в глобальной переменной, поэтому `t("Привет", "Hello")`
//! можно вызывать откуда угодно во время отрисовки.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }

    pub fn from_code(s: &str) -> Lang {
        if s.trim().eq_ignore_ascii_case("en") {
            Lang::En
        } else {
            Lang::Ru
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);
static REPLY: AtomicU8 = AtomicU8::new(0);

pub fn set_lang(l: Lang) {
    LANG.store(if l == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::Ru
    }
}

/// Строка на текущем языке интерфейса.
pub fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if lang() == Lang::En {
        en
    } else {
        ru
    }
}

/// Язык ответов агентов: пусто — не указывать, «ru», «en».
pub fn set_reply_lang(code: &str) {
    REPLY.store(
        match code.trim() {
            "ru" => 1,
            "en" => 2,
            _ => 0,
        },
        Ordering::Relaxed,
    );
}

/// Добавка к системным инструкциям агента про язык ответов.
pub fn reply_directive() -> Option<&'static str> {
    match REPLY.load(Ordering::Relaxed) {
        1 => Some("Always write your replies to the user in Russian (Русский), even if the question or the files are in another language, unless the user explicitly asks for a different language. Keep code, identifiers, commands and file paths unchanged."),
        2 => Some("Always write your replies to the user in English, even if the question or the files are in another language, unless the user explicitly asks for a different language. Keep code, identifiers, commands and file paths unchanged."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_switch_and_reply_directive() {
        set_lang(Lang::from_code("en"));
        assert_eq!(t("Настройки", "Settings"), "Settings");
        set_lang(Lang::from_code("что-угодно"));
        assert_eq!(t("Настройки", "Settings"), "Настройки");
        assert_eq!(Lang::En.code(), "en");
        set_reply_lang("");
        assert!(reply_directive().is_none());
        set_reply_lang("ru");
        assert!(reply_directive().unwrap().contains("Russian"));
        set_reply_lang("en");
        assert!(reply_directive().unwrap().contains("English"));
        assert!(crate::proto::system_prompt().ends_with(reply_directive().unwrap()));
        set_reply_lang("");
        assert_eq!(crate::proto::system_prompt(), crate::proto::SHOW_FILES_PROMPT);
    }
}
