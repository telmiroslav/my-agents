//! Общение с официальными CLI в их режимах без терминала:
//! Claude Code (`claude -p`, stream-json), Codex (`codex app-server`),
//! Antigravity (`agy acp`, Agent Client Protocol).

pub mod agy;
pub mod claude;
pub mod codex;
pub mod proc;

use crate::config::{Account, Provider};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Родные уровни рассуждения этой модели, как их отдаёт CLI.
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    /// Есть быстрый режим (Codex: service tier «priority», дороже по лимиту).
    #[serde(default)]
    pub fast: bool,
}

#[derive(Debug, Clone)]
pub struct Limit {
    pub label: String,
    pub used_pct: f32,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct AccountStatus {
    pub logged_in: Option<bool>,
    pub who: Option<String>,
    pub plan: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptKind {
    Allow,
    AllowAlways,
    Deny,
}

#[derive(Debug, Clone)]
pub struct ApprovalOption {
    pub id: String,
    pub label: String,
    pub kind: OptKind,
}

#[derive(Debug, Clone)]
pub struct ApprovalReq {
    /// Идентификатор запроса в протоколе CLI.
    pub id: Value,
    pub title: String,
    pub detail: String,
    pub options: Vec<ApprovalOption>,
    /// Исходные данные запроса (нужны Claude для ответа).
    pub raw: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PlanStatus {
    #[default]
    Pending,
    InProgress,
    Done,
}

/// Пункт плана или списка дел агента.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlanItem {
    pub text: String,
    #[serde(default)]
    pub status: PlanStatus,
}

impl PlanStatus {
    /// «pending», «in_progress», «inProgress», «completed»… у разных CLI.
    pub fn parse(s: &str) -> PlanStatus {
        match s.to_lowercase().replace(['_', '-'], "").as_str() {
            "inprogress" | "active" | "running" => PlanStatus::InProgress,
            "completed" | "done" | "complete" => PlanStatus::Done,
            _ => PlanStatus::Pending,
        }
    }
}

/// Вопрос агента к пользователю (AskUserQuestion, request_user_input, форма MCP).
#[derive(Debug, Clone, Default)]
pub struct AskQuestion {
    pub id: String,
    pub header: String,
    pub question: String,
    /// (название, пояснение)
    pub options: Vec<(String, String)>,
    pub multi: bool,
    /// Можно ответить своим текстом.
    pub other: bool,
    pub secret: bool,
}

#[derive(Debug, Clone)]
pub struct AskReq {
    /// Идентификатор запроса в протоколе CLI.
    pub id: Value,
    pub title: String,
    /// Пояснение (например, текст формы MCP).
    pub detail: String,
    /// Пусто — просто подтверждение («Разрешить» / «Отклонить»).
    pub questions: Vec<AskQuestion>,
    pub raw: Value,
}

/// Событие от запущенного агента.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    /// Разговор начат или продолжен, id разговора в родном CLI.
    Started {
        native_id: String,
        #[allow(dead_code)]
        model: Option<String>,
    },
    TextDelta { key: String, text: String },
    /// Полный текст ответа; если он уже пришёл частями, дублировать не нужно.
    TextFull { key: String, text: String },
    ThinkingDelta(String),
    ToolStart { id: String, title: String, detail: String, files: Vec<String> },
    ToolEnd { id: String, ok: bool, output: String },
    Approval(ApprovalReq),
    /// Агент задаёт вопрос и ждёт ответ.
    Ask(AskReq),
    /// Актуальный план / список дел.
    Plan(Vec<PlanItem>),
    /// Команды и навыки агента: (имя без «/», описание).
    Commands(Vec<(String, String)>),
    TurnDone { error: Option<String> },
    /// Досылка сообщения на лету не удалась (например, ход уже завершился) —
    /// оболочка поставит его в очередь или отправит следующим ходом.
    SteerFailed { id: String, text: String, files: Vec<PathBuf> },
    Context { used: u64, size: u64 },
    Limits(Vec<Limit>),
    Catalog(Vec<ModelInfo>),
    Status(AccountStatus),
    Notice(String),
    Exited(Option<String>),
    /// Вход в аккаунт: ссылка для браузера и строка вывода команды входа.
    LoginUrl(String),
    LoginLine(String),
    LoginDone(bool),
}

/// Канал событий: ключ — id сессии оболочки (или аккаунта для фоновых проверок).
#[derive(Clone)]
pub struct Sink {
    pub tx: Sender<(String, AgentEvent)>,
    pub ctx: egui::Context,
    pub key: String,
}

impl Sink {
    pub fn send(&self, ev: AgentEvent) {
        let _ = self.tx.send((self.key.clone(), ev));
        self.ctx.request_repaint();
    }
}

/// Режим разрешений — родной для каждого провайдера (Claude Code, Codex CLI, Antigravity CLI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    /// Claude: `default` | Gemini (Antigravity): `default` (запрос проверки).
    #[default]
    Ask,
    /// Claude: `acceptEdits` | Gemini (Antigravity): `accept-edits`.
    Edits,
    /// Claude: `auto` | Gemini (Antigravity): `auto` (с `--sandbox`).
    Auto,
    /// Claude: `plan` | Gemini (Antigravity): `plan`.
    Plan,
    /// Claude: `bypassPermissions` | Gemini (Antigravity): `--dangerously-skip-permissions`.
    Bypass,
    /// Codex (GPT): `workspace-write` + `on-request` (`approvalsReviewer: user`).
    CodexWorkspace,
    /// Codex (GPT): `workspace-write` + `on-request` + `approvalsReviewer: auto_review` (`--approve-for-me`).
    CodexApproveForMe,
    /// Codex (GPT): `danger-full-access` + `on-request` + `approvalsReviewer: auto_review`.
    CodexFullAccess,
    /// Codex (GPT): `read-only` + `on-request`.
    CodexReadOnly,
}

