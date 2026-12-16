//! Чаты оболочки. Переписку хранит сама оболочка, поэтому чат непрерывный,
//! даже когда посреди него меняются аккаунт, агент или модель.
//!
//! ```text
//! <папка>/.my-agents/<id>/session.json  переписка, сегменты по аккаунтам, выбранная модель
//! <папка>/.my-agents/<id>/history.md    история для агента, который подключается посреди чата
//! ```

use crate::config::Provider;
use crate::proto::{Mode, PlanItem, PlanStatus};
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const DIR: &str = ".my-agents";
pub const NEW_TITLE: &str = "Новый чат";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolStatus {
    Running,
    Ok,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Part {
    Text { key: String, text: String },
    Thinking { text: String },
    /// План или список дел агента (TodoWrite, turn/plan/updated, plan).
    Plan { items: Vec<PlanItem> },
    /// Вопрос агента с выбором, на который уже ответили: остаётся в чате приглушённой карточкой. Пустой ответ — ответили в чате.
    Asked { question: String, answer: String },
    Tool {
        id: String,
        title: String,
        detail: String,
        status: ToolStatus,
        output: String,
        /// Файлы действия: что агент прислал или открыл (картинки показываем).
        #[serde(default)]
        files: Vec<String>,
    },
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Msg {
    User {
        text: String,
        /// Приложенные файлы (копии в папке чата).
        #[serde(default)]
        files: Vec<String>,
        at: DateTime<Utc>,
        /// Идентификатор сообщения в Claude Code: к нему можно откатить файлы.
        #[serde(default)]
        uuid: Option<String>,
        /// Отправлено на лету во время работы агента (steer).
        #[serde(default, skip_serializing_if = "is_false")]
        steered: bool,
    },
    Assistant {
        account: String,
        provider: Provider,
        /// Человеческое имя модели в момент ответа.
        model: String,
        effort: Option<String>,
        parts: Vec<Part>,
        at: DateTime<Utc>,
        done: bool,
        error: Option<String>,
    },
    /// Смена аккаунта, агента или модели посреди чата.
    Switch {
        from: String,
        to: String,
        handoff: bool,
        at: DateTime<Utc>,
    },
    Notice {
        text: String,
        at: DateTime<Utc>,
    },
}

/// Результат выполнения команды из блока кода в встроенном мини-терминале.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CmdLog {
    pub command: String,
    pub output: String,
    pub exit_code: i32,
}

/// Отрезок чата, который вёл один аккаунт; native_id — id разговора в его CLI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    pub account: String,
    pub provider: Provider,
    pub native_id: Option<String>,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    /// Название уже сгенерировано агентом по смыслу (как в Claude).
    #[serde(default)]
    pub title_auto: bool,
    /// Пользователь переименовал чат вручную — автогенерация не перетирает.
    #[serde(default)]
    pub title_manual: bool,
    pub folder: PathBuf,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Аккаунт, который ведёт чат сейчас (выбирается из пула провайдера).
    pub account: String,
    /// Провайдер чата; аккаунт внутри него меняется сам при нехватке лимитов.
    #[serde(default)]
    pub provider: Option<Provider>,
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub messages: Vec<Msg>,
    /// Следующее сообщение уйдёт новому агенту вместе с историей.
    #[serde(default)]
    pub handoff_pending: bool,
    /// id разговора Claude Code, из которого импортирован чат.
    #[serde(default)]
    pub imported_from: Option<String>,
    /// Последняя известная заполненность контекста (занято, размер окна; 0 — неизвестен).
    #[serde(default)]
    pub context: Option<(u64, u64)>,
    /// Claude Code: Ultracode включён.
    #[serde(default)]
    pub ultracode: bool,
    /// Codex: быстрый режим.
    #[serde(default)]
    pub fast: bool,
    /// Результаты запусков команд из блоков кода (ключ `"{mi}:{pi}:{si}:{ci}"`).
    #[serde(default)]
    pub cmd_runs: HashMap<String, CmdLog>,
}

#[derive(Debug, Clone)]
pub struct Meta {
    pub id: String,
    pub title: String,
    pub updated_at: DateTime<Utc>,
    pub provider: Option<Provider>,
}

impl Msg {
    /// Время сообщения (у ответа агента — когда он закончился).
    pub fn at(&self) -> DateTime<Utc> {
        match self {
            Msg::User { at, .. } | Msg::Assistant { at, .. } | Msg::Switch { at, .. } | Msg::Notice { at, .. } => *at,
        }
    }
}

/// Подпись дня для разделителя в чате: «Сегодня», «Вчера», «12 декабря», «12 декабря 2025».
pub fn day_label(day: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    day_label_in(crate::i18n::lang(), day, today)
}

fn day_label_in(lang: crate::i18n::Lang, day: chrono::NaiveDate, today: chrono::NaiveDate) -> String {
    use crate::i18n::Lang;
    use chrono::Datelike;
    let en_ui = lang == Lang::En;
    match (today - day).num_days() {
        0 => return if en_ui { "Today" } else { "Сегодня" }.to_string(),
        1 => return if en_ui { "Yesterday" } else { "Вчера" }.to_string(),
        _ => {}
    }
    let ru = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
    let en = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let m = day.month0() as usize;
    let year = if day.year() == today.year() { String::new() } else { format!(" {}", day.year()) };
    if en_ui {
        let y = if year.is_empty() { year } else { format!(",{year}") };
        format!("{} {}{y}", en[m], day.day())
    } else {
        format!("{} {}{year}", day.day(), ru[m])
    }
}

/// Полная дата и время для подсказки над временем сообщения.
pub fn fmt_full(t: &DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%d.%m.%Y %H:%M:%S").to_string()
}

pub fn fmt_time(t: &DateTime<Utc>) -> String {
    let l = t.with_timezone(&Local);
    if l.date_naive() == Local::now().date_naive() {
        l.format("%H:%M").to_string()
    } else {
        l.format("%d.%m %H:%M").to_string()
    }
}

fn base(folder: &Path) -> PathBuf {
    folder.join(DIR)
}

/// Похоже ли сообщение об ошибке на исчерпанный лимит.
pub fn is_limit_error(e: &str) -> bool {
    let e = e.to_lowercase();
    let strong = [
        "usage limit",
        "rate limit",
        "rate_limit",
        "resource_exhausted",
        "too many requests",
        "out of credits",
        "usagelimitexceeded",
        "quota exceeded",
        "insufficient_quota",
    ];
    let limitish = e.contains("limit") && ["hit your", "reached", "exceeded", "resets", "exhausted"].iter().any(|k| e.contains(k));
    let quotaish = e.contains("quota") && ["exceeded", "exhausted", "reached", "limit", "error", "resource_exhausted"].iter().any(|k| e.contains(k));
    let http429 = e.contains("429") && ["error", "status", "http", "limit", "quota", "too many", "rate"].iter().any(|k| e.contains(k));
    let ru_limit = e.contains("лимит") && ["исчерп", "превыш", "достиг", "законч", "истёк", "истек"].iter().any(|k| e.contains(k));
    strong.iter().any(|k| e.contains(k)) || limitish || quotaish || http429 || ru_limit
}

/// Похоже ли обычное текстовое сообщение ассистента на синтетическую ошибку лимита
/// (Claude, например, присылает её обычным текстом: «You've hit your 5-hour limit · resets 3:10am»).
/// Длинные многострочные ответы, где модель просто упоминает лимиты в тексте, не считаем ошибкой.
pub fn is_limit_reply_text(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && t.chars().count() <= 300 && t.lines().count() <= 4 && is_limit_error(t)
}

fn is_real_text(text: &str) -> bool {
    !text.trim().is_empty() && !is_limit_reply_text(text)
}

/// Незавершённый ответ ассистента: закончился ошибкой/лимитом, не закрыт,
/// оборвался на выполняющемся инструменте или не содержит итогового текста после размышлений/инструментов.
pub fn is_unfinished_assistant(parts: &[Part], done: bool, error: &Option<String>) -> bool {
    if !done || error.is_some() {
        return true;
    }
    if parts.iter().any(|p| matches!(p, Part::Tool { status: ToolStatus::Running, .. })) {
        return true;
    }
    let last_meaningful = parts.iter().rev().find(|p| match p {
        Part::Text { text, .. } => is_real_text(text),
        Part::Thinking { text } => !text.trim().is_empty(),
        Part::Tool { .. } => true,
        Part::Plan { .. } | Part::Asked { .. } => false,
    });
    matches!(last_meaningful, Some(Part::Thinking { .. } | Part::Tool { .. }))
}