impl Mode {
    pub const CLAUDE: [Mode; 5] = [Mode::Ask, Mode::Edits, Mode::Auto, Mode::Plan, Mode::Bypass];
    pub const CODEX: [Mode; 4] = [Mode::CodexWorkspace, Mode::CodexApproveForMe, Mode::CodexFullAccess, Mode::CodexReadOnly];
    pub const GEMINI: [Mode; 5] = [Mode::Ask, Mode::Edits, Mode::Auto, Mode::Plan, Mode::Bypass];

    /// Родные режимы разрешений выбранного провайдера.
    pub fn for_provider(p: Provider) -> &'static [Mode] {
        match p {
            Provider::Claude => &Self::CLAUDE,
            Provider::Codex => &Self::CODEX,
            Provider::Gemini => &Self::GEMINI,
        }
    }

    /// Привести режим к ближайшему родному режиму провайдера `p` (например, при смене модели).
    pub fn normalize_for(self, p: Provider) -> Mode {
        match p {
            Provider::Codex => match self {
                Mode::CodexWorkspace | Mode::CodexApproveForMe | Mode::CodexFullAccess | Mode::CodexReadOnly => self,
                Mode::Ask | Mode::Edits => Mode::CodexWorkspace,
                Mode::Auto => Mode::CodexApproveForMe,
                Mode::Bypass => Mode::CodexFullAccess,
                Mode::Plan => Mode::CodexReadOnly,
            },
            Provider::Claude | Provider::Gemini => match self {
                Mode::Ask | Mode::Edits | Mode::Auto | Mode::Plan | Mode::Bypass => self,
                Mode::CodexWorkspace => Mode::Ask,
                Mode::CodexApproveForMe => Mode::Auto,
                Mode::CodexFullAccess => Mode::Bypass,
                Mode::CodexReadOnly => Mode::Plan,
            },
        }
    }

    /// Совместимый с iOS-клиентом (4 базовых варианта) режим для сетевых снимков.
    pub fn remote_compat(self) -> Mode {
        match self {
            Mode::Ask | Mode::CodexWorkspace => Mode::Ask,
            Mode::Edits => Mode::Edits,
            Mode::Auto | Mode::Bypass | Mode::CodexApproveForMe | Mode::CodexFullAccess => Mode::Auto,
            Mode::Plan | Mode::CodexReadOnly => Mode::Plan,
        }
    }

    pub fn label_for(self, p: Provider) -> &'static str {
        let m = self.normalize_for(p);
        match p {
            Provider::Claude => match m {
                Mode::Ask => crate::i18n::t("Спрашивать", "Ask permissions"),
                Mode::Edits => crate::i18n::t("Правки сам", "Accept edits"),
                Mode::Auto => crate::i18n::t("Авто", "Auto"),
                Mode::Plan => crate::i18n::t("План", "Plan mode"),
                Mode::Bypass => crate::i18n::t("Без вопросов", "Bypass permissions"),
                _ => crate::i18n::t("Спрашивать", "Ask permissions"),
            },
            Provider::Codex => match m {
                Mode::CodexWorkspace => crate::i18n::t("Рабочая папка", "Workspace"),
                Mode::CodexApproveForMe => crate::i18n::t("Авто-проверка", "Approve for me"),
                Mode::CodexFullAccess => crate::i18n::t("Полный доступ", "Full access"),
                Mode::CodexReadOnly => crate::i18n::t("Только чтение", "Read only"),
                _ => crate::i18n::t("Рабочая папка", "Workspace"),
            },
            Provider::Gemini => match m {
                Mode::Ask => crate::i18n::t("Запрос проверки", "Request review"),
                Mode::Edits => crate::i18n::t("Принимать правки", "Accept edits"),
                Mode::Auto => crate::i18n::t("Авто (песочница)", "Auto (sandbox)"),
                Mode::Plan => crate::i18n::t("Планирование", "Planning"),
                Mode::Bypass => crate::i18n::t("Всегда разрешать", "Always proceed"),
                _ => crate::i18n::t("Запрос проверки", "Request review"),
            },
        }
    }

    pub fn hint_for(self, p: Provider) -> &'static str {
        let m = self.normalize_for(p);
        match p {
            Provider::Claude => match m {
                Mode::Ask => crate::i18n::t("Claude Code (default): спрашивать перед правками файлов и командами", "Claude Code (default): ask before file edits and commands"),
                Mode::Edits => crate::i18n::t("Claude Code (acceptEdits): правки файлов без вопросов, команды по запросу", "Claude Code (acceptEdits): edit files without asking, ask before commands"),
                Mode::Auto => crate::i18n::t("Claude Code (auto): классификатор одобряет безопасное и спрашивает о рискованном", "Claude Code (auto): classifier approves safe actions and asks about risky ones"),
                Mode::Plan => crate::i18n::t("Claude Code (plan): только разобраться и составить план, ничего не меняя", "Claude Code (plan): only investigate and make a plan, change nothing"),
                Mode::Bypass => crate::i18n::t("Claude Code (bypassPermissions): выполнять все действия и MCP без подтверждений", "Claude Code (bypassPermissions): run all actions and MCP tools without prompting"),
                _ => "",
            },
            Provider::Codex => match m {
                Mode::CodexWorkspace => crate::i18n::t("Codex (workspace-write · on-request): правки в папке, спрашивает про сеть, выход наружу и MCP", "Codex (workspace-write · on-request): workspace edits; asks for network, outside writes, and MCP"),
                Mode::CodexApproveForMe => crate::i18n::t("Codex (--approve-for-me · auto_review): авто-ревьюер одобряет безопасные команды, сеть и MCP", "Codex (--approve-for-me · auto_review): auto-reviewer approves safe commands, network, and MCP"),
                Mode::CodexFullAccess => crate::i18n::t("Codex (danger-full-access): полный доступ без песочницы с авто-проверкой MCP", "Codex (danger-full-access): unrestricted system access with MCP auto-review"),
                Mode::CodexReadOnly => crate::i18n::t("Codex (read-only): только чтение и анализ, без изменений файлов", "Codex (read-only): read and analyze only, no file edits"),
                _ => "",
            },
            Provider::Gemini => match m {
                Mode::Ask => crate::i18n::t("Antigravity (default): спрашивать перед правками, командами и инструментами", "Antigravity (default): ask before edits, commands, and tools"),
                Mode::Edits => crate::i18n::t("Antigravity (accept-edits): правки файлов в папке без вопросов, команды и MCP по запросу", "Antigravity (accept-edits): auto-approve workspace edits; ask before commands and MCP"),
                Mode::Auto => crate::i18n::t("Antigravity (auto + --sandbox): безопасные правки и команды в песочнице; риск и внешние MCP по запросу", "Antigravity (auto + --sandbox): safe edits and sandboxed commands auto-approved; risky/external MCP ask"),
                Mode::Plan => crate::i18n::t("Antigravity (plan): только изучить проект и составить план без изменений", "Antigravity (plan): investigate and make a plan without changing files"),
                Mode::Bypass => crate::i18n::t("Antigravity (--dangerously-skip-permissions): выполнять правки, команды и все MCP без вопросов", "Antigravity (--dangerously-skip-permissions): auto-approve all edits, commands, and MCP tools"),
                _ => "",
            },
        }
    }
}

pub struct StartOpts {
    pub cwd: PathBuf,
    pub resume: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Mode,
    /// Claude Code: режим Ultracode (сам раздаёт работу субагентам).
    pub ultracode: bool,
    /// Codex: быстрый режим.
    pub fast: bool,
    /// Идентификатор чата и путь к session.json для MCP-инструментов (например, имя группы в браузере).
    pub chat_id: Option<String>,
    pub session_file: Option<PathBuf>,
}

impl StartOpts {
    pub fn chat_env(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(id) = &self.chat_id {
            out.push(("MY_AGENTS_CHAT_ID".into(), id.clone()));
        }
        if let Some(p) = &self.session_file {
            out.push(("MY_AGENTS_SESSION_FILE".into(), p.to_string_lossy().into_owned()));
        }
        out
    }
}

/// Запущенный агент одного разговора.
pub trait Agent: Send {
    /// Сообщение и приложенные файлы (картинки уходят агенту как изображения).
    fn prompt(&mut self, text: &str, files: &[PathBuf]);
    /// То же с идентификатором сообщения оболочки (Claude Code привязывает к нему
    /// снимок файлов); остальным агентам он не нужен.
    fn prompt_as(&mut self, text: &str, files: &[PathBuf], _msg_id: &str) {
        self.prompt(text, files);
    }
    /// Умеет ли запущенный агент принимать сообщения прямо во время текущего хода (на лету).
    fn can_steer(&self) -> bool {
        false
    }
    /// Дослать сообщение в текущий ход на лету (Codex `turn/steer`).
    /// false — агент сейчас не может принять на лету, оболочка поставит в очередь.
    fn steer(&mut self, _text: &str, _files: &[PathBuf], _msg_id: &str) -> bool {
        false
    }
    /// Вернуть файлы проекта к состоянию до сообщения `msg_id` (только Claude Code).
    fn rewind_files(&mut self, _msg_id: &str) -> Result<(), String> {
        Err("этот агент не умеет откатывать файлы".into())
    }
    fn answer(&mut self, req: &ApprovalReq, option_id: &str);
    /// Ответы на вопрос агента: по списку на каждый вопрос; None — пользователь отказался.
    fn answer_ask(&mut self, req: &AskReq, answers: Option<&[Vec<String>]>);
    fn interrupt(&mut self);
    /// Сменить модель и уровень без перезапуска, если CLI это умеет.
    /// false — нужен перезапуск с продолжением разговора.
    fn set_model(&mut self, model: &str, effort: Option<&str>) -> bool;
    fn kill(&mut self);
}