/// Размышления на последнем шаге незавершённого ответа (всё, что модель думала
/// после последнего реального текстового сообщения, либо последний непустой блок).
/// При большом объёме сохраняем хвост (до 8000 символов), чтобы не потерять свежие зацепки.
pub fn unfinished_thinking(parts: &[Part]) -> Option<String> {
    let after_text = parts
        .iter()
        .rposition(|p| matches!(p, Part::Text { text, .. } if is_real_text(text)))
        .map(|i| i + 1)
        .unwrap_or(0);
    let mut chunks: Vec<&str> = parts[after_text..]
        .iter()
        .filter_map(|p| match p {
            Part::Thinking { text } if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        })
        .collect();
    if chunks.is_empty() {
        if let Some(last) = parts.iter().rev().find_map(|p| match p {
            Part::Thinking { text } if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        }) {
            chunks.push(last);
        }
    }
    if chunks.is_empty() {
        return None;
    }
    let joined = chunks.join("\n\n");
    const MAX_CHARS: usize = 8000;
    let total = joined.chars().count();
    if total <= MAX_CHARS {
        return Some(joined);
    }
    let start_byte = joined.char_indices().nth(total - MAX_CHARS).map(|(b, _)| b).unwrap_or(0);
    Some(format!("…\n{}", joined[start_byte..].trim_start()))
}

fn format_attachment_line(f: &str) -> String {
    if crate::proto::is_image(f) {
        if Path::new(f).is_file() {
            format!("> 📎 {f} [изображение]\n")
        } else {
            format!("> 📎 {f} [изображение, файл не найден на диске]\n")
        }
    } else {
        format!("> 📎 {f}\n")
    }
}

fn text_has_markdown_image(t: &str) -> bool {
    let mut rest = t;
    while let Some(i) = rest.find("![") {
        let after = &rest[i + 2..];
        if let Some(j) = after.find("](") {
            let url = &after[j + 2..];
            if let Some(end) = url.find(')') {
                if !url[..end].trim().is_empty() {
                    return true;
                }
            }
        }
        rest = after;
    }
    false
}

impl Session {
    pub fn dir(&self) -> PathBuf {
        base(&self.folder).join(&self.id)
    }

    pub fn history_rel(&self) -> String {
        format!("{DIR}/{}/history.md", self.id)
    }

    pub fn new(folder: &Path, account: &str, provider: Provider, model: Option<String>, effort: Option<String>, mode: Mode) -> Session {
        let now = Utc::now();
        Session {
            id: format!("{}-{:06x}", Local::now().format("%Y%m%d-%H%M%S"), rand::random::<u32>() & 0xffffff),
            title: NEW_TITLE.into(),
            title_auto: false,
            title_manual: false,
            folder: folder.to_path_buf(),
            created_at: now,
            updated_at: now,
            account: account.to_string(),
            provider: Some(provider),
            model,
            effort,
            mode,
            segments: vec![],
            messages: vec![],
            handoff_pending: false,
            imported_from: None,
            context: None,
            ultracode: false,
            fast: false,
            cmd_runs: HashMap::new(),
        }
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        fs::create_dir_all(self.dir())?;
        let gi = base(&self.folder).join(".gitignore");
        if !gi.exists() {
            let _ = fs::write(gi, "*\n");
        }
        self.updated_at = Utc::now();
        let tmp = self.dir().join("session.json.tmp");
        fs::write(&tmp, serde_json::to_vec(self).unwrap_or_default())?;
        fs::rename(tmp, self.dir().join("session.json"))
    }

    pub fn load(folder: &Path, id: &str) -> Option<Session> {
        let b = fs::read(base(folder).join(id).join("session.json")).ok()?;
        serde_json::from_slice(&b).ok()
    }

    /// Текущий отрезок, если он принадлежит текущему аккаунту.
    pub fn current_segment(&mut self) -> Option<&mut Segment> {
        let acc = self.account.clone();
        self.segments.last_mut().filter(|g| g.account == acc)
    }

    pub fn last_assistant(&mut self) -> Option<&mut Msg> {
        self.messages.iter_mut().rev().find(|m| matches!(m, Msg::Assistant { .. }))
    }