pub fn start(acc: &Account, opts: StartOpts, sink: Sink) -> Result<Box<dyn Agent>, String> {
    acc.ensure_home();
    let cmd = acc.provider.command().ok_or_else(|| format!("{} не установлен", acc.provider.cli()))?;
    match acc.provider {
        Provider::Claude => claude::start(acc, &cmd, opts, sink).map(|a| Box::new(a) as Box<dyn Agent>),
        Provider::Codex => codex::start(acc, &cmd, opts, sink).map(|a| Box::new(a) as Box<dyn Agent>),
        Provider::Gemini => agy::start(acc, &cmd, opts, sink).map(|a| Box::new(a) as Box<dyn Agent>),
    }
}

/// Фоновая проверка аккаунта: вход, список моделей, лимиты. Блокирует поток.
pub fn probe(acc: &Account, sink: Sink) {
    acc.ensure_home();
    let Some(cmd) = acc.provider.command() else {
        sink.send(AgentEvent::Status(AccountStatus { logged_in: None, who: None, plan: Some("CLI не установлен".into()) }));
        return;
    };
    let cwd = crate::config::data_dir().join("probe");
    let _ = std::fs::create_dir_all(&cwd);
    match acc.provider {
        Provider::Claude => claude::probe(acc, &cmd, &cwd, &sink),
        Provider::Codex => codex::probe(acc, &cmd, &cwd, &sink),
        Provider::Gemini => agy::probe(acc, &cmd, &cwd, &sink),
    }
}

/// Вход в аккаунт. Открывает браузер; по завершении шлёт LoginDone.
/// Возвращает процесс входа: в него можно вписать код из браузера или отменить.
pub fn login(acc: &Account, sink: Sink) -> Option<proc::Proc> {
    acc.ensure_home();
    let Some(cmd) = acc.provider.command() else {
        sink.send(AgentEvent::LoginLine(format!("{} не установлен", acc.provider.cli())));
        sink.send(AgentEvent::LoginDone(false));
        return None;
    };
    match acc.provider {
        Provider::Claude => claude::login(acc, &cmd, sink),
        Provider::Codex => codex::login(acc, &cmd, sink),
        Provider::Gemini => agy::login(acc, &cmd, sink),
    }
}

/// Вход через текстовую команду CLI (`claude auth login`, `agy login`):
/// пересылает её вывод и найденные ссылки, по завершении — LoginDone.
pub(crate) fn text_login(cmd: &std::path::Path, args: Vec<String>, env: Vec<(String, String)>, sink: Sink) -> Option<proc::Proc> {
    let cwd = crate::config::home();
    let s_line = sink.clone();
    let s_exit = sink.clone();
    let mut seen = std::collections::HashSet::new();
    let r = proc::Proc::spawn_text(
        cmd,
        &args,
        &env,
        &cwd,
        move |v| {
            let line = v.as_str().unwrap_or_default().to_string();
            if line.trim().is_empty() {
                return;
            }
            for u in proc::urls_in(&line) {
                if seen.insert(u.clone()) {
                    s_line.send(AgentEvent::LoginUrl(u));
                }
            }
            s_line.send(AgentEvent::LoginLine(line));
        },
        move |err| s_exit.send(AgentEvent::LoginDone(err.is_none())),
    );
    match r {
        Ok(p) => Some(p),
        Err(e) => {
            sink.send(AgentEvent::LoginLine(format!("Не удалось запустить вход: {e}")));
            sink.send(AgentEvent::LoginDone(false));
            None
        }
    }
}

// ---------- помощники ----------

pub fn is_image(p: &str) -> bool {
    let l = p.to_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| l.ends_with(e))
}