    /// Откат переписки к сообщению пользователя `idx`: это сообщение и всё после него
    /// убираются, возвращаются его текст, файлы и uuid. Родные разговоры агентов
    /// больше не продолжаем: следующий ответ начнёт новый, а оставшуюся историю
    /// агент прочтёт из history.md (как при смене агента).
    pub fn rewind_to(&mut self, idx: usize) -> Option<(String, Vec<String>, Option<String>)> {
        let Some(Msg::User { text, files, uuid, .. }) = self.messages.get(idx) else { return None };
        let out = (text.clone(), files.clone(), uuid.clone());
        self.messages.truncate(idx);
        self.cmd_runs.retain(|k, _| k.split(':').next().and_then(|n| n.parse::<usize>().ok()).is_none_or(|m| m < idx));
        self.segments.clear();
        self.handoff_pending = self.messages.iter().any(|m| matches!(m, Msg::Assistant { .. }));
        self.context = None;
        Some(out)
    }

    /// То же, что `rewind_to`, но родные разговоры агентов остаются: они сами помнят
    /// и прерванный ответ, поэтому следующее сообщение продолжит их без перечитывания истории.
    pub fn truncate_keep_native(&mut self, idx: usize) -> Option<()> {
        if !matches!(self.messages.get(idx), Some(Msg::User { .. })) {
            return None;
        }
        self.messages.truncate(idx);
        self.cmd_runs.retain(|k, _| k.split(':').next().and_then(|n| n.parse::<usize>().ok()).is_none_or(|m| m < idx));
        Some(())
    }

    /// Номер сообщения пользователя, к которому относится ответ `idx` (или само сообщение `idx`).
    pub fn user_before(&self, idx: usize) -> Option<usize> {
        let end = (idx + 1).min(self.messages.len());
        self.messages[..end].iter().rposition(|m| matches!(m, Msg::User { .. }))
    }

    /// Заголовок из первого сообщения.
    pub fn auto_title(&mut self) {
        if self.title != NEW_TITLE {
            return;
        }
        if let Some(Msg::User { text, .. }) = self.messages.iter().find(|m| matches!(m, Msg::User { .. })) {
            let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            self.title = if t.chars().count() > 60 { format!("{}…", t.chars().take(60).collect::<String>()) } else { t };
        }
    }