pub fn mime_of(p: &std::path::Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

/// Короткая инструкция каждому агенту: у headless CLI нет инструмента отправки
/// файлов, зато чат показывает картинки и файлы из markdown; план дел агент
/// должен вести по ходу работы (чат показывает его внизу, пока ход идёт).
pub const SHOW_FILES_PROMPT: &str = "You are running inside the my-agents chat app, which renders markdown and has no SendUserFile tool. \
To show an image or hand a file to the user, put it in your reply: for an image use markdown `![short caption](/absolute/path/image.png)` on its own line; \
for any other file put a link `[name](/absolute/path/file.ext)` on its own line. Paths must be absolute and the file must already exist on disk. \
The app displays images inline and files as clickable chips, so never say that you cannot send files or images; just reference them this way. \
Do not wrap such paths in code blocks.\n\n\
The app shows your task list to the user at the bottom of the chat while you work, and hides it when your turn ends. \
For any task with more than one step, first create the list with your task-list tool (TaskCreate and TaskUpdate for Claude, update_plan, update_steps or equivalent; if the tool is not loaded yet, load it first via ToolSearch) with short step names. \
The user watches this list and trusts it as the source of truth, so it must match reality at every moment. \
Keep it current: exactly one step `in_progress` while you work on it. The moment a step is actually done, your very next action is to mark it `completed` (not in a batch, not at the end of the turn). \
Never leave finished work marked `pending` or `in_progress`, and never mark something `completed` that is not done or not verified. \
Update the list whenever the plan changes (new steps, cancelled steps, new requests from the user), and re-check it after any long pause or after the user sends new instructions. \
Before you write your final reply, review the list: every step you finished must be `completed`, and no step may stay `pending` or `in_progress` unless you could not do it, in which case say so in the reply.\n\n\
Quick replies: when your reply ends by asking the user a question that can be answered in a few words (yes/no, or a choice between two things), add one extra last line `[[replies: <option 1> | <option 2>]]` after your text. \
Write each option as the user would say it in first person, 1–5 words, in the language of the conversation. Put the option you recommend first. At most two options. \
The app turns that line into buttons and hides it from the text, so do not mention it. If your reply does not end with such a question, do not add the line. \
Use your question tool (AskUserQuestion, request_user_input or equivalent, which opens a large card with 3-4 options) only when you need a decision in the middle of your work and cannot continue without it; \
when you have finished and are just asking whether to proceed, ask in plain text with the quick-replies line instead.";

/// Отделяет служебную строку `[[replies: A | B]]` в конце ответа агента от текста.
/// Возвращает очищенный текст и варианты (до двух). Недописанную строку (идёт поток)
/// и обрывок её начала в конце текста тоже убирает.
pub fn split_reply_tag(text: &str) -> (String, Vec<String>) {
    const OPEN: &str = "[[replies:";
    // Служебная строка — только в самом конце и с начала строки. Упоминание в середине
    // сообщения («добавь строку `[[replies: …]]`») ничего не отрезает.
    let line_start = |i: usize| i == 0 || text.as_bytes()[i - 1] == b'\n';
    if let Some(i) = text.rfind(OPEN).filter(|&i| line_start(i)) {
        let rest = &text[i + OPEN.len()..];
        match rest.find("]]") {
            Some(j) if rest[j + 2..].trim().is_empty() => {
                let options: Vec<String> = rest[..j]
                    .split('|')
                    .map(|o| o.trim().trim_matches(['"', '«', '»']).trim().to_string())
                    .filter(|o| o.chars().any(char::is_alphanumeric) && o.chars().count() <= 60)
                    .take(2)
                    .collect();
                return (text[..i].trim_end().to_string(), options);
            }
            // Строка ещё приходит потоком: «]]» нет и перевода строки после неё тоже.
            None if !rest.contains('\n') => return (text[..i].trim_end().to_string(), vec![]),
            _ => {}
        }
    }
    // Начало служебной строки ещё приходит потоком: «[[re».
    for n in (2..OPEN.len()).rev() {
        if text.ends_with(&OPEN[..n]) && line_start(text.len() - n) {
            return (text[..text.len() - n].trim_end().to_string(), vec![]);
        }
    }
    (text.to_string(), vec![])
}

/// Системные инструкции агенту: про показ файлов и (если выбран в настройках)
/// язык ответов. Читаются при запуске агента.
pub fn system_prompt() -> String {
    match crate::i18n::reply_directive() {
        Some(d) => format!("{SHOW_FILES_PROMPT}\n\n{d}"),
        None => SHOW_FILES_PROMPT.to_string(),
    }
}

/// Разбор плана из элементов вида {content|step|text, status}.
pub fn plan_from(items: &[Value]) -> Vec<PlanItem> {
    items
        .iter()
        .filter_map(|t| {
            let text = ["content", "step", "text", "title"].iter().find_map(|k| str_of(t, k))?.trim().to_string();
            if text.is_empty() {
                return None;
            }
            Some(PlanItem { text, status: PlanStatus::parse(str_of(t, "status").unwrap_or("")) })
        })
        .collect()
}

/// Команды, которые не имеют смысла в чате без терминала.
pub fn useful_command(name: &str) -> bool {
    const SKIP: [&str; 18] = [
        "heapdump", "color", "focus", "config", "mcp", "output-style", "import", "extra-usage", "usage-credits", "design-consent", "design-revoke",
        "__remote-workflow", "workflow-launch-exec", "agents", "list-agents", "insights", "team-onboarding", "autocompact",
    ];
    !SKIP.contains(&name)
}

/// Файлы, которые фигурируют во вводе инструмента: список «files» (отправка
/// пользователю) или путь к картинке (чтение, просмотр).
pub fn files_in(input: &Value) -> Vec<String> {
    let mut out = vec![];
    let v = match input {
        Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        other => other.clone(),
    };
    if let Some(arr) = v.get("files").and_then(Value::as_array) {
        for f in arr {
            if let Some(p) = f.as_str().or_else(|| f.get("path").and_then(Value::as_str)) {
                out.push(p.to_string());
            }
        }
    }
    for k in ["file_path", "path", "image_path", "AbsolutePath"] {
        if let Some(p) = v.get(k).and_then(Value::as_str) {
            if is_image(p) {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// Текст о приложенных файлах, которые не картинки: агент прочтёт их сам.
pub fn files_note(files: &[PathBuf]) -> String {
    let other: Vec<String> = files.iter().filter(|f| !is_image(&f.to_string_lossy())).map(|f| f.display().to_string()).collect();
    if other.is_empty() {
        String::new()
    } else {
        format!("\n\nПриложенные файлы:\n{}", other.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"))
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn one_line(s: &str, max: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s
    }
}

pub fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// Короткое описание вызова инструмента: файл, команда, запрос…
pub fn summarize(v: &Value) -> String {
    match v {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(inner @ Value::Object(_)) => summarize(&inner),
            _ => one_line(s, 160),
        },
        Value::Object(map) => {
            // Имена полей у CLI разные: file_path, FilePath, CommandLine…
            let norm = |k: &str| k.to_lowercase().replace(['_', '-'], "");
            for want in ["command", "commandline", "cmd", "filepath", "targetfile", "absolutepath", "path", "pattern", "url", "query", "description", "prompt", "skill"] {
                if let Some(x) = map.iter().find(|(k, _)| norm(k) == want).map(|(_, v)| v) {
                    let s = match x {
                        Value::String(s) => s.clone(),
                        Value::Array(a) => a.iter().map(|e| e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())).collect::<Vec<_>>().join(" "),
                        other => other.to_string(),
                    };
                    return one_line(&s, 160);
                }
            }
            one_line(&v.to_string(), 140)
        }
        Value::Null => String::new(),
        other => one_line(&other.to_string(), 140),
    }
}

/// Текст из результата инструмента (строка или массив блоков).
pub fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text_of).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(o) => o.get("text").map(text_of).or_else(|| o.get("content").map(text_of)).unwrap_or_default(),
        _ => String::new(),
    }
}

fn limit_label(key: &str, minutes: Option<i64>) -> String {
    if let Some(m) = minutes {
        return match m {
            300 => "5 часов".into(),
            10080 => "Неделя".into(),
            1440 => "Сутки".into(),
            m if m % 1440 == 0 => format!("{} дн.", m / 1440),
            m if m % 60 == 0 => format!("{} ч", m / 60),
            m => format!("{m} мин"),
        };
    }
    let k = key.to_lowercase();
    let base = if k.contains("five_hour") || k.contains("5h") || k.contains("session") {
        "5 часов"
    } else if k.contains("seven_day") || k.contains("week") {
        "Неделя"
    } else if k.contains("day") || k.contains("daily") {
        "Сутки"
    } else {
        return key.replace('_', " ");
    };
    let mut s = base.to_string();
    for m in ["opus", "sonnet", "fable", "pro", "flash"] {
        if k.contains(m) {
            s.push_str(&format!(" · {}", m[..1].to_uppercase() + &m[1..]));
        }
    }
    s
}

fn parse_time(v: Option<&Value>) -> Option<DateTime<Utc>> {
    match v? {
        Value::String(s) => DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc)),
        Value::Number(n) => {
            let x = n.as_i64()?;
            // секунды или миллисекунды
            let secs = if x > 10_000_000_000 { x / 1000 } else { x };
            DateTime::from_timestamp(secs, 0)
        }
        _ => None,
    }
}