    /// Есть ли в переписке (без последнего user при `skip_last_user`) изображения.
    pub fn has_images_in_history(&self, skip_last_user: bool) -> bool {
        let last_user = if skip_last_user { self.messages.iter().rposition(|m| matches!(m, Msg::User { .. })) } else { None };
        for (i, m) in self.messages.iter().enumerate() {
            if Some(i) == last_user {
                continue;
            }
            match m {
                Msg::User { files, .. } if files.iter().any(|f| crate::proto::is_image(f)) => return true,
                Msg::Assistant { parts, .. } => {
                    for p in parts {
                        match p {
                            Part::Tool { files, .. } if files.iter().any(|f| crate::proto::is_image(f)) => return true,
                            Part::Text { text, .. } if text_has_markdown_image(text) => return true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// Последние размышления, если последний ответ ассистента в истории не был закончен.
    pub fn last_unfinished_thinking(&self, skip_last_user: bool) -> Option<(String, String)> {
        let last_user = if skip_last_user { self.messages.iter().rposition(|m| matches!(m, Msg::User { .. })) } else { None };
        self.messages.iter().enumerate().rev().find_map(|(i, m)| {
            if Some(i) == last_user {
                return None;
            }
            match m {
                Msg::Assistant { provider, model, parts, done, error, .. } => {
                    if is_unfinished_assistant(parts, *done, error) {
                        unfinished_thinking(parts).map(|th| (format!("{} · {model}", provider.name()), th))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        })
    }

    /// Пишет history.md: вся переписка с метками, кто и на какой модели отвечал.
    /// Последнее сообщение пользователя не включается (если `skip_last_user`): оно уйдёт отдельно.
    pub fn write_history(&self, skip_last_user: bool) -> std::io::Result<PathBuf> {
        let mut out = vec![
            format!("# История чата «{}»", self.title),
            String::new(),
            format!("Папка: {}", self.folder.display()),
            String::new(),
            "Это общая история чата. Его вели разные агенты и модели: у каждого ответа указано, кто отвечал.".into(),
            "Строки «⇄ Смена» показывают, где агент или модель менялись.".into(),
            String::new(),
        ];
        let last_user = if skip_last_user { self.messages.iter().rposition(|m| matches!(m, Msg::User { .. })) } else { None };
        let last_assistant = self
            .messages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, m)| (Some(i) != last_user && matches!(m, Msg::Assistant { .. })).then_some(i));
        for (i, m) in self.messages.iter().enumerate() {
            if Some(i) == last_user {
                continue;
            }
            match m {
                Msg::User { text, files, at, .. } => {
                    let mut t = format!("**Пользователь** ({}):\n{}\n", fmt_time(at), text);
                    for f in files {
                        t.push_str(&format_attachment_line(f));
                    }
                    out.push(t);
                }
                Msg::Assistant { provider, model, effort, parts, done, error, .. } => {
                    let who = match effort {
                        Some(e) => format!("{} · {model} · рассуждение {e}", provider.name()),
                        None => format!("{} · {model}", provider.name()),
                    };
                    let mut body = String::new();
                    for p in parts {
                        match p {
                            Part::Text { text, .. } => {
                                body.push_str(text);
                                body.push_str("\n\n");
                            }
                            Part::Tool { title, detail, status, files, .. } => {
                                let mark = match status {
                                    ToolStatus::Ok => "✓",
                                    ToolStatus::Failed => "✗",
                                    ToolStatus::Running => "…",
                                };
                                body.push_str(&format!("> {mark} {title}: {detail}\n"));
                                for f in files {
                                    if !detail.contains(f.as_str()) {
                                        body.push_str(&format_attachment_line(f));
                                    }
                                }
                                body.push('\n');
                            }
                            Part::Thinking { .. } => {}
                            Part::Asked { question, answer } => {
                                let a = if answer.is_empty() { "ответил в чате" } else { answer.as_str() };
                                body.push_str(&format!("> Агент спросил: {question} Ответ: {a}\n\n"));
                            }
                            Part::Plan { items } => {
                                for i in items {
                                    let mark = match i.status {
                                        PlanStatus::Done => "[x]",
                                        PlanStatus::InProgress => "[~]",
                                        PlanStatus::Pending => "[ ]",
                                    };
                                    body.push_str(&format!("- {mark} {}\n", i.text));
                                }
                                body.push('\n');
                            }
                        }
                    }
                    if Some(i) == last_assistant && is_unfinished_assistant(parts, *done, error) {
                        if let Some(th) = unfinished_thinking(parts) {
                            body.push_str("> 💭 **Размышления на последнем незавершённом шаге** (модель не успела закончить работу — здесь могут быть зацепки или найденные ошибки):\n");
                            for line in th.lines() {
                                if line.is_empty() {
                                    body.push_str(">\n");
                                } else {
                                    body.push_str(&format!("> {line}\n"));
                                }
                            }
                            body.push('\n');
                        }
                    }
                    if let Some(e) = error {
                        body.push_str(&format!("_Ошибка: {e}_\n\n"));
                    }
                    out.push(format!("**{who}:**\n{}", body.trim_end()));
                    out.push(String::new());
                }
                Msg::Switch { from, to, at, .. } => {
                    out.push(format!("---\n\n### ⇄ Смена: {from} → {to} · {}\n", fmt_time(at)));
                }
                Msg::Notice { .. } => {}
            }
        }
        fs::create_dir_all(self.dir())?;
        let f = self.dir().join("history.md");
        fs::write(&f, out.join("\n"))?;
        Ok(f)
    }

    /// Первое сообщение агенту, который подключается посреди чата.
    #[cfg(test)]
    pub fn handoff_prompt(&self, me: &str, user_text: &str) -> String {
        self.handoff_prompt_opts(me, user_text, true, None)
    }

    /// Вариант handoff_prompt с явным управлением:
    /// - `skip_last_user`: исключалось ли последнее сообщение пользователя из history.md;
    /// - `extra_thoughts`: `(who, thoughts)` если неудачная попытка была удалена из переписки (например, при автопереключении аккаунта).
    pub fn handoff_prompt_opts(&self, me: &str, user_text: &str, skip_last_user: bool, extra_thoughts: Option<(&str, &str)>) -> String {
        let images_note = if self.has_images_in_history(skip_last_user) {
            " Если для ответа нужно посмотреть приложенные ранее изображения или скриншоты (помечены «[изображение]» или через markdown в истории), открой нужные файлы инструментом просмотра/чтения (Read, view_image, read_file) — открывай только при необходимости."
        } else {
            ""
        };
        let has_hist_thoughts = self.last_unfinished_thinking(skip_last_user).is_some();
        let thoughts_note = if has_hist_thoughts {
            " Предыдущая модель не закончила работу на последнем шаге (например, из-за лимита или обрыва) — её размышления на последнем шаге добавлены в конец её ответа в истории («💭»). Учти их: там могут быть зацепки или найденные ошибки, о которых она не успела написать."
        } else {
            ""
        };
        let extra_block = match extra_thoughts {
            Some((who, th)) if !th.trim().is_empty() => format!(
                "\n\nРазмышления предыдущей модели ({who}) на последнем незавершённом шаге (она прервалась до ответа — здесь могут быть найденные зацепки или ошибки):\n{th}"
            ),
            _ => String::new(),
        };
        let big = if fs::metadata(self.dir().join("history.md")).map(|m| m.len() > 300_000).unwrap_or(false) {
            " Файл большой: читай его частями, начиная с конца, — последние разделы важнее всего."
        } else {
            ""
        };
        format!(
            "[my-agents] Ты — {me}. Ты подключаешься к уже идущему чату в этой папке: до тебя здесь работали другие агенты или модели. \
             Полная история с метками, кто и где отвечал, лежит в файле {rel}. Сначала прочитай его целиком, \
             затем ответь на новое сообщение пользователя ниже так, будто ты вёл этот чат с самого начала. \
             Папку {DIR}/ не редактируй, её ведёт оболочка (читать историю и файлы/изображения внутри неё можно).{images_note}{thoughts_note}{big}{extra_block}\n\nНовое сообщение пользователя:\n{user_text}",
            rel = self.history_rel(),
        )
    }
}

/// Удалить чат оболочки (только его папку в .my-agents; файлы проекта не трогаются).
pub fn delete(folder: &Path, id: &str) -> std::io::Result<()> {
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return Ok(());
    }
    let d = base(folder).join(id);
    if d.join("session.json").is_file() {
        fs::remove_dir_all(d)?;
    }
    Ok(())
}

/// id разговоров Claude Code, уже импортированных в эту папку.
pub fn imported_ids(folder: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(base(folder)) else { return vec![] };
    rd.flatten().filter_map(|e| Session::load(folder, &e.file_name().to_string_lossy())).filter_map(|s| s.imported_from).collect()
}

pub fn list(folder: &Path) -> Vec<Meta> {
    let Ok(rd) = fs::read_dir(base(folder)) else { return vec![] };
    let mut v: Vec<Meta> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| {
            let s = Session::load(folder, &e.file_name().to_string_lossy())?;
            let provider = s.messages.iter().rev().find_map(|m| match m {
                Msg::Assistant { provider, .. } => Some(*provider),
                _ => None,
            });
            Some(Meta { id: s.id, title: s.title, updated_at: s.updated_at, provider })
        })
        .collect();
    v.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
    v
}

#[cfg(test)]
mod tests {
    use super::day_label_in;
    use crate::i18n::Lang;
    use chrono::NaiveDate;

    #[test]
    fn day_label_today_yesterday_and_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(day_label_in(Lang::Ru, today, today), "Сегодня");
        assert_eq!(day_label_in(Lang::Ru, d(2026, 12, 15), today), "Вчера");
        assert_eq!(day_label_in(Lang::Ru, d(2026, 3, 5), today), "5 марта");
        assert_eq!(day_label_in(Lang::Ru, d(2025, 12, 31), today), "31 декабря 2025");
        assert_eq!(day_label_in(Lang::En, d(2026, 3, 5), today), "March 5");
        assert_eq!(day_label_in(Lang::En, d(2025, 12, 31), today), "December 31, 2025");
        assert_eq!(day_label_in(Lang::En, d(2026, 12, 15), today), "Yesterday");
    }

    use super::*;

    #[test]
    fn history_marks_switches_and_skips_pending_message() {
        let dir = std::env::temp_dir().join(format!("my-agents-store-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut s = Session::new(&dir, "claude-1", Provider::Claude, Some("opus".into()), Some("high".into()), Mode::Ask);
        let now = Utc::now();
        s.messages.push(Msg::User { text: "Сделай лендинг".into(), files: vec![], at: now, uuid: None, steered: false });
        s.messages.push(Msg::Assistant {
            account: "claude-1".into(),
            provider: Provider::Claude,
            model: "Opus 5.5".into(),
            effort: Some("high".into()),
            parts: vec![
                Part::Text { key: "a".into(), text: "Готово.".into() },
                Part::Tool { id: "t".into(), title: "Write".into(), detail: "index.html".into(), status: ToolStatus::Ok, output: String::new(), files: vec![] },
            ],
            at: now,
            done: true,
            error: None,
        });
        s.messages.push(Msg::Switch { from: "Claude · Opus 5.5".into(), to: "GPT · GPT-6.1-Sol".into(), handoff: true, at: now });
        s.messages.push(Msg::User { text: "Поправь цвет".into(), files: vec![], at: now, uuid: None, steered: false });
        s.auto_title();
        assert_eq!(s.title, "Сделай лендинг");
        let h = fs::read_to_string(s.write_history(true).unwrap()).unwrap();
        assert!(h.contains("**Claude · Opus 5.5 · рассуждение high:**\nГотово."));
        assert!(h.contains("> ✓ Write: index.html"));
        assert!(h.contains("### ⇄ Смена: Claude · Opus 5.5 → GPT · GPT-6.1-Sol"));
        assert!(!h.contains("Поправь цвет"));
        let p = s.handoff_prompt("GPT-6.1-Sol", "Поправь цвет");
        assert!(p.contains(".my-agents/") && p.ends_with("Поправь цвет"));
        s.save().unwrap();
        assert_eq!(list(&dir).len(), 1);
    }

    fn chat() -> Session {
        let mut s = Session::new(Path::new("/tmp/x"), "claude-1", Provider::Claude, None, None, Mode::Ask);
        let now = Utc::now();
        let user = |t: &str, u: Option<&str>| Msg::User { text: t.into(), files: vec!["/f/a.png".into()], at: now, uuid: u.map(String::from), steered: false };
        let answer = |t: &str| Msg::Assistant {
            account: "claude-1".into(),
            provider: Provider::Claude,
            model: "Opus".into(),
            effort: None,
            parts: vec![Part::Text { key: "k".into(), text: t.into() }],
            at: now,
            done: true,
            error: None,
        };
        s.messages = vec![user("один", Some("u1")), answer("a1"), Msg::Switch { from: "a".into(), to: "b".into(), handoff: true, at: now }, user("два", Some("u2")), answer("a2"), Msg::Notice { text: "n".into(), at: now }];
        s.segments.push(Segment { account: "claude-1".into(), provider: Provider::Claude, native_id: Some("n1".into()), started_at: now });
        s
    }

    #[test]
    fn truncate_keep_native_keeps_segments_and_skips_handoff() {
        let mut s = chat();
        s.handoff_pending = false;
        let segs = s.segments.len();
        assert!(s.truncate_keep_native(3).is_some());
        assert_eq!(s.messages.len(), 3);
        assert!(!s.handoff_pending && s.segments.len() == segs);
        // не сообщение пользователя — ничего не меняется
        let mut s = chat();
        assert!(s.truncate_keep_native(1).is_none() && s.truncate_keep_native(99).is_none());
        assert_eq!(s.messages.len(), 6);
    }

    #[test]
    fn rewind_truncates_and_resets_native_sessions() {
        let mut s = chat();
        // откат к второму сообщению: первая пара остаётся, агент получит её историей
        let (text, files, uuid) = s.rewind_to(3).unwrap();
        assert_eq!((text.as_str(), files.len(), uuid.as_deref()), ("два", 1, Some("u2")));
        assert_eq!(s.messages.len(), 3);
        assert!(matches!(s.messages.last(), Some(Msg::Switch { .. })));
        assert!(s.handoff_pending && s.segments.is_empty());
        // откат к самому первому: истории нет, передавать нечего
        let mut s = chat();
        assert_eq!(s.rewind_to(0).unwrap().0, "один");
        assert!(s.messages.is_empty() && !s.handoff_pending && s.segments.is_empty());
        // не сообщение пользователя или вне переписки — ничего не меняется
        let mut s = chat();
        assert!(s.rewind_to(1).is_none() && s.rewind_to(99).is_none());
        assert_eq!(s.messages.len(), 6);
    }

    #[test]
    fn retry_targets_the_user_message_before_the_answer() {
        let s = chat();
        assert_eq!(s.user_before(4), Some(3));
        assert_eq!(s.user_before(1), Some(0));
        assert_eq!(s.user_before(3), Some(3));
        let mut s = chat();
        // «Повторить» ответ: сообщение пользователя то же, ответ и хвост уходят
        let u = s.user_before(4).unwrap();
        let (text, _, _) = s.rewind_to(u).unwrap();
        assert_eq!(text, "два");
        assert!(!s.messages.iter().any(|m| matches!(m, Msg::Assistant { parts, .. } if matches!(&parts[0], Part::Text { text, .. } if text == "a2"))));
    }

    #[test]
    fn old_chats_without_uuid_still_load() {
        let m: Msg = serde_json::from_str(r#"{"kind":"User","text":"привет","files":[],"at":"2026-12-12T20:55:06Z"}"#).unwrap();
        assert!(matches!(m, Msg::User { uuid: None, .. }));
    }

    #[test]
    fn handoff_includes_images_and_unfinished_last_step_thinking() {
        let dir = std::env::temp_dir().join(format!("my-agents-store-handoff-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let img = dir.join("shot.png");
        fs::write(&img, b"png").unwrap();

        let mut s = Session::new(&dir, "claude-1", Provider::Claude, Some("opus".into()), None, Mode::Ask);
        let now = Utc::now();
        s.messages.push(Msg::User { text: "Посмотри скрин".into(), files: vec![img.to_string_lossy().into_owned()], at: now, uuid: None, steered: false });
        // Первый ответ закончился нормально: его размышления не должны раздувать историю.
        s.messages.push(Msg::Assistant {
            account: "claude-1".into(),
            provider: Provider::Claude,
            model: "Opus 5.5".into(),
            effort: None,
            parts: vec![
                Part::Thinking { text: "Старые завершённые мысли".into() },
                Part::Text { key: "a".into(), text: "Вижу кнопку.".into() },
            ],
            at: now,
            done: true,
            error: None,
        });
        s.messages.push(Msg::User { text: "Почини баг".into(), files: vec![], at: now, uuid: None, steered: false });
        // Второй ответ оборвался на середине из-за лимита, успев подумать после инструмента.
        s.messages.push(Msg::Assistant {
            account: "claude-1".into(),
            provider: Provider::Claude,
            model: "Opus 5.5".into(),
            effort: None,
            parts: vec![
                Part::Text { key: "b".into(), text: "Сейчас проверю файл.".into() },
                Part::Tool { id: "t1".into(), title: "Read".into(), detail: "main.rs".into(), status: ToolStatus::Ok, output: String::new(), files: vec![] },
                Part::Thinking { text: "Зацепка: в main.rs на строке 42 забыт lock()!".into() },
            ],
            at: now,
            done: true,
            error: Some("You've hit your 5-hour limit".into()),
        });
        s.messages.push(Msg::Switch { from: "Claude · Opus 5.5".into(), to: "Gemini · Gemini 4 Hydrogen".into(), handoff: true, at: now });
        s.messages.push(Msg::User { text: "Продолжай".into(), files: vec![], at: now, uuid: None, steered: false });

        let h = fs::read_to_string(s.write_history(true).unwrap()).unwrap();
        assert!(h.contains("[изображение]"));
        assert!(!h.contains("Старые завершённые мысли"));
        assert!(h.contains("Зацепка: в main.rs на строке 42 забыт lock()!"));
        assert!(h.contains("💭"));

        let prompt = s.handoff_prompt("Gemini 4 Hydrogen", "Продолжай");
        assert!(prompt.contains("Read, view_image, read_file"));
        assert!(prompt.contains("не закончила работу на последнем шаге"));
        assert!(prompt.contains("при необходимости"));
        let _ = fs::remove_dir_all(&dir);
    }
}