/// Ищет в JSON окна лимитов: объекты с процентом использования и временем сброса.
/// Форматы у CLI разные, поэтому разбор общий.
pub fn find_limits(v: &Value) -> Vec<Limit> {
    let mut out = Vec::new();
    walk_limits("", v, &mut out, 0);
    out
}

fn walk_limits(key: &str, v: &Value, out: &mut Vec<Limit>, depth: usize) {
    if depth > 6 {
        return;
    }
    match v {
        Value::Object(map) => {
            let pct = ["used_percent", "usedPercent", "percent_used", "percentUsed", "utilization", "usage_percent", "usedPct"]
                .iter()
                .find_map(|k| map.get(*k).and_then(Value::as_f64));
            if let Some(p) = pct {
                let fraction_field = map.contains_key("utilization") && p <= 1.0 && !map.contains_key("usedPercent");
                let used = if fraction_field && p.fract() != 0.0 { p * 100.0 } else { p };
                let minutes = ["windowDurationMins", "window_minutes", "windowMinutes"].iter().find_map(|k| map.get(*k).and_then(Value::as_i64));
                let reset = ["resets_at", "resetsAt", "reset_at", "resetAt", "resetTime", "reset_time"].iter().find_map(|k| parse_time(map.get(*k)));
                let name = map.get("label").or(map.get("name")).and_then(Value::as_str).unwrap_or(key);
                out.push(Limit { label: limit_label(name, minutes), used_pct: used as f32, resets_at: reset });
                return;
            }
            for (k, x) in map {
                walk_limits(k, x, out, depth + 1);
            }
        }
        Value::Array(a) => {
            for x in a {
                walk_limits(key, x, out, depth + 1);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn system_prompt_keeps_the_file_instructions() {
        // Язык ответов проверяет i18n::tests (общая глобальная настройка).
        assert!(system_prompt().starts_with(SHOW_FILES_PROMPT));
        assert!(SHOW_FILES_PROMPT.contains("[[replies:"));
    }

    #[test]
    fn base64_and_files() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(files_in(&json!({"files": ["/a/x.jpg", {"path": "/b/y.png"}]})), vec!["/a/x.jpg", "/b/y.png"]);
        assert_eq!(files_in(&json!({"file_path": "/a/notes.md"})), Vec::<String>::new());
        assert_eq!(files_in(&json!({"file_path": "/a/pic.PNG"})), vec!["/a/pic.PNG"]);
    }

    #[test]
    fn parses_plans() {
        let p = plan_from(&[json!({"content": "Первый", "status": "completed"}), json!({"step": "Второй", "status": "inProgress"}), json!({"text": "Третий"}), json!({"content": " "})]);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].status, PlanStatus::Done);
        assert_eq!(p[1].status, PlanStatus::InProgress);
        assert_eq!(p[2].status, PlanStatus::Pending);
        assert_eq!(PlanStatus::parse("in_progress"), PlanStatus::InProgress);
    }

    #[test]
    fn finds_codex_style_limits() {
        let v = json!({"rateLimits": {"primary": {"usedPercent": 37, "windowDurationMins": 300, "resetsAt": 1797110000},
                                       "secondary": {"usedPercent": 5, "windowDurationMins": 10080, "resetsAt": null}}});
        let l = find_limits(&v);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].label, "5 часов");
        assert_eq!(l[0].used_pct, 37.0);
        assert!(l[0].resets_at.is_some());
        assert_eq!(l[1].label, "Неделя");
    }

    #[test]
    fn native_modes_per_provider_and_normalization() {
        assert_eq!(Mode::for_provider(Provider::Claude).len(), 5);
        assert_eq!(Mode::for_provider(Provider::Codex).len(), 4);
        assert_eq!(Mode::for_provider(Provider::Gemini).len(), 5);
        // При переходе на Codex режимы переводятся в родные Codex-варианты.
        assert_eq!(Mode::Auto.normalize_for(Provider::Codex), Mode::CodexApproveForMe);
        assert_eq!(Mode::Bypass.normalize_for(Provider::Codex), Mode::CodexFullAccess);
        assert_eq!(Mode::Ask.normalize_for(Provider::Codex), Mode::CodexWorkspace);
        assert_eq!(Mode::Plan.normalize_for(Provider::Codex), Mode::CodexReadOnly);
        // И обратно на Claude/Gemini.
        assert_eq!(Mode::CodexApproveForMe.normalize_for(Provider::Gemini), Mode::Auto);
        assert_eq!(Mode::CodexFullAccess.normalize_for(Provider::Claude), Mode::Bypass);
        // Совместимость с iOS (только 4 базовых варианта).
        for m in [Mode::Ask, Mode::Edits, Mode::Auto, Mode::Plan, Mode::Bypass, Mode::CodexWorkspace, Mode::CodexApproveForMe, Mode::CodexFullAccess, Mode::CodexReadOnly] {
            assert!(matches!(m.remote_compat(), Mode::Ask | Mode::Edits | Mode::Auto | Mode::Plan));
        }
        // Подписи у провайдеров разные (родные).
        assert_ne!(Mode::Auto.label_for(Provider::Claude), Mode::Auto.label_for(Provider::Gemini));
        assert_ne!(Mode::Auto.label_for(Provider::Claude), Mode::CodexApproveForMe.label_for(Provider::Codex));
    }

    #[test]
    fn finds_claude_style_limits() {
        let v = json!({"five_hour": {"utilization": 42.0, "resets_at": "2026-12-13T03:10:00Z"},
                       "seven_day": {"utilization": 3.0, "resets_at": null}, "seven_day_opus": null});
        let l = find_limits(&v);
        assert_eq!(l.len(), 2);
        assert!(l.iter().any(|x| x.label == "5 часов" && x.used_pct == 42.0 && x.resets_at.is_some()));
        assert!(l.iter().any(|x| x.label == "Неделя"));
    }

    #[test]
    fn reply_tag_is_split_from_text_and_hidden_while_streaming() {
        let (t, o) = split_reply_tag("Делаем?\n\n[[replies: Да, делай | Нет, не надо]]");
        assert_eq!(t, "Делаем?");
        assert_eq!(o, vec!["Да, делай", "Нет, не надо"]);
        // три варианта обрезаются до двух
        assert_eq!(split_reply_tag("?\n[[replies: a | b | c]]").1.len(), 2);
        // поток: тег не дописан
        assert_eq!(split_reply_tag("Делаем?\n[[replies: Да, дел"), ("Делаем?".to_string(), vec![]));
        assert_eq!(split_reply_tag("Делаем?\n[[rep"), ("Делаем?".to_string(), vec![]));
        // обычный текст не трогаем
        assert_eq!(split_reply_tag("массив [1, 2]").0, "массив [1, 2]");
        assert_eq!(split_reply_tag("текст [").0, "текст [");
        // упоминание строки в середине сообщения и в коде ничего не отрезает
        let talk = "Добавь строку `[[replies: … | …]]` в конец, а дальше идёт ещё текст.";
        assert_eq!(split_reply_tag(talk), (talk.to_string(), vec![]));
        let talk2 = "Агент дописывает\n[[replies: a | b]]\nи ещё текст после";
        assert_eq!(split_reply_tag(talk2).0, talk2);
        // пустые варианты не считаются
        assert!(split_reply_tag("?\n[[replies: … | …]]").1.is_empty());
    }
}
