//! Состояние приложения и логика: чаты, пулы аккаунтов, агенты, события от CLI.
//!
//! Аккаунты одного провайдера работают как один пул: чат идёт на одном
//! аккаунте, а когда у него кончается лимит, следующий запрос сам уходит на
//! другой аккаунт того же провайдера вместе с историей.

use crate::config::{Account, Config, Node, Provider};
pub use crate::config::Pick;
use crate::proto::{self, proc::Proc, AccountStatus, Agent, AgentEvent, ApprovalReq, AskReq, Limit, Mode, ModelInfo, Sink, StartOpts};
use crate::store::{self, Meta, Msg, Part, Segment, Session, ToolStatus};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

pub use crate::store::is_limit_error;

const LIMITS_EVERY: Duration = Duration::from_secs(300);
/// Аккаунты, которые сейчас ведут чаты, обновляем чаще.
const LIMITS_EVERY_ACTIVE: Duration = Duration::from_secs(60);
/// Сколько сообщений показывать за раз в длинном чате.
pub const PAGE: usize = 80;
/// Лимит считаем исчерпанным с этого процента.
const FULL: f32 = 99.0;

/// Сообщение, поставленное в очередь во время работы агента.
#[derive(Debug, Clone)]
pub struct QueuedMsg {
    pub id: String,
    pub text: String,
    pub files: Vec<PathBuf>,
    pub at: DateTime<Utc>,
    /// Служебное сообщение (например, автоподхват вывода мини-терминала) — не показываем пузырём пользователя.
    pub silent: bool,
}

/// Активный запуск shell-команды из блока кода в встроенном мини-терминале.
pub struct ActiveCmd {
    pub chat_id: String,
    pub key: String,
    pub cmd: String,
    pub pty: crate::pty::PtyRun,
    /// Нужно отдать фокус терминалу при следующей отрисовке (сразу после запуска).
    pub focus_pending: bool,
    pub was_pwd: bool,
    pub interrupted: bool,
    pub handed_off: bool,
    /// Терминал уже отрисован хотя бы раз (для разового показа на экране).
    pub shown_once: bool,
}

/// Открытый (загруженный) чат и его агент.
pub struct Live {
    pub s: Session,
    pub agent: Option<Box<dyn Agent>>,
    /// Аккаунт, под которым запущен агент.
    pub agent_account: Option<String>,
    pub running: bool,
    /// Claude продолжил работу сам после завершения фоновой задачи.
    background_turn: bool,
    pub approvals: Vec<ApprovalReq>,
    /// Вопросы агента, ждущие ответа.
    pub asks: Vec<AskReq>,
    /// Быстрые ответы на вопрос агента в конце последнего сообщения (служебная строка `[[replies: …]]`).
    pub chips: Vec<String>,
    /// Сообщения, ждущие окончания текущего хода (или отправки сразу по прерыванию).
    pub queue: Vec<QueuedMsg>,
    /// Прерываем текущий ход специально, чтобы сразу отправить первое сообщение из очереди.
    pub interrupt_for_queue: bool,
    /// Пользователь нажал «Стоп»: после остановки очередь не запускаем автоматически.
    pub stopped_by_user: bool,
    pub context: Option<(u64, u64)>,
    pub restart_needed: bool,
    /// Сколько раз подряд этот ответ уже переносили на другой аккаунт.
    pub retries: u8,
    /// Ответ уже переносили на другую модель из-за «модель недоступна».
    pub model_retried: bool,
    /// С какого сообщения показывать переписку (длинные чаты — порциями).
    pub show_from: usize,
    /// Размышления последнего шага, если прошлая попытка оборвалась и её убрали из ленты
    /// (автопереключение аккаунта/модели или повтор) — передадутся следующему агенту.
    pub pending_thought_handoff: Option<(String, String)>,
    /// Последний служебный промпт (например, автоподхват вывода мини-терминала),
    /// если текущий ход был запущен без нового пузыря пользователя.
    pub last_silent_prompt: Option<String>,
    /// Пользователь выбрал другую модель/режим прямо в этом открытом чате (применится при следующей отправке).
    pub pending_pick: Option<Pick>,
    /// Номер запуска агента: события от прежних (уже закрытых) процессов
    /// приходят с другим номером и отбрасываются.
    pub gen: u64,
}

#[derive(Default)]
pub struct LoginState {
    pub proc: Option<Proc>,
    pub lines: Vec<String>,
    pub url: Option<String>,
    pub done: Option<bool>,
    pub code: String,
}

#[derive(Default)]
pub struct AccState {
    pub status: AccountStatus,
    pub catalog: Vec<ModelInfo>,
    pub limits: Vec<Limit>,
    pub limits_at: Option<Instant>,
    pub probing: bool,
    pub login: Option<LoginState>,
    /// Аккаунт упёрся в лимит (по ошибке от CLI) — не трогаем до этого времени.
    pub blocked_until: Option<DateTime<Utc>>,
}

/// Неотправленный черновик сообщения и его вложений для конкретного чата.
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ComposerDraft {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<PathBuf>,
}

/// Черновик ответа на один вопрос агента.
#[derive(Default, Clone)]
pub struct Draft {
    pub sel: Vec<String>,
    pub text: String,
    /// Строка под клавиатурным курсором (стрелки вверх/вниз, Enter — выбрать).
    pub cur: usize,
    /// Открыта строка «Другое…» для своего ответа.
    pub editing: bool,
}

/// Узел «Без папки»: чаты без рабочей папки (у каждого своя временная папка).
pub use crate::config::NO_FOLDER;

/// Окно-диалог для дерева папок.
pub enum TreeDlg {
    NewDiskFolder { parent: String, name: String },
    /// Импорт разговоров Claude Code этой папки.
    Import { node: String, folder: PathBuf, list: Vec<crate::import::ClaudeSession>, imported: Vec<String> },
    DeleteChat { folder: PathBuf, id: String, title: String },
}

/// Правка сообщения пользователя на месте.
pub struct Editing {
    pub chat: String,
    /// Номер сообщения в переписке.
    pub idx: usize,
    pub text: String,
    /// Откатить и файлы проекта (Claude Code).
    pub rollback: bool,
    /// Первый кадр: нужно взять фокус.
    pub fresh: bool,
}

/// Что переименовывается на месте в левой панели.
#[derive(Clone, PartialEq)]
pub enum NameTarget {
    Node(String),
    Account(String),
}

/// Переименование папки, группы или аккаунта прямо в строке слева.
pub struct NameEdit {
    pub target: NameTarget,
    pub text: String,
    pub focus_tries: u8,
    pub selected: bool,
}

/// Переименование чата на месте.
pub struct Renaming {
    pub folder: PathBuf,
    pub id: String,
    pub text: String,
    /// Правится в строке левой панели (а не в шапке чата).
    pub in_tree: bool,
    /// Если правится в дереве — именно в блоке «Закреплённые» (а не в папке).
    pub in_pinned: bool,
    /// Сколько кадров ещё просить фокус (меню, из которого начали, может его перехватить).
    pub focus_tries: u8,
    /// Весь текст уже выделен.
    pub selected: bool,
}

pub struct App {
    pub cfg: Config,
    pub md: egui_commonmark::CommonMarkCache,
    pub chats: HashMap<PathBuf, (Instant, Vec<Meta>)>,
    /// Выбранный узел дерева.
    pub selected: Option<String>,
    pub open: Option<String>,
    pub live: HashMap<String, Live>,
    pub accounts: HashMap<String, AccState>,
    pub tx: Sender<(String, AgentEvent)>,
    pub rx: Receiver<(String, AgentEvent)>,
    pub ctx: egui::Context,
    pub composer: String,
    /// Черновики поля ввода и вложений по id чата ("" — новый чат).
    pub composer_drafts: HashMap<String, ComposerDraft>,
    /// Команды и навыки каждого агента (для подсказки по «/»).
    pub commands: HashMap<Provider, Vec<(String, String)>>,
    /// Личные навыки пользователя (`SKILL.md`), синхронизированные между всеми провайдерами.
    pub user_skills: Vec<(String, String)>,
    /// Какая строка подсказки выбрана.
    pub cmd_sel: usize,
    /// Черновики ответов на вопросы агентов (ключ — id запроса).
    pub ask_drafts: HashMap<String, Vec<Draft>>,
    /// Вопросы агента, к которым чат уже прокручивался (чтобы не дёргать прокрутку каждый кадр).
    pub ask_seen: HashSet<String>,
    /// Выбор для нового чата.
    pub pick: Pick,
    pub scroll_to_bottom: bool,
    /// Прокрутить левую панель к этому узлу (только что созданному).
    pub scroll_to_node: Option<String>,
    // окна и состояние интерфейса
    pub dlg_tree: Option<TreeDlg>,
    /// Папка, группа или аккаунт, название которых сейчас правится в строке слева.
    pub name_edit: Option<NameEdit>,
    /// Папка (узел дерева) для нового чата; None — «Без папки».
    pub draft_folder: Option<String>,
    /// Сообщение пользователя, которое сейчас правится на месте.
    pub editing: Option<Editing>,
    /// Чат, название которого сейчас правится на месте (шапка или дерево слева).
    pub renaming: Option<Renaming>,
    pub dlg_login: Option<String>,
    pub expanded_tools: HashSet<String>,
    pub expanded: HashSet<String>,
    pub limits_details: HashSet<Provider>,
    /// Перетаскивание: где схватили строку (смещение от её угла) и её размер —
    /// чтобы поднятая карточка совпадала со строкой.
    pub drag_grab: Option<(egui::Vec2, egui::Vec2)>,
    /// Файлы, приложенные к следующему сообщению.
    pub attachments: Vec<PathBuf>,
    pub toast: Option<(String, Instant)>,
    /// Низ по центру области чата (над кнопкой «вниз») и номер кадра, когда он записан: от этой точки встаёт всплывашка.
    pub toast_at: Option<(egui::Pos2, u64)>,
    /// Листание своих прошлых сообщений стрелками в поле ввода, как в терминале.
    pub input_hist: Option<InputHist>,
    pub last_tick: Instant,
    pub settings: crate::ui::settings::SettingsState,
    pub picker: Option<crate::ui::picker::FilePicker>,
    pub viewer: crate::ui::viewer::FileViewer,
    /// Состояние открытых файлов/видео по id чата ("" — новый чат), чтобы при переключении чата просмотрщик не утекал в другой чат.
    pub chat_viewers: HashMap<String, crate::ui::viewer::FileViewer>,
    /// Встроенный сервер удалённого доступа (iPhone / Tailscale / LAN).
    pub remote: Option<crate::remote::RemoteServer>,
    pub remote_err: Option<String>,
    pub remote_tx: Sender<crate::remote::RemoteCmd>,
    pub remote_rx: Receiver<crate::remote::RemoteCmd>,
    pub notifier: crate::notify::Notifier,
    pub window_focused: bool,
    pub last_remote_sync: Instant,
    pub remote_dirty_chats: HashSet<String>,
    pub remote_snapshot_dirty: bool,
    pub remote_host_cache: Option<RemoteHostCache>,
    /// Живые мини-терминалы, запущенные пользователем из блоков кода (ключ `"{chat_id}:{block_key}"`).
    pub active_cmds: HashMap<String, ActiveCmd>,
    /// Чаты, для которых сейчас в фоне генерируется осмысленное название (как в Claude).
    pub title_in_flight: HashSet<String>,
    /// Подсказка следующего сообщения и быстрые ответы для чата (после его последнего ответа).
    pub suggest: Option<Suggest>,
    /// Чаты, для которых подсказка сейчас генерируется.
    pub suggest_in_flight: HashSet<String>,
    /// Диктовка голосом: запись микрофона и локальное распознавание.
    pub dictation: crate::dictation::Dictation,
    /// Карточка вариантов под сообщением скрыта: (чат, число сообщений на тот момент).
    pub reply_dismissed: Option<(String, usize)>,
    /// Цитата из выделенного в чате текста: панель над выделением и мини-поле ответа.
    pub quote: Option<crate::ui::quote::QuoteUi>,
    /// Диктовка идёт в поле ответа на цитату, а не в основное поле ввода.
    pub quote_dictating: bool,
    /// Строка под клавиатурным курсором в карточке вариантов.
    pub reply_cur: usize,
    /// Строка «Другое…» в карточке вариантов открыта для ввода своего ответа: введённый текст.
    pub reply_other: Option<String>,
}

/// Подсказка следующего сообщения пользователя и варианты ответа на вопрос агента.
#[derive(Debug, Clone, Default)]
pub struct InputHist {
    pub chat: String,
    /// 0 — самое новое сообщение пользователя, дальше в прошлое.
    pub pos: usize,
    /// Что было в поле до начала листания: вернётся, когда дойдём «вниз» до конца.
    pub draft: String,
    /// Текст, который подставили; если в поле стало другое, листание сбрасывается.
    pub shown: String,
}

pub struct Suggest {
    pub chat: String,
    /// Серый текст в пустом поле ввода: Tab или → вставляет его.
    pub text: Option<String>,
}

/// Варианты ответа, которые агент перечислил списком в конце сообщения («Выбери: 1. … 2. …»).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyOptions {
    pub question: String,
    /// (то, что отправится в чат, пояснение)
    pub options: Vec<(String, String)>,
    /// Сколько первых строк сообщения остаётся, когда вопрос и список показаны карточкой.
    pub keep_lines: usize,
}

pub type RemoteHostCache = (String, Vec<(String, String)>, Instant);

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::ui::theme::install(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let cfg = Config::load();
        crate::i18n::set_lang(crate::i18n::Lang::from_code(&cfg.language));
        crate::i18n::set_reply_lang(&cfg.reply_language);
        let (tx, rx) = mpsc::channel();
        let (remote_tx, remote_rx) = mpsc::channel();
        let provider = cfg.accounts.first().map(|a| a.provider).unwrap_or(Provider::Claude);
        let mut pick = cfg.last_pick.clone().unwrap_or(Pick {
            provider,
            model: None,
            effort: None,
            mode: Mode::Ask.normalize_for(provider),
            ultra: false,
            fast: false,
        });
        if cfg.provider_modes.contains_key(pick.provider.cli()) {
            pick.mode = provider_default_mode(&cfg, pick.provider);
        }
        let composer_drafts = load_drafts();
        let init_draft = composer_drafts.get("").cloned().unwrap_or_default();
        let user_skills = crate::mcp::local_user_skills(&cfg.accounts);
        let mut commands: HashMap<Provider, Vec<(String, String)>> = Provider::ALL.iter().map(|p| (*p, load_commands(*p))).collect();
        for list in commands.values_mut() {
            merge_skills_into(list, &user_skills);
        }
        let mut app = App {
            md: egui_commonmark::CommonMarkCache::default(),
            chats: HashMap::new(),
            selected: None,
            open: None,
            live: HashMap::new(),
            accounts: HashMap::new(),
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            composer: init_draft.text,
            composer_drafts,
            commands,
            user_skills,
            cmd_sel: 0,
            ask_drafts: HashMap::new(),
            ask_seen: HashSet::new(),
            pick,
            scroll_to_bottom: false,
            scroll_to_node: None,
            dlg_tree: None,
            name_edit: None,
            draft_folder: None,
            editing: None,
            renaming: None,
            dlg_login: None,
            expanded_tools: Default::default(),
            expanded: Default::default(),
            limits_details: Default::default(),
            drag_grab: None,
            attachments: init_draft.attachments,
            toast: None,
            toast_at: None,
            input_hist: None,
            last_tick: Instant::now(),
            settings: crate::ui::settings::SettingsState::new(),
            picker: None,
            viewer: crate::ui::viewer::FileViewer::default(),
            chat_viewers: HashMap::new(),
            remote: None,
            remote_err: None,
            remote_tx,
            remote_rx,
            notifier: crate::notify::Notifier::new(),
            window_focused: true,
            last_remote_sync: Instant::now(),
            remote_dirty_chats: HashSet::new(),
            remote_snapshot_dirty: true,
            remote_host_cache: None,
            active_cmds: HashMap::new(),
            title_in_flight: HashSet::new(),
            suggest: None,
            suggest_in_flight: HashSet::new(),
            dictation: Default::default(),
            reply_dismissed: None,
            quote: None,
            quote_dictating: false,
            reply_cur: 0,
            reply_other: None,
            cfg,
        };
        for a in app.cfg.accounts.clone() {
            let st = app.accounts.entry(a.id.clone()).or_default();
            st.catalog = load_catalog(&a.id);
            app.probe(&a.id);
        }
        // Автосинхронизация пользовательских MCP-серверов и личных навыков (SKILL.md)
        // между всеми аккаунтами и провайдерами (Claude, GPT, Gemini).
        {
            let accs = app.cfg.accounts.clone();
            let excl = app.cfg.mcp_excluded.clone();
            let dsink = app.sink(crate::dictation::SINK_KEY);
            app.dictation.warmup(&dsink);
            let sink = app.sink("mcp-sync:");
            std::thread::spawn(move || {
                let res = crate::mcp::auto_sync_accounts(&accs, &excl);
                let ok_mcp = res.iter().filter(|(_, r)| r.is_ok()).count();
                let (ok_skills, skills) = crate::mcp::sync_user_skills(&accs);
                if !skills.is_empty() {
                    sink.send(AgentEvent::Commands(skills));
                }
                if ok_mcp > 0 || ok_skills > 0 {
                    sink.send(AgentEvent::Notice((ok_mcp + ok_skills).to_string()));
                }
            });
        }
        app.fix_pick();
        if app.cfg.remote.enabled {
            app.start_remote();
        }
        app
    }

    pub fn sink(&self, key: &str) -> Sink {
        Sink { tx: self.tx.clone(), ctx: self.ctx.clone(), key: key.to_string() }
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    pub fn save_cfg(&mut self) {
        let _ = self.cfg.save();
        self.sync_remote_roots();
        self.remote_snapshot_dirty = true;
    }

    // ---------- удалённый доступ и уведомления ----------

    pub fn start_remote(&mut self) {
        self.stop_remote();
        let bind = if self.cfg.remote.bind.trim().is_empty() {
            "0.0.0.0".to_string()
        } else {
            self.cfg.remote.bind.trim().to_string()
        };
        let port = if self.cfg.remote.port == 0 { 8787 } else { self.cfg.remote.port };
        let tunnel_secret = if self.cfg.remote.tunnel {
            if crate::remote::tunnel::parse_hex_32(&self.cfg.remote.tunnel_secret).is_none() {
                self.cfg.remote.tunnel_secret = crate::remote::tunnel::generate_tunnel_secret_hex();
                let _ = self.cfg.save();
            }
            Some(self.cfg.remote.tunnel_secret.clone())
        } else {
            None
        };
        let (_, hosts) = self.detected_remote_hosts();
        let lan_urls: Vec<String> = hosts
            .into_iter()
            .map(|(_, ip)| format!("http://{ip}:{port}"))
            .collect();
        match crate::remote::RemoteServer::start_with_tunnel(
            &bind,
            port,
            self.cfg.remote.devices.clone(),
            self.remote_tx.clone(),
            self.ctx.clone(),
            tunnel_secret,
            lan_urls,
        ) {
            Ok(srv) => {
                self.remote = Some(srv);
                self.remote_err = None;
                self.sync_remote_roots();
                self.publish_remote_snapshot();
            }
            Err(e) => {
                self.remote = None;
                self.remote_err = Some(e);
            }
        }
    }

    pub fn stop_remote(&mut self) {
        if let Some(srv) = self.remote.take() {
            srv.stop();
        }
        self.remote_err = None;
    }

    pub fn sync_remote_roots(&self) {
        let Some(srv) = self.remote.as_ref() else { return };
        let mut roots = Vec::new();
        fn walk(nodes: &[Node], out: &mut Vec<PathBuf>) {
            for n in nodes {
                if let Some(p) = &n.path {
                    out.push(p.clone());
                }
                walk(&n.children, out);
            }
        }
        walk(&self.cfg.tree, &mut roots);
        let scratch = scratch_root();
        let _ = std::fs::create_dir_all(&scratch);
        roots.push(scratch);
        let uploads = crate::config::data_dir().join("remote-uploads");
        let _ = std::fs::create_dir_all(&uploads);
        roots.push(uploads);
        let pasted = crate::config::data_dir().join("pasted");
        let _ = std::fs::create_dir_all(&pasted);
        roots.push(pasted);
        srv.sync_allowed_roots(roots);
    }

    pub fn detected_remote_hosts(&mut self) -> (String, Vec<(String, String)>) {
        let fresh = self.remote_host_cache.as_ref().is_some_and(|(_, _, t)| t.elapsed() < Duration::from_secs(30));
        if !fresh {
            let (best, list) = crate::remote::detect_best_host();
            self.remote_host_cache = Some((best, list, Instant::now()));
        }
        let (b, l, _) = self.remote_host_cache.as_ref().unwrap();
        (b.clone(), l.clone())
    }

    pub fn remote_base_url(&mut self) -> String {
        let custom = self.cfg.remote.public_url.trim().trim_end_matches('/').to_string();
        if !custom.is_empty() {
            return custom;
        }
        if let Some(tunnel_url) = self.remote.as_ref().and_then(|s| s.tunnel_url()) {
            return tunnel_url;
        }
        let (best, _) = self.detected_remote_hosts();
        let port = self.remote.as_ref().map(|s| s.local_addr().port()).unwrap_or(self.cfg.remote.port);
        format!("http://{best}:{port}")
    }

    pub fn revoke_remote_device(&mut self, device_id: &str) {
        self.cfg.remote.devices.retain(|d| d.id != device_id);
        let _ = self.cfg.save();
        if let Some(srv) = self.remote.as_ref() {
            srv.sync_devices(self.cfg.remote.devices.clone());
        }
    }

    pub fn revoke_all_remote_devices(&mut self) {
        self.cfg.remote.devices.clear();
        let _ = self.cfg.save();
        if let Some(srv) = self.remote.as_ref() {
            srv.sync_devices(vec![]);
        }
    }

    fn build_remote_chat_meta(&self, folder: &Path, m: &Meta) -> crate::remote::RemoteChatMeta {
        let live = self.live.get(&m.id);
        crate::remote::RemoteChatMeta {
            id: m.id.clone(),
            folder: folder.to_string_lossy().into_owned(),
            title: live.map(|l| l.s.title.clone()).unwrap_or_else(|| m.title.clone()),
            updated_at: live.map(|l| l.s.updated_at).unwrap_or(m.updated_at),
            provider: live.and_then(|l| l.s.provider).or(m.provider),
            running: live.is_some_and(|l| l.running),
            pending_approvals: live.map(|l| l.approvals.len()).unwrap_or(0),
            pending_asks: live.map(|l| l.asks.len()).unwrap_or(0),
            titling: self.title_in_flight.contains(&m.id),
        }
    }

    fn build_remote_nodes(&mut self, nodes: &[Node]) -> Vec<crate::remote::RemoteNode> {
        nodes
            .iter()
            .map(|n| {
                let chats = match &n.path {
                    Some(p) => self.chats_of(p).iter().map(|m| self.build_remote_chat_meta(p, m)).collect(),
                    None => vec![],
                };
                crate::remote::RemoteNode {
                    id: n.id.clone(),
                    name: n.name.clone(),
                    path: n.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    chats,
                    children: self.build_remote_nodes(&n.children),
                }
            })
            .collect()
    }

    fn build_remote_snapshot(&mut self) -> crate::remote::RemoteSnapshot {
        let tree_src = self.cfg.tree.clone();
        let tree = self.build_remote_nodes(&tree_src);
        let no_folder_chats = scratch_chats().iter().map(|(f, m)| self.build_remote_chat_meta(f, m)).collect();
        let mut pinned = Vec::new();
        for p in self.cfg.pinned.clone() {
            if let Some(m) = self.chats_of(&p.folder).into_iter().find(|m| m.id == p.id) {
                pinned.push(self.build_remote_chat_meta(&p.folder, &m));
            }
        }
        let mut catalogs = HashMap::new();
        let mut limits = Vec::new();
        for prov in Provider::ALL {
            let cat = self.catalog(prov);
            if !cat.is_empty() {
                catalogs.insert(prov, cat);
            }
            let pool = self.pool(prov);
            if !pool.is_empty() {
                let accs = pool
                    .iter()
                    .map(|a| {
                        let st = self.accounts.get(&a.id);
                        crate::remote::RemoteAccountLimit {
                            id: a.id.clone(),
                            label: a.label.clone(),
                            logged_in: st.and_then(|s| s.status.logged_in),
                            who: st.and_then(|s| s.status.who.clone()),
                            plan: st.and_then(|s| s.status.plan.clone()),
                            exhausted: self.exhausted(a, None).is_some(),
                            exhausted_third_party: self.exhausted(a, Some("claude")).is_some(),
                            limits: st
                                .map(|s| {
                                    s.limits
                                        .iter()
                                        .map(|l| crate::remote::RemoteLimit { label: l.label.clone(), used_pct: l.used_pct, resets_at: l.resets_at })
                                        .collect()
                                })
                                .unwrap_or_default(),
                        }
                    })
                    .collect();
                limits.push(crate::remote::RemoteProviderLimits { provider: prov, accounts: accs });
            }
        }
        let mut remote_pick = self.current_pick();
        remote_pick.mode = remote_pick.mode.remote_compat();
        let modes = Provider::ALL
            .iter()
            .map(|&p| {
                let options = Mode::for_provider(p).iter().map(|&m| crate::remote::RemoteMode { id: m, label: m.label_for(p).to_string(), hint: m.hint_for(p).to_string() }).collect();
                (p, crate::remote::RemoteModes { default: self.mode_for_provider(p), options })
            })
            .collect();
        let catalog_main = Provider::ALL.iter().map(|&p| (p, self.split_models(p).0.into_iter().map(|m| m.id).collect())).collect();
        crate::remote::RemoteSnapshot {
            new_chat_pick: Some(self.pick.clone()),
            modes,
            catalog_main,
            prompt_suggestions: self.cfg.prompt_suggestions,
            server_name: std::env::var("MY_AGENTS_TITLE").unwrap_or_else(|_| "My Agents".into()),
            tree,
            no_folder_chats,
            pinned,
            open_chat: self.open.clone(),
            pick: remote_pick,
            catalogs,
            limits,
        }
    }

    fn build_remote_chat_detail(&self, id: &str) -> Option<crate::remote::RemoteChatDetail> {
        let l = self.live.get(id)?;
        // Выбранное, но ещё не отправленное (модель, режим) телефон должен видеть сразу.
        let pick = self.chat_pick(l);
        let mut messages = l.s.messages.clone();
        // Телефон показывает у инструментов только 1 строку detail и первые 30 строк output:
        // обрезаем лишнее перед отправкой по сети, чтобы живые обновления не тащили мегабайты.
        for msg in &mut messages {
            if let Msg::Assistant { parts, .. } = msg {
                for part in parts {
                    if let Part::Tool { detail, output, .. } = part {
                        if detail.len() > 600 {
                            *detail = trim_remote_text(detail, 1, 600);
                        }
                        if output.len() > 4000 || output.lines().nth(30).is_some() {
                            *output = trim_remote_text(output, 30, 4000);
                        }
                    }
                }
            }
        }
        // Служебную строку быстрых ответов телефон не должен видеть и пока ответ ещё идёт.
        if let Some(Msg::Assistant { parts, done: false, .. }) = messages.last_mut() {
            if let Some(Part::Text { text, .. }) = parts.iter_mut().rev().find(|p| matches!(p, Part::Text { .. })) {
                *text = proto::split_reply_tag(text).0;
            }
        }
        Some(crate::remote::RemoteChatDetail {
            id: l.s.id.clone(),
            folder: l.s.folder.to_string_lossy().into_owned(),
            title: l.s.title.clone(),
            provider: Some(pick.provider),
            model: pick.model.clone(),
            effort: pick.effort.clone(),
            mode: pick.mode.remote_compat(),
            native_mode: Some(pick.mode),
            ultra: pick.ultra,
            fast: pick.fast,
            running: l.running,
            can_steer: self.can_steer_chat(id),
            interrupt_for_queue: l.interrupt_for_queue,
            context: l.context.or(l.s.context),
            reply_chips: chips_of(l).unwrap_or_default(),
            reply_options: options_of(l).map(|o| crate::remote::RemoteReplyOptions {
                question: o.question,
                options: o.options.into_iter().map(|(value, note)| crate::remote::RemoteReplyOption { value, note }).collect(),
                keep_lines: o.keep_lines,
            }),
            messages,
            queue: l
                .queue
                .iter()
                .filter(|q| !q.silent)
                .map(|q| crate::remote::RemoteQueuedMsg {
                    id: q.id.clone(),
                    text: q.text.clone(),
                    files: q.files.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
                    at: q.at,
                })
                .collect(),
            approvals: l
                .approvals
                .iter()
                .enumerate()
                .map(|(i, a)| crate::remote::RemoteApproval {
                    index: i,
                    title: a.title.clone(),
                    detail: a.detail.clone(),
                    description: a.raw.get("input").and_then(|i| i.get("description")).and_then(|d| d.as_str()).unwrap_or_default().trim().to_string(),
                    options: a
                        .options
                        .iter()
                        .map(|o| crate::remote::RemoteApprovalOption {
                            id: o.id.clone(),
                            label: o.label.clone(),
                            kind: match o.kind {
                                proto::OptKind::Allow => "allow".into(),
                                proto::OptKind::AllowAlways => "allow_always".into(),
                                proto::OptKind::Deny => "deny".into(),
                            },
                        })
                        .collect(),
                })
                .collect(),
            asks: l
                .asks
                .iter()
                .enumerate()
                .map(|(i, a)| crate::remote::RemoteAsk {
                    index: i,
                    title: a.title.clone(),
                    detail: a.detail.clone(),
                    questions: a
                        .questions
                        .iter()
                        .map(|q| crate::remote::RemoteAskQuestion {
                            id: q.id.clone(),
                            header: q.header.clone(),
                            question: q.question.clone(),
                            options: q
                                .options
                                .iter()
                                .map(|(label, description)| crate::remote::RemoteAskOption { label: label.clone(), description: description.clone() })
                                .collect(),
                            multi: q.multi,
                            other: q.other,
                            secret: q.secret,
                        })
                        .collect(),
                })
                .collect(),
        })
    }

    fn publish_remote_snapshot(&mut self) {
        if self.remote.is_none() {
            return;
        }
        let snap = self.build_remote_snapshot();
        if let Some(srv) = self.remote.as_ref() {
            srv.publish_snapshot(snap);
        }
        self.remote_snapshot_dirty = false;
    }

    fn publish_remote_chat(&self, id: &str) {
        let Some(srv) = self.remote.as_ref() else { return };
        if let Some(detail) = self.build_remote_chat_detail(id) {
            srv.publish_chat(detail);
        }
    }

    /// Немедленно отправляет накопленные изменения на телефон (при действиях пользователя на ПК).
    pub fn flush_remote_now(&mut self) {
        if self.remote.is_none() {
            return;
        }
        let dirty: Vec<String> = self.remote_dirty_chats.drain().collect();
        for cid in dirty {
            self.publish_remote_chat(&cid);
        }
        if self.remote_snapshot_dirty {
            self.publish_remote_snapshot();
        }
        self.last_remote_sync = Instant::now();
    }

    fn ensure_chat_loaded(&mut self, folder: &Path, id: &str) -> bool {
        if self.live.contains_key(id) {
            return true;
        }
        let Some(mut s) = Session::load(folder, id) else { return false };
        if s.provider.is_none() {
            s.provider = self.account(&s.account).map(|a| a.provider);
        }
        let mut l = live(s);
        l.show_from = l.s.messages.len().saturating_sub(PAGE);
        l.context = l.s.context;
        self.live.insert(id.to_string(), l);
        true
    }

    fn remote_create_chat(&mut self, folder_node: Option<String>, text: String, files: Vec<PathBuf>) -> Result<Option<String>, String> {
        let text = text.trim().to_string();
        if text.is_empty() && files.is_empty() {
            return Err("empty message".into());
        }
        let pick = self.pick.clone();
        let acc = self.choose_account(pick.provider, None, pick.model.as_deref())?;
        let folder = match folder_node.as_deref().and_then(|nid| self.cfg.node(nid)).and_then(|n| n.path.clone()) {
            Some(p) => {
                if !p.is_dir() {
                    return Err(format!("Folder not found: {}", p.display()));
                }
                p
            }
            None => {
                let d = scratch_root().join(chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string());
                let _ = std::fs::create_dir_all(&d);
                d
            }
        };
        let mut s = Session::new(&folder, &acc.id, pick.provider, pick.model.clone(), pick.effort.clone(), pick.mode);
        s.ultracode = pick.ultra;
        s.fast = pick.fast;
        let _ = s.save();
        let id = s.id.clone();
        self.live.insert(id.clone(), live(s));
        self.invalidate_chats(&folder);
        let l = self.live.get_mut(&id).unwrap();
        let copied = copy_attachments_to_session(&l.s.dir(), files);
        let text = if text.is_empty() { "Посмотри приложенные файлы.".to_string() } else { text };
        l.s.messages.push(Msg::User {
            text: text.clone(),
            files: copied.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
            at: Utc::now(),
            uuid: Some(uuid::Uuid::new_v4().to_string()),
            steered: false,
        });
        l.s.auto_title();
        self.dispatch(&id, acc, text, copied);
        self.publish_remote_chat(&id);
        self.publish_remote_snapshot();
        Ok(Some(id))
    }

    fn remote_send_message(&mut self, chat_id: &str, folder: &Path, text: String, files: Vec<PathBuf>) -> Result<(), String> {
        let text = text.trim().to_string();
        if text.is_empty() && files.is_empty() {
            return Err("empty message".into());
        }
        if !self.ensure_chat_loaded(folder, chat_id) {
            return Err("chat not found".into());
        }
        // Ответили в чате, не выбрав вариант: висящий вопрос закрывается, как на ПК.
        while self.live.get(chat_id).is_some_and(|l| !l.asks.is_empty()) {
            self.answer_ask(chat_id, 0, None);
        }
        if self.live.get(chat_id).is_some_and(|l| l.running) {
            let can_steer = self.can_steer_chat(chat_id);
            let l = self.live.get_mut(chat_id).unwrap();
            let copied = copy_attachments_to_session(&l.s.dir(), files);
            let text = if text.is_empty() { "Посмотри приложенные файлы.".to_string() } else { text };
            let msg_id = uuid::Uuid::new_v4().to_string();
            let now = Utc::now();
            if can_steer && l.agent.as_mut().is_some_and(|a| a.steer(&text, &copied, &msg_id)) {
                insert_steered_user(l, msg_id, text, copied, now);
                let _ = l.s.save();
            } else {
                l.queue.push(QueuedMsg { id: msg_id, text, files: copied, at: now, silent: false });
            }
            self.publish_remote_chat(chat_id);
            return Ok(());
        }
        let pick = {
            let Some(l) = self.live.get(chat_id) else { return Err("chat not found".into()) };
            self.chat_pick(l)
        };
        let prefer = self.live.get(chat_id).map(|l| l.s.account.clone());
        let acc = self.choose_account(pick.provider, prefer.as_deref(), pick.model.as_deref())?;
        self.sync_session_pick(chat_id, &pick);
        let l = self.live.get_mut(chat_id).unwrap();
        let copied = copy_attachments_to_session(&l.s.dir(), files);
        let text = if text.is_empty() { "Посмотри приложенные файлы.".to_string() } else { text };
        l.s.messages.push(Msg::User {
            text: text.clone(),
            files: copied.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
            at: Utc::now(),
            uuid: Some(uuid::Uuid::new_v4().to_string()),
            steered: false,
        });
        l.s.auto_title();
        l.retries = 0;
        l.model_retried = false;
        l.stopped_by_user = false;
        l.interrupt_for_queue = false;
        l.pending_thought_handoff = None;
        self.dispatch(chat_id, acc, text, copied);
        self.publish_remote_chat(chat_id);
        self.publish_remote_snapshot();
        Ok(())
    }

    fn pump_remote(&mut self) {
        use crate::remote::RemoteCmd;
        while let Ok(cmd) = self.remote_rx.try_recv() {
            match cmd {
                RemoteCmd::CreateChat { folder_node, text, files, reply } => {
                    let res = self.remote_create_chat(folder_node, text, files);
                    let _ = reply.send(res);
                }
                RemoteCmd::SendMessage { chat_id, folder, text, files, reply } => {
                    let res = self.remote_send_message(&chat_id, &folder, text, files);
                    let _ = reply.send(res);
                }
                RemoteCmd::Stop { chat_id } => {
                    if let Some(l) = self.live.get_mut(&chat_id) {
                        l.stopped_by_user = true;
                        l.interrupt_for_queue = false;
                        if let Some(a) = l.agent.as_mut() {
                            a.interrupt();
                        }
                    }
                    self.remote_dirty_chats.insert(chat_id);
                }
                RemoteCmd::SendQueuedNow { chat_id, idx, msg_id } => {
                    if let Some(i) = self.queue_index(&chat_id, idx, msg_id.as_deref()) {
                        self.send_queued_now(&chat_id, i);
                    }
                    self.remote_dirty_chats.insert(chat_id);
                }
                RemoteCmd::CancelQueued { chat_id, idx, msg_id } => {
                    if let Some(i) = self.queue_index(&chat_id, idx, msg_id.as_deref()) {
                        self.cancel_queued(&chat_id, i);
                    }
                    self.remote_dirty_chats.insert(chat_id);
                }
                RemoteCmd::TakeQueued { chat_id, idx, msg_id, reply } => {
                    let item = self.queue_index(&chat_id, idx, msg_id.as_deref()).and_then(|i| {
                        let l = self.live.get_mut(&chat_id)?;
                        let item = l.queue.remove(i);
                        if l.queue.is_empty() {
                            l.interrupt_for_queue = false;
                        }
                        Some((item.text, item.files.iter().map(|f| f.to_string_lossy().into_owned()).collect()))
                    });
                    let _ = reply.send(item);
                    self.remote_dirty_chats.insert(chat_id);
                }
                RemoteCmd::AnswerApproval { chat_id, idx, option_id, note } => {
                    let folder = self.live.get(&chat_id).filter(|l| idx < l.approvals.len()).map(|l| l.s.folder.clone());
                    self.answer(&chat_id, idx, &option_id);
                    // Отказ с заметкой: сначала отказ, потом заметка агенту обычным сообщением.
                    if let (Some(folder), Some(note)) = (folder, note.filter(|n| !n.trim().is_empty())) {
                        if let Err(e) = self.remote_send_message(&chat_id, &folder, note, vec![]) {
                            self.toast(e);
                        }
                    }
                    self.remote_dirty_chats.insert(chat_id);
                    self.remote_snapshot_dirty = true;
                }
                RemoteCmd::AnswerAsk { chat_id, idx, answers } => {
                    self.answer_ask(&chat_id, idx, answers);
                    self.remote_dirty_chats.insert(chat_id);
                    self.remote_snapshot_dirty = true;
                }
                RemoteCmd::RenameChat { chat_id, folder, title } => {
                    self.rename_chat(&folder, &chat_id, &title);
                    self.remote_dirty_chats.insert(chat_id);
                    self.remote_snapshot_dirty = true;
                }
                RemoteCmd::DeleteChat { chat_id, folder } => {
                    self.delete_chat(&folder, &chat_id);
                    self.remote_snapshot_dirty = true;
                }
                RemoteCmd::SetPick { pick, chat_id, folder } => self.remote_set_pick(pick, chat_id, folder),
                RemoteCmd::SetPinned { chat_id, folder, pinned } => {
                    if self.cfg.is_pinned(&chat_id) != pinned {
                        self.cfg.toggle_pin(&folder, &chat_id);
                        self.save_cfg();
                    }
                }
                RemoteCmd::Resend { chat_id, folder, index, uuid, text, rollback, reply } => {
                    let res = self.remote_resend(&chat_id, &folder, index, uuid.as_deref(), text, rollback);
                    let _ = reply.send(res);
                }
                RemoteCmd::Commands { provider, reply } => {
                    let _ = reply.send(self.commands.get(&provider).cloned().unwrap_or_default());
                }
                RemoteCmd::AddFolder { path, parent, reply } => {
                    let res = self.remote_add_folder(path, parent);
                    let _ = reply.send(res);
                }
                RemoteCmd::SetSuggestions { on } => {
                    self.cfg.prompt_suggestions = on;
                    if !on {
                        self.suggest = None;
                    }
                    self.save_cfg();
                }
                RemoteCmd::RefreshLimits => {
                    for a in self.cfg.accounts.clone() {
                        self.probe(&a.id);
                    }
                }
                RemoteCmd::Accounts { reply } => {
                    let _ = reply.send(self.cfg.accounts.clone());
                }
                RemoteCmd::OpenChatForRemote { chat_id, folder, reply } => {
                    let detail = if self.ensure_chat_loaded(&folder, &chat_id) {
                        self.build_remote_chat_detail(&chat_id)
                    } else {
                        None
                    };
                    let _ = reply.send(detail);
                }
                RemoteCmd::DevicePaired(dev) => {
                    let name = dev.name.clone();
                    self.cfg.remote.devices.retain(|d| d.id != dev.id);
                    self.cfg.remote.devices.push(dev);
                    let _ = self.cfg.save();
                    self.toast(format!("{}: {name}", crate::i18n::t("Подключено устройство", "Device connected")));
                }
                RemoteCmd::RegisterPush { device_id, apns_token, sandbox, muted_kinds } => {
                    if let Some(d) = self.cfg.remote.devices.iter_mut().find(|d| d.id == device_id) {
                        d.apns_token = Some(apns_token);
                        d.apns_sandbox = sandbox;
                        d.muted_kinds = muted_kinds;
                        let _ = self.cfg.save();
                        if let Some(srv) = self.remote.as_ref() {
                            srv.sync_devices(self.cfg.remote.devices.clone());
                        }
                    }
                }
            }
        }
        if self.remote.is_some() && self.last_remote_sync.elapsed() >= Duration::from_millis(80) {
            self.flush_remote_now();
        }
    }

    /// Номер сообщения в полной очереди: телефон не видит служебные, поэтому его номера сдвинуты.
    fn queue_index(&self, chat: &str, idx: usize, msg_id: Option<&str>) -> Option<usize> {
        visible_queue_index(&self.live.get(chat)?.queue, idx, msg_id)
    }

    fn remote_set_pick(&mut self, mut pick: Pick, chat_id: Option<String>, folder: Option<PathBuf>) {
        match chat_id {
            // Старый клиент знает 4 режима: если на ПК стоит Bypass/FullAccess и режим не меняли
            // (вернулся Auto), сохраняем родной режим ПК.
            None => {
                let cur = self.current_pick();
                let same_compat = pick.provider == cur.provider && pick.mode == cur.mode.remote_compat();
                pick.mode = if same_compat { cur.mode } else { pick.mode.normalize_for(pick.provider) };
                self.set_pick(pick);
            }
            Some(id) if id.is_empty() => self.set_pick_for(None, pick),
            Some(id) => {
                let loaded = self.live.contains_key(&id) || folder.is_some_and(|f| self.ensure_chat_loaded(&f, &id));
                if loaded {
                    self.set_pick_for(Some(id), pick);
                }
            }
        }
        self.remote_snapshot_dirty = true;
    }

    fn remote_resend(&mut self, chat_id: &str, folder: &Path, index: usize, uuid: Option<&str>, text: Option<String>, rollback: bool) -> Result<(), String> {
        if !self.ensure_chat_loaded(folder, chat_id) {
            return Err("chat not found".into());
        }
        let l = self.live.get(chat_id).ok_or("chat not found")?;
        if l.running {
            return Err(crate::i18n::t("Сначала останови ответ", "Stop the reply first").into());
        }
        // Пока телефон думал, переписка могла измениться: номер должен указывать на то же сообщение.
        match l.s.messages.get(index) {
            Some(Msg::User { uuid: at, .. }) if uuid.is_none() || at.as_deref() == uuid => {}
            _ => return Err(crate::i18n::t("Сообщение изменилось, обнови чат", "The message changed, reload the chat").into()),
        }
        self.resend_from(chat_id, index, text, rollback)?;
        self.remote_dirty_chats.insert(chat_id.to_string());
        self.remote_snapshot_dirty = true;
        Ok(())
    }

    /// Добавить папку в дерево с телефона: экран ПК не переключаем.
    fn remote_add_folder(&mut self, path: PathBuf, parent: Option<String>) -> Result<String, String> {
        if let Some(id) = node_with_path(&self.cfg.tree, &path) {
            return Ok(id);
        }
        if parent.as_deref().is_some_and(|p| self.cfg.node(p).is_none()) {
            return Err("group not found".into());
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string_lossy().into_owned());
        let node = Node::new(name, Some(path));
        let id = node.id.clone();
        self.cfg.add_node(parent.as_deref(), node);
        self.save_cfg();
        self.publish_remote_snapshot();
        Ok(id)
    }

    pub fn account(&self, id: &str) -> Option<Account> {
        self.cfg.account(id).cloned()
    }

    // ---------- пулы аккаунтов ----------

    /// Аккаунты провайдера в порядке приоритета (как в списке слева).
    pub fn pool(&self, p: Provider) -> Vec<Account> {
        self.cfg.accounts.iter().filter(|a| a.provider == p).cloned().collect()
    }

    pub fn logged_in(&self, id: &str) -> Option<bool> {
        self.accounts.get(id).and_then(|s| s.status.logged_in)
    }

    /// Пригоден ли аккаунт для работы: CLI есть, вход не провален.
    pub fn usable(&self, a: &Account) -> bool {
        a.provider.command().is_some() && self.logged_in(&a.id) != Some(false)
    }

    /// Лимиты, относящиеся к модели. У Antigravity отдельные лимиты для моделей
    /// Gemini и для моделей Claude/GPT, которые он тоже даёт.
    fn relevant<'a>(&self, a: &Account, model: Option<&str>, limits: &'a [Limit]) -> Vec<&'a Limit> {
        if a.provider != Provider::Gemini {
            return limits.iter().collect();
        }
        let third_party = model.is_some_and(|m| m.starts_with("claude") || m.starts_with("gpt"));
        limits.iter().filter(|l| if third_party { l.label.starts_with("Claude") } else { !l.label.starts_with("Claude") }).collect()
    }

    /// Исчерпан ли аккаунт для этой модели; если да — когда освободится.
    pub fn exhausted(&self, a: &Account, model: Option<&str>) -> Option<Option<DateTime<Utc>>> {
        let st = self.accounts.get(&a.id)?;
        if let Some(t) = st.blocked_until {
            if t > Utc::now() {
                return Some(Some(t));
            }
        }
        let full: Vec<&Limit> = self.relevant(a, model, &st.limits).into_iter().filter(|l| l.used_pct >= FULL).collect();
        if full.is_empty() {
            None
        } else {
            Some(full.iter().filter_map(|l| l.resets_at).max())
        }
    }

    /// Выбор аккаунта из пула: текущий, пока у него есть лимит, иначе следующий
    /// по порядку. Ошибка — текст для пользователя.
    pub fn choose_account(&self, p: Provider, prefer: Option<&str>, model: Option<&str>) -> Result<Account, String> {
        let pool: Vec<Account> = self.pool(p).into_iter().filter(|a| self.usable(a)).collect();
        if pool.is_empty() {
            return Err(if self.pool(p).is_empty() {
                format!("{} {}. {}", crate::i18n::t("Нет аккаунтов", "No accounts for"), p.name(), crate::i18n::t("Добавь аккаунт слева внизу.", "Add an account at the bottom left."))
            } else {
                format!("{} {} {}", crate::i18n::t("Ни в один аккаунт", "Not signed in to any"), p.name(), crate::i18n::t("не выполнен вход. Войди слева внизу.", "account. Sign in at the bottom left."))
            });
        }
        if let Some(cur) = prefer.and_then(|id| pool.iter().find(|a| a.id == id)) {
            if self.exhausted(cur, model).is_none() {
                return Ok(cur.clone());
            }
        }
        if let Some(a) = pool.iter().find(|a| self.exhausted(a, model).is_none()) {
            return Ok(a.clone());
        }
        let soonest = pool.iter().filter_map(|a| self.exhausted(a, model).flatten()).min();
        let mut msg = match soonest {
            Some(t) => format!("{} {} {}. {} {}.", crate::i18n::t("Лимиты всех аккаунтов", "Limits reached for all"), p.name(), crate::i18n::t("исчерпаны", "accounts"), crate::i18n::t("Ближайший сброс", "Next reset"), fmt_reset(t)),
            None => format!("{} {} {}.", crate::i18n::t("Лимиты всех аккаунтов", "Limits reached for all"), p.name(), crate::i18n::t("исчерпаны", "accounts")),
        };
        // У Antigravity лимиты Gemini и Claude/GPT раздельные: подсказываем, что другая группа жива.
        if p == Provider::Gemini {
            let third = model.is_some_and(|m| m.starts_with("claude") || m.starts_with("gpt"));
            let other = if third { None } else { Some("claude") };
            if let Some(m) = other {
                if pool.iter().any(|a| self.exhausted(a, Some(m)).is_none()) {
                    msg.push_str(&format!(" {}", crate::i18n::t("Модели Claude и GPT в Antigravity ещё доступны — выбери их.", "Claude and GPT models in Antigravity are still available — pick one.")));
                }
            }
        }
        Err(msg)
    }

    /// Модели провайдера: список от любого аккаунта, у которого он уже есть.
    pub fn catalog(&self, p: Provider) -> Vec<ModelInfo> {
        let mut best: Vec<ModelInfo> = vec![];
        for a in self.pool(p) {
            if let Some(st) = self.accounts.get(&a.id) {
                if !st.catalog.is_empty() && (best.is_empty() || st.status.logged_in == Some(true)) {
                    best = st.catalog.clone();
                    if st.status.logged_in == Some(true) {
                        break;
                    }
                }
            }
        }
        best
    }

    /// Основные модели (самые новые в каждом семействе) и остальные — для
    /// подменю «Больше моделей», как в приложении Claude.
    pub fn split_models(&self, p: Provider) -> (Vec<ModelInfo>, Vec<ModelInfo>) {
        split_models(p, &self.catalog(p))
    }

    pub fn model_name(&self, p: Provider, model: Option<&str>) -> String {
        match model {
            None => crate::i18n::t("Модель по умолчанию", "Default model").into(),
            Some(id) => self.catalog(p).iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_else(|| id.to_string()),
        }
    }

    /// Подсказки для «/…» в поле ввода (в начале или в любом месте после пробела/переноса).
    pub fn command_matches(&self, p: Provider, cursor_chars: usize) -> Vec<(String, String)> {
        let Some((_, _, q)) = active_slash_token(&self.composer, cursor_chars) else { return vec![] };
        let q = q.to_lowercase();
        let Some(list) = self.commands.get(&p) else { return vec![] };
        let mut v: Vec<(String, String)> = list.iter().filter(|(n, _)| n.to_lowercase().contains(&q)).cloned().collect();
        v.sort_by_key(|(n, _)| (!n.to_lowercase().starts_with(&q), n.to_lowercase()));
        v.truncate(60);
        v
    }

    pub fn pick_label(&self, p: &Pick) -> String {
        let mut s = format!("{} · {}", p.provider.name(), self.model_name(p.provider, p.model.as_deref()));
        if let Some(e) = &p.effort {
            s.push_str(&format!(" · {e}"));
        }
        s
    }

    /// Модель по умолчанию, если выбор пустой или устарел.
    /// Сохранённый режим (`mode`), модель и уровень не сбрасываем, пока они валидны.
    pub fn fix_pick(&mut self) {
        let before = self.pick.clone();
        if self.pool(self.pick.provider).is_empty() {
            if let Some(a) = self.cfg.accounts.first() {
                self.pick.provider = a.provider;
                self.pick.mode = provider_default_mode(&self.cfg, self.pick.provider);
            }
        }
        if self.pick.provider != Provider::Claude {
            self.pick.ultra = false;
        }
        self.pick.mode = self.pick.mode.normalize_for(self.pick.provider);
        let cat = self.catalog(self.pick.provider);
        let (main, _) = self.split_models(self.pick.provider);
        if let Some(m) = self.pick.model.as_ref().and_then(|id| cat.iter().find(|c| &c.id == id)) {
            if m.efforts.is_empty() {
                self.pick.effort = None;
            } else if !self.pick.effort.as_ref().is_some_and(|e| m.efforts.contains(e)) {
                self.pick.effort = m.default_effort.clone();
            }
            if !m.fast {
                self.pick.fast = false;
            }
        } else if let Some(first) = main.first().or(cat.first()) {
            self.pick.model = Some(first.id.clone());
            if !self.pick.effort.as_ref().is_some_and(|e| first.efforts.contains(e)) {
                self.pick.effort = first.default_effort.clone();
            }
            if !first.fast {
                self.pick.fast = false;
            }
        }
        if self.pick != before || self.cfg.last_pick.is_none() {
            self.save_pick();
        }
    }

    fn save_pick(&mut self) {
        if self.cfg.last_pick.as_ref() != Some(&self.pick) {
            self.cfg.last_pick = Some(self.pick.clone());
            self.save_cfg();
        }
    }

    // ---------- аккаунты ----------

    pub fn probe(&mut self, account: &str) {
        let Some(acc) = self.account(account) else { return };
        let st = self.accounts.entry(account.to_string()).or_default();
        if st.probing {
            return;
        }
        st.probing = true;
        st.limits_at = Some(Instant::now());
        let sink = self.sink(&format!("acc:{account}"));
        std::thread::spawn(move || {
            proto::probe(&acc, sink.clone());
            sink.send(AgentEvent::Notice("__probe_done".into()));
        });
    }

    pub fn start_login(&mut self, account: &str) {
        let Some(acc) = self.account(account) else { return };
        self.cancel_login(account);
        let sink = self.sink(&format!("login:{account}"));
        let proc = proto::login(&acc, sink);
        self.accounts.entry(account.to_string()).or_default().login = Some(LoginState { proc, ..Default::default() });
        self.dlg_login = Some(account.to_string());
    }

    pub fn cancel_login(&mut self, account: &str) {
        if let Some(st) = self.accounts.get_mut(account) {
            if let Some(l) = st.login.take() {
                if let Some(p) = l.proc {
                    p.kill();
                }
            }
        }
        if self.dlg_login.as_deref() == Some(account) {
            self.dlg_login = None;
        }
    }

    pub fn add_account(&mut self, p: Provider) {
        let a = self.cfg.add_account(p);
        self.save_cfg();
        let cat = self.catalog(p);
        self.accounts.entry(a.id.clone()).or_default().catalog = cat;
        self.start_login(&a.id);
    }

    pub fn remove_account(&mut self, id: &str) {
        self.cancel_login(id);
        self.cfg.accounts.retain(|a| a.id != id);
        self.save_cfg();
        self.accounts.remove(id);
        self.fix_pick();
    }

    // ---------- дерево и чаты ----------

    pub fn selected_node(&self) -> Option<Node> {
        self.selected.as_ref().and_then(|id| self.cfg.node(id)).cloned()
    }

    /// Папка на диске выбранного узла (у группы её нет).
    #[allow(dead_code)]
    pub fn selected_path(&self) -> Option<PathBuf> {
        self.selected_node().and_then(|n| n.path)
    }

    pub fn chats_of(&mut self, folder: &Path) -> Vec<Meta> {
        let stale = self.chats.get(folder).is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(5));
        if stale {
            self.chats.insert(folder.to_path_buf(), (Instant::now(), store::list(folder)));
        }
        self.chats.get(folder).map(|x| x.1.clone()).unwrap_or_default()
    }

    pub fn invalidate_chats(&mut self, folder: &Path) {
        self.chats.remove(folder);
    }

    /// Переключить активный чат: сохранить черновик (текст и вложения) и открытый просмотрщик старого
    /// и восстановить состояние нового.
    pub fn switch_open(&mut self, next: Option<String>) {
        let prev_key = self.open.clone().unwrap_or_default();
        let next_key = next.clone().unwrap_or_default();
        if switch_draft_state(&mut self.open, &mut self.composer, &mut self.attachments, &mut self.composer_drafts, next) {
            self.viewer.on_chat_blur();
            let prev_v = std::mem::take(&mut self.viewer);
            if prev_v.has_state() {
                self.chat_viewers.insert(prev_key, prev_v);
            } else {
                self.chat_viewers.remove(&prev_key);
            }
            self.viewer = self.chat_viewers.remove(&next_key).unwrap_or_default();
            self.cmd_sel = 0;
            self.save_drafts();
        }
    }

    fn save_drafts(&self) {
        let mut map = self.composer_drafts.clone();
        let cur_key = self.open.clone().unwrap_or_default();
        if self.composer.is_empty() && self.attachments.is_empty() {
            map.remove(&cur_key);
        } else {
            map.insert(cur_key, ComposerDraft { text: self.composer.clone(), attachments: self.attachments.clone() });
        }
        save_drafts_map(&map);
    }

    pub fn select_node(&mut self, id: &str) {
        self.settings.open = false;
        self.selected = Some(id.to_string());
        self.switch_open(None);
        // Новый чат пойдёт в эту папку; у «Без папки» и групп своей папки нет.
        self.draft_folder = self.cfg.node(id).filter(|n| n.path.is_some()).map(|n| n.id.clone());
    }

    /// Встроенный красивый выбор папки (вместо системного zenity).
    pub fn pick_folder(&mut self, parent: Option<String>) {
        let start = self
            .draft_folder_node()
            .and_then(|n| n.path)
            .and_then(|p| p.parent().map(|x| x.to_path_buf()))
            .unwrap_or_else(crate::config::home);
        self.picker = Some(crate::ui::picker::FilePicker::for_folder(start, parent));
    }

    /// Открыть файл во встроенном просмотрщике/редакторе.
    pub fn open_in_viewer(&mut self, path: PathBuf) {
        self.viewer.open_file(path);
    }

    /// Открыть или закрыть встроенный браузер файлов для папки.
    pub fn toggle_folder_viewer(&mut self, folder: PathBuf) {
        if self.viewer.open && self.viewer.show_browser {
            self.viewer.close();
        } else {
            self.viewer.open_folder_browser(folder);
        }
    }

    pub fn picker_ui(&mut self, ctx: &egui::Context) {
        use crate::ui::picker::PickerOutcome;
        let Some(mut p) = self.picker.take() else { return };
        let res = p.show(ctx, &self.cfg.tree);
        match res {
            PickerOutcome::Open => self.picker = Some(p),
            PickerOutcome::Cancel => {}
            PickerOutcome::Folder { parent, path } => {
                self.on_folder_picked(parent.as_deref().unwrap_or(""), path.to_string_lossy().into_owned());
            }
            PickerOutcome::Files(paths) => {
                for f in paths {
                    if !self.attachments.contains(&f) {
                        self.attachments.push(f);
                    }
                }
            }
        }
    }

    /// Разговоры Claude Code этой папки во всех профилях Claude.
    pub fn open_import(&mut self, node: &str) {
        let Some(folder) = self.cfg.node(node).and_then(|n| n.path.clone()) else { return };
        let mut list = vec![];
        for a in self.pool(Provider::Claude) {
            let dir = a.home.clone().unwrap_or_else(|| crate::config::home().join(".claude"));
            for mut c in crate::import::list_claude_sessions(&folder, &dir) {
                c.account = a.id.clone();
                if !list.iter().any(|x: &crate::import::ClaudeSession| x.id == c.id) {
                    list.push(c);
                }
            }
        }
        list.sort_by_key(|c| std::cmp::Reverse(c.modified));
        let imported = store::imported_ids(&folder);
        self.dlg_tree = Some(TreeDlg::Import { node: node.to_string(), folder, list, imported });
    }

    /// Импорт в фоне: большие разговоры разбираются несколько секунд.
    pub fn import_session(&mut self, node: &str, folder: &Path, src: crate::import::ClaudeSession) {
        let sink = self.sink(&format!("imp:{node}"));
        let folder = folder.to_path_buf();
        self.toast(format!("{} «{}»…", crate::i18n::t("Переношу", "Importing"), src.title));
        std::thread::spawn(move || {
            let msg = match crate::import::import_claude(&folder, &src, &src.account) {
                Ok(s) => format!("ok:{}", s.id),
                Err(e) => format!("err:{e}"),
            };
            sink.send(AgentEvent::Notice(msg));
        });
    }

    fn on_imported(&mut self, node: String, msg: String) {
        let Some(folder) = self.cfg.node(&node).and_then(|n| n.path.clone()) else { return };
        self.invalidate_chats(&folder);
        if let Some(TreeDlg::Import { imported, .. }) = &mut self.dlg_tree {
            *imported = store::imported_ids(&folder);
        }
        match msg.split_once(':') {
            Some(("ok", id)) => {
                // Полный id модели (claude-opus-5-5) → пункт каталога («Opus 5.5»).
                if let Some(mut sess) = Session::load(&folder, id) {
                    if let Some(full) = sess.model.clone().filter(|m| m.starts_with("claude-")) {
                        let name = crate::proto::claude::pretty_model(&full);
                        let cat = self.catalog(Provider::Claude);
                        sess.model = cat.iter().find(|m| m.name == name && m.id != "default").map(|m| m.id.clone()).or(Some(full));
                        sess.effort = cat.iter().find(|m| Some(&m.id) == sess.model.as_ref()).and_then(|m| m.default_effort.clone());
                        let _ = sess.save();
                    }
                }
                self.toast(crate::i18n::t("Чат перенесён", "Chat imported"));
                self.expanded.insert(node.clone());
                self.open_chat(&node, &folder, id);
            }
            Some((_, e)) => self.toast(format!("{}: {e}", crate::i18n::t("Не удалось перенести", "Could not import"))),
            None => {}
        }
    }

    /// Удалить чат: остановить агента и стереть его папку в .my-agents.
    pub fn delete_chat(&mut self, folder: &Path, id: &str) {
        if self.cfg.is_pinned(id) {
            self.cfg.toggle_pin(folder, id);
            self.save_cfg();
        }
        if let Some(mut l) = self.live.remove(id) {
            if let Some(mut a) = l.agent.take() {
                a.kill();
            }
        }
        self.composer_drafts.remove(id);
        self.chat_viewers.remove(id);
        if self.open.as_deref() == Some(id) {
            self.composer.clear();
            self.attachments.clear();
            self.open = None;
            if let Some(d) = self.composer_drafts.get("").cloned() {
                self.composer = d.text;
                self.attachments = d.attachments;
            }
            self.viewer.close();
            self.viewer = self.chat_viewers.remove("").unwrap_or_default();
            self.cmd_sel = 0;
        }
        self.save_drafts();
        match store::delete(folder, id) {
            Ok(()) => self.toast(crate::i18n::t("Чат удалён", "Chat deleted")),
            Err(e) => self.toast(format!("{}: {e}", crate::i18n::t("Не удалось удалить чат", "Could not delete chat"))),
        }
        self.invalidate_chats(folder);
    }

    pub fn rename_chat(&mut self, folder: &Path, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(l) = self.live.get_mut(id) {
            l.s.title = name.to_string();
            l.s.title_manual = true;
            let _ = l.s.save();
        } else if let Some(mut s) = Session::load(folder, id) {
            s.title = name.to_string();
            s.title_manual = true;
            let _ = s.save();
        }
        self.invalidate_chats(folder);
        self.remote_snapshot_dirty = true;
        notify_browser_group_rename(id, name);
    }

    /// Начать переименование чата на месте.
    pub fn start_rename(&mut self, folder: &Path, id: &str, title: &str) {
        self.renaming = Some(Renaming { folder: folder.to_path_buf(), id: id.to_string(), text: title.to_string(), in_tree: false, in_pinned: false, focus_tries: 10, selected: false });
    }

    /// «Переименовать» в левой панели: название правится прямо в строке чата.
    pub fn start_rename_in_tree(&mut self, folder: &Path, id: &str, title: &str, in_pinned: bool) {
        self.start_rename(folder, id, title);
        if let Some(r) = self.renaming.as_mut() {
            r.in_tree = true;
            r.in_pinned = in_pinned;
        }
    }

    /// Закончить переименование: сохранить введённое название или отбросить.
    pub fn finish_rename(&mut self, save: bool) {
        if let Some(r) = self.renaming.take() {
            if save {
                self.rename_chat(&r.folder, &r.id, &r.text);
            }
        }
    }

    /// Откат переписки к сообщению пользователя `idx` и новый ответ агента.
    /// `new_text` — исправленный текст (None — прежний, это «Повторить»).
    /// Родной разговор агента не продолжается: новый начнётся с оставшейся
    /// историей (как при смене агента), так откат одинаково надёжен у всех трёх CLI.
    pub fn resend_from(&mut self, id: &str, idx: usize, new_text: Option<String>, rollback_files: bool) -> Result<(), String> {
        let Some(l) = self.live.get(id) else { return Err("chat not found".into()) };
        if l.running {
            return Err("chat is busy".into());
        }
        let Some(Msg::User { text, files, uuid, .. }) = l.s.messages.get(idx) else { return Err("message not found".into()) };
        let is_retry = new_text.is_none();
        let text = new_text.map(|t| t.trim().to_string()).unwrap_or_else(|| text.clone());
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        let uuid = uuid.clone();
        if text.is_empty() && files.is_empty() {
            return Err("empty message".into());
        }
        let pick = self.chat_pick(l);
        let prefer = l.s.account.clone();
        let prev_provider = l.s.provider.or_else(|| self.account(&prefer).map(|a| a.provider));
        let acc = match self.choose_account(pick.provider, Some(&prefer), pick.model.as_deref()) {
            Ok(a) => a,
            Err(e) => {
                self.toast(e.clone());
                return Err(e);
            }
        };
        // Файлы откатываем, пока жив родной разговор Claude Code, у которого есть снимки.
        if rollback_files && prev_provider == Some(Provider::Claude) {
            let claude_acc = self.account(&prefer).filter(|a| a.provider == Provider::Claude).or_else(|| self.choose_account(Provider::Claude, Some(&prefer), None).ok());
            match (uuid.as_deref(), claude_acc) {
                (Some(u), Some(ca)) => {
                    if let Err(e) = self.claude_rewind_files(id, &ca, u) {
                        self.toast(format!("{}: {e}", crate::i18n::t("Файлы не откатились", "Could not revert files")));
                    }
                }
                (None, _) => self.toast(crate::i18n::t("Для этого сообщения нет снимка файлов", "No file snapshot for this message")),
                (_, None) => self.toast(crate::i18n::t("Нет аккаунта Claude для отката файлов", "No Claude account to revert files")),
            }
        }
        // Родной разговор жив и ничего не менялось (тот же аккаунт и провайдер, файлы не откатываем):
        // не начинаем разговор заново, а продолжаем с того же места без перечитывания истории.
        let keep_native = !rollback_files
            && prev_provider == Some(pick.provider)
            && self.live.get(id).is_some_and(|l| {
                !l.s.handoff_pending
                    && l.s.segments.last().is_some_and(|g| g.account == acc.id && g.native_id.is_some())
                    && l.s.messages[idx + 1..].iter().all(|m| matches!(m, Msg::Assistant { .. } | Msg::Notice { .. }))
            });
        let Some(l) = self.live.get_mut(id) else { return Err("chat not found".into()) };
        l.approvals.clear();
        l.asks.clear();
        l.retries = 0;
        l.model_retried = false;
        l.stopped_by_user = false;
        l.interrupt_for_queue = false;
        if keep_native {
            l.pending_thought_handoff = None;
            if l.s.truncate_keep_native(idx).is_none() {
                return Err("message not found".into());
            }
        } else {
            if let Some(mut a) = l.agent.take() {
                a.kill();
            }
            l.agent_account = None;
            l.gen += 1;
            l.pending_thought_handoff = if is_retry {
                l.s.messages[idx + 1..].iter().rev().find_map(take_unfinished_thinking)
            } else {
                None
            };
            if l.s.rewind_to(idx).is_none() {
                return Err("message not found".into());
            }
            l.context = None;
        }
        l.show_from = l.show_from.min(l.s.messages.len());
        self.sync_session_pick(id, &pick);
        let text = if text.is_empty() { "Посмотри приложенные файлы.".to_string() } else { text };
        if let Some(l) = self.live.get_mut(id) {
            l.s.messages.push(Msg::User { text: text.clone(), files: files.iter().map(|f| f.to_string_lossy().into_owned()).collect(), at: Utc::now(), uuid: Some(uuid::Uuid::new_v4().to_string()), steered: false });
        }
        if self.open.as_deref() == Some(id) {
            self.editing = None;
            self.scroll_to_bottom = true;
        }
        let send_text = if keep_native && !text.starts_with('/') {
            let what = if is_retry { "повторяет то же сообщение" } else { "исправил своё сообщение, актуальна новая версия" };
            format!("[my-agents] Пользователь остановил или не принял предыдущий ответ и {what}. Продолжай с этого места, ничего не перечитывая заново.\n\n{text}")
        } else {
            text
        };
        self.dispatch(id, acc, send_text, files);
        Ok(())
    }

    /// Откат файлов через живой разговор Claude Code (при необходимости поднимаем его с продолжением).
    fn claude_rewind_files(&mut self, id: &str, acc: &Account, msg_id: &str) -> Result<(), String> {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let l = self.live.get_mut(id).ok_or("чат закрыт")?;
        if l.agent.is_none() || l.agent_account.as_deref() != Some(acc.id.as_str()) {
            let resume = l.s.current_segment().and_then(|g| g.native_id.clone()).ok_or("у чата нет разговора Claude Code")?;
            if let Some(mut a) = l.agent.take() {
                a.kill();
            }
            let opts = StartOpts {
                cwd: l.s.folder.clone(),
                resume: Some(resume),
                model: l.s.model.clone(),
                effort: l.s.effort.clone(),
                mode: l.s.mode,
                ultracode: false,
                fast: false,
                chat_id: Some(l.s.id.clone()),
                session_file: Some(l.s.dir().join("session.json")),
            };
            l.gen += 1;
            let sink = Sink { tx, ctx, key: format!("{id}#{}", l.gen) };
            l.agent = Some(proto::start(acc, opts, sink)?);
            l.agent_account = Some(acc.id.clone());
        }
        l.agent.as_mut().ok_or("агент не запущен")?.rewind_files(msg_id)
    }

    /// Встроенный красивый выбор файлов для вложения (несколько сразу).
    pub fn pick_attachments(&mut self) {
        let start = self
            .open
            .as_ref()
            .and_then(|id| self.live.get(id))
            .map(|l| l.s.folder.clone())
            .or_else(|| self.draft_folder_node().and_then(|n| n.path))
            .unwrap_or_else(crate::config::home);
        self.picker = Some(crate::ui::picker::FilePicker::for_files(start));
    }

    fn on_folder_picked(&mut self, parent: &str, path: String) {
        if path == "__no_zenity" {
            self.toast(crate::i18n::t("Не найден zenity для выбора папки", "zenity not found for folder picker"));
            return;
        }
        let p = PathBuf::from(&path);
        // Папка уже есть в дереве — просто выбираем её, не заводим второй раз.
        if let Some(id) = node_with_path(&self.cfg.tree, &p) {
            self.pick_done(&id);
            return;
        }
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path);
        let node = Node::new(name, Some(p));
        let id = node.id.clone();
        let parent = (!parent.is_empty()).then_some(parent);
        if let Some(pid) = parent {
            self.expanded.insert(pid.to_string());
        }
        self.cfg.add_node(parent, node);
        self.save_cfg();
        self.pick_done(&id);
    }

    /// Папка выбрана или добавлена: следующий новый чат пойдёт в неё. Набранный текст и вложения не теряем.
    fn pick_done(&mut self, id: &str) {
        self.select_node(id);
    }

    pub fn open_chat(&mut self, node: &str, folder: &Path, id: &str) {
        if !self.live.contains_key(id) {
            let Some(mut s) = Session::load(folder, id) else {
                self.toast(crate::i18n::t("Чат не найден", "Chat not found"));
                return;
            };
            if s.provider.is_none() {
                s.provider = self.account(&s.account).map(|a| a.provider);
            }
            let mut l = live(s);
            l.show_from = l.s.messages.len().saturating_sub(PAGE);
            l.context = l.s.context;
            self.live.insert(id.to_string(), l);
        }
        self.settings.open = false;
        self.selected = Some(node.to_string());
        self.switch_open(Some(id.to_string()));
        self.scroll_to_bottom = true;
    }

    /// Пустой новый чат: папку выберут в поле ввода (по умолчанию «Без папки»).
    pub fn new_chat(&mut self) {
        self.settings.open = false;
        self.switch_open(None);
        self.selected = None;
        self.draft_folder = None;
    }

    /// Новый чат с заранее выбранной папкой (кнопка «+» на строке папки).
    pub fn new_chat_in(&mut self, node: &str) {
        self.new_chat();
        if node == NO_FOLDER {
            return;
        }
        if self.cfg.node(node).is_some_and(|n| n.path.is_some()) {
            self.draft_folder = Some(node.to_string());
            self.selected = Some(node.to_string());
            self.expanded.insert(node.to_string());
        }
    }

    /// Выбрать папку для нового чата (меню в поле ввода). None — «Без папки».
    pub fn set_draft_folder(&mut self, node: Option<String>) {
        self.draft_folder = node.clone();
        self.selected = node;
    }

    /// Папка, куда пойдёт новый чат (путь и узел дерева); None — своя временная папка.
    pub fn draft_folder_node(&self) -> Option<Node> {
        self.draft_folder.as_ref().and_then(|id| self.cfg.node(id)).filter(|n| n.path.as_ref().is_some()).cloned()
    }

    // ---------- переименование на месте ----------

    pub fn start_node_rename(&mut self, id: &str) {
        let Some(n) = self.cfg.node(id) else { return };
        self.name_edit = Some(NameEdit { target: NameTarget::Node(id.to_string()), text: n.name.clone(), focus_tries: 10, selected: false });
    }

    pub fn start_account_rename(&mut self, id: &str) {
        let Some(a) = self.cfg.account(id) else { return };
        self.name_edit = Some(NameEdit { target: NameTarget::Account(id.to_string()), text: a.label.clone(), focus_tries: 10, selected: false });
    }

    /// Закончить переименование папки, группы или аккаунта.
    pub fn finish_name_edit(&mut self, save: bool) {
        let Some(e) = self.name_edit.take() else { return };
        let name = e.text.trim().to_string();
        if !save || name.is_empty() {
            return;
        }
        match e.target {
            NameTarget::Node(id) => {
                if let Some(n) = self.cfg.node_mut(&id) {
                    n.name = name;
                }
            }
            NameTarget::Account(id) => {
                if let Some(a) = self.cfg.accounts.iter_mut().find(|a| a.id == id) {
                    a.label = name;
                }
            }
        }
        self.save_cfg();
    }

    /// Новая группа сразу, со своим названием на месте — без окна с вопросом.
    pub fn new_group(&mut self, parent: Option<String>) {
        let n = Node::new(crate::i18n::t("Новая группа", "New group").to_string(), None);
        let id = n.id.clone();
        if let Some(p) = &parent {
            self.expanded.insert(p.clone());
        }
        self.cfg.add_node(parent.as_deref(), n);
        self.save_cfg();
        self.start_node_rename(&id);
        self.scroll_to_node = Some(id);
    }

    /// Свернуть все вложенные узлы внутри `id`, чтобы при открытии дерева
    /// разворачивался только нажатый уровень, а не вся вложенная ветка сразу.
    pub fn collapse_descendants(&mut self, id: &str) {
        fn collect(nodes: &[Node], out: &mut Vec<String>) {
            for n in nodes {
                out.push(n.id.clone());
                collect(&n.children, out);
            }
        }
        let mut to_remove = Vec::new();
        if let Some(node) = self.cfg.node(id) {
            collect(&node.children, &mut to_remove);
        }
        for child_id in to_remove {
            self.expanded.remove(&child_id);
        }
    }

    fn session_pick(&self, l: &Live) -> Pick {
        let provider = l.s.provider.or_else(|| self.account(&l.s.account).map(|a| a.provider)).unwrap_or(self.pick.provider);
        Pick {
            provider,
            model: l.s.model.clone(),
            effort: l.s.effort.clone(),
            mode: l.s.mode.normalize_for(provider),
            ultra: l.s.ultracode && provider == Provider::Claude,
            fast: l.s.fast,
        }
    }

    /// Модель и параметры конкретного чата: старые чаты остаются на своей модели,
    /// пока пользователь явно не поменяет её в этом чате.
    fn chat_pick(&self, l: &Live) -> Pick {
        if l.running {
            return self.session_pick(l);
        }
        l.pending_pick.clone().unwrap_or_else(|| self.session_pick(l))
    }

    /// Текущий выбор: для открытого чата — его собственная модель и параметры,
    /// для нового чата — последний выбор пользователя (сохраняется в конфиг).
    pub fn current_pick(&self) -> Pick {
        if let Some(l) = self.open.as_ref().and_then(|id| self.live.get(id)) {
            return self.chat_pick(l);
        }
        self.pick.clone()
    }

    pub fn mode_for_provider(&self, p: Provider) -> Mode {
        provider_default_mode(&self.cfg, p)
    }

    /// Пользователь выбрал другого провайдера, модель, уровень или режим.
    /// Выбор запоминается для новых чатов, а если открыт существующий чат —
    /// применяется также и к нему, не затрагивая остальные старые чаты.
    pub fn set_pick(&mut self, p: Pick) {
        self.set_pick_for(self.open.clone(), p);
    }

    /// То же для любого чата (телефон меняет свой, а не открытый на ПК); None — только для новых.
    fn set_pick_for(&mut self, target: Option<String>, p: Pick) {
        let cur = match target.as_ref().and_then(|id| self.live.get(id)) {
            Some(l) => self.chat_pick(l),
            None => self.pick.clone(),
        };
        let (p, cfg_changed) = resolve_pick_mode(&mut self.cfg, &cur, p, target.is_none());
        if cfg_changed {
            self.save_cfg();
        }
        if let Some(id) = target {
            // Телефон с этим чатом видит новый выбор сразу.
            self.remote_dirty_chats.insert(id.clone());
            if let Some(sess_pick) = self.live.get(&id).filter(|l| !l.running).map(|l| self.session_pick(l)) {
                if let Some(l) = self.live.get_mut(&id) {
                    l.pending_pick = if sess_pick == p { None } else { Some(p.clone()) };
                }
            }
        }
        if self.pick == p && self.cfg.last_pick.as_ref() == Some(&p) {
            return;
        }
        self.pick = p;
        self.save_pick();
    }

    /// Применить выбранные модель/уровень/режим к сессии чата перед отправкой.
    fn sync_session_pick(&mut self, id: &str, p: &Pick) {
        let old = {
            let Some(l) = self.live.get(id) else { return };
            self.session_pick(l)
        };
        if let Some(l) = self.live.get_mut(id) {
            l.pending_pick = None;
        }
        if old == *p {
            return;
        }
        let (from, to) = (self.pick_label(&old), self.pick_label(p));
        let Some(l) = self.live.get_mut(id) else { return };
        apply_pick_to_live(l, &old, p, from, to, Utc::now());
        let _ = l.s.save();
    }

    /// Может ли открытый запущенный чат принять сообщение на лету (Codex `turn/steer`).
    pub fn can_steer_chat(&self, id: &str) -> bool {
        self.live.get(id).is_some_and(|l| {
            l.running
                && l.approvals.is_empty()
                && l.asks.is_empty()
                && l.queue.is_empty()
                && l.agent.as_ref().is_some_and(|a| a.can_steer())
        })
    }

    /// Отправить сообщение из поля ввода (или создать чат в выбранной папке).
    /// Если агент сейчас работает — досылает на лету (steer) или ставит в очередь.
    pub fn send(&mut self) {
        let text = self.composer.trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        // Отправка выключает микрофон: иначе запись продолжилась бы и вернула текст в уже очищенное поле.
        if self.dictation.is_busy() && !self.quote_dictating && self.dictation.target == self.open {
            self.dictation.cancel();
        }
        self.suggest = None;
        if let Some(id) = self.open.clone() {
            // Ответили в чате, не выбрав вариант: висящий вопрос закрываем (как «Replied in chat» в Claude),
            // а сообщение уходит обычным порядком.
            while self.live.get(&id).is_some_and(|l| !l.asks.is_empty()) {
                self.answer_ask(&id, 0, None);
            }
            if self.live.get(&id).is_some_and(|l| l.running) {
                self.send_while_running(&id, text);
                return;
            }
        }
        let pick = self.current_pick();
        let prefer = self.open.as_ref().and_then(|id| self.live.get(id)).map(|l| l.s.account.clone());
        let acc = match self.choose_account(pick.provider, prefer.as_deref(), pick.model.as_deref()) {
            Ok(a) => a,
            Err(e) => {
                // Если во всём пуле никто не вошёл — сразу открываем вход.
                if let Some(a) = self.pool(pick.provider).into_iter().find(|a| self.logged_in(&a.id) == Some(false)) {
                    if self.pool(pick.provider).iter().all(|x| self.logged_in(&x.id) == Some(false)) {
                        self.start_login(&a.id);
                    }
                }
                self.toast(e);
                return;
            }
        };
        let was_new = self.open.is_none();
        let id = match self.open.clone() {
            Some(id) => id,
            None => {
                // «Без папки»: у каждого такого чата своя временная папка.
                let folder = match self.draft_folder_node().and_then(|n| n.path.map(|p| (n.id, p))) {
                    Some((nid, p)) => {
                        if !p.is_dir() {
                            self.toast(format!("{} {}", crate::i18n::t("Папка не найдена на диске:", "Folder not found on disk:"), p.display()));
                            return;
                        }
                        self.expanded.insert(nid.clone());
                        self.selected = Some(nid);
                        p
                    }
                    None => {
                        let d = scratch_root().join(chrono::Local::now().format("%Y-%m-%d-%H%M%S").to_string());
                        let _ = std::fs::create_dir_all(&d);
                        self.selected = Some(NO_FOLDER.into());
                        self.expanded.insert(NO_FOLDER.into());
                        d
                    }
                };
                let mut s = Session::new(&folder, &acc.id, pick.provider, pick.model.clone(), pick.effort.clone(), pick.mode);
                s.ultracode = pick.ultra;
                s.fast = pick.fast;
                let _ = s.save();
                let id = s.id.clone();
                self.live.insert(id.clone(), live(s));
                self.open = Some(id.clone());
                self.invalidate_chats(&folder);
                id
            }
        };
        if !was_new {
            self.sync_session_pick(&id, &pick);
        }
        self.composer.clear();
        self.scroll_to_bottom = true;
        // Приложенные файлы копируем в папку чата: она внутри рабочей папки,
        // агент прочтёт их без выхода за её пределы.
        let atts = std::mem::take(&mut self.attachments);
        self.composer_drafts.remove(if was_new { "" } else { id.as_str() });
        self.save_drafts();
        let l = self.live.get_mut(&id).unwrap();
        let files = copy_attachments_to_session(&l.s.dir(), atts);
        let text = if text.is_empty() { "Посмотри приложенные файлы.".to_string() } else { text };
        l.s.messages.push(Msg::User { text: text.clone(), files: files.iter().map(|f| f.to_string_lossy().into_owned()).collect(), at: Utc::now(), uuid: Some(uuid::Uuid::new_v4().to_string()), steered: false });
        l.s.auto_title();
        l.retries = 0;
        l.model_retried = false;
        l.stopped_by_user = false;
        l.interrupt_for_queue = false;
        l.pending_thought_handoff = None;
        self.dispatch(&id, acc, text, files);
    }

    /// Отправка сообщения, пока агент в чате `id` ещё работает:
    /// нативный steer (Codex `turn/steer`), если доступен прямо сейчас, иначе очередь.
    fn send_while_running(&mut self, id: &str, text: String) {
        self.composer.clear();
        self.scroll_to_bottom = true;
        let atts = std::mem::take(&mut self.attachments);
        self.composer_drafts.remove(id);
        self.save_drafts();
        let can_steer = self.can_steer_chat(id);
        let Some(l) = self.live.get_mut(id) else { return };
        let files = copy_attachments_to_session(&l.s.dir(), atts);
        let text = if text.is_empty() { "Посмотри приложенные файлы.".to_string() } else { text };
        let msg_id = uuid::Uuid::new_v4().to_string();
        let now = Utc::now();
        if can_steer && l.agent.as_mut().is_some_and(|a| a.steer(&text, &files, &msg_id)) {
            insert_steered_user(l, msg_id, text, files, now);
            let _ = l.s.save();
        } else {
            l.queue.push(QueuedMsg { id: msg_id, text, files, at: now, silent: false });
        }
        self.remote_dirty_chats.insert(id.to_string());
        self.flush_remote_now();
    }

    /// Убрать сообщение из очереди.
    pub fn cancel_queued(&mut self, chat: &str, idx: usize) {
        let Some(l) = self.live.get_mut(chat) else { return };
        if idx >= l.queue.len() {
            return;
        }
        l.queue.remove(idx);
        if l.queue.is_empty() {
            l.interrupt_for_queue = false;
        }
        self.remote_dirty_chats.insert(chat.to_string());
        self.flush_remote_now();
    }

    /// Вернуть сообщение из очереди обратно в поле ввода для правки.
    pub fn edit_queued(&mut self, chat: &str, idx: usize) {
        let item = {
            let Some(l) = self.live.get_mut(chat) else { return };
            if idx >= l.queue.len() {
                return;
            }
            let it = l.queue.remove(idx);
            if l.queue.is_empty() {
                l.interrupt_for_queue = false;
            }
            it
        };
        if self.open.as_deref() == Some(chat) {
            if self.composer.trim().is_empty() {
                self.composer = item.text;
            } else {
                self.composer = format!("{}\n\n{}", self.composer.trim_end(), item.text);
            }
            for f in item.files {
                if !self.attachments.contains(&f) {
                    self.attachments.push(f);
                }
            }
        } else {
            let d = self.composer_drafts.entry(chat.to_string()).or_default();
            if d.text.trim().is_empty() {
                d.text = item.text;
            } else {
                d.text = format!("{}\n\n{}", d.text.trim_end(), item.text);
            }
            for f in item.files {
                if !d.attachments.contains(&f) {
                    d.attachments.push(f);
                }
            }
        }
        self.save_drafts();
    }

    /// Отправить сообщение из очереди немедленно:
    /// - если чат стоит — сразу запускает;
    /// - если агент поддерживает steer прямо сейчас — досылает на лету;
    /// - иначе прерывает текущий шаг и сразу после `TurnDone` отправляет это сообщение.
    pub fn send_queued_now(&mut self, chat: &str, idx: usize) {
        let running = match self.live.get(chat) {
            Some(l) if idx < l.queue.len() => l.running,
            _ => return,
        };
        if !running {
            let item = self.live.get_mut(chat).unwrap().queue.remove(idx);
            self.dispatch_queued_item(chat, item, true);
            return;
        }
        let can_steer = self.live.get(chat).is_some_and(|l| {
            l.approvals.is_empty() && l.asks.is_empty() && l.agent.as_ref().is_some_and(|a| a.can_steer())
        });
        let l = self.live.get_mut(chat).unwrap();
        let item = l.queue.remove(idx);
        if can_steer && l.agent.as_mut().is_some_and(|a| a.steer(&item.text, &item.files, &item.id)) {
            insert_steered_user(l, item.id, item.text, item.files, Utc::now());
            let _ = l.s.save();
            self.scroll_to_bottom = true;
            return;
        }
        l.queue.insert(0, item);
        l.interrupt_for_queue = true;
        l.stopped_by_user = false;
        if let Some(a) = l.agent.as_mut() {
            a.interrupt();
        }
    }

    fn dispatch_next_queued(&mut self, id: &str) {
        let Some(item) = self.live.get_mut(id).and_then(|l| if l.queue.is_empty() { None } else { Some(l.queue.remove(0)) }) else {
            return;
        };
        self.dispatch_queued_item(id, item, false);
    }

    fn dispatch_queued_item(&mut self, id: &str, item: QueuedMsg, sync_pick: bool) {
        let pick = {
            let Some(l) = self.live.get(id) else { return };
            if sync_pick { self.chat_pick(l) } else { self.session_pick(l) }
        };
        let prefer = self.live.get(id).map(|l| l.s.account.clone());
        let acc = match self.choose_account(pick.provider, prefer.as_deref(), pick.model.as_deref()) {
            Ok(a) => a,
            Err(e) => {
                if let Some(l) = self.live.get_mut(id) {
                    l.queue.insert(0, item);
                }
                self.toast(e);
                return;
            }
        };
        if sync_pick {
            self.sync_session_pick(id, &pick);
        }
        let Some(l) = self.live.get_mut(id) else { return };
        if !item.silent {
            l.s.messages.push(Msg::User {
                text: item.text.clone(),
                files: item.files.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
                at: item.at,
                uuid: Some(item.id),
                steered: false,
            });
            l.s.auto_title();
        }
        l.retries = 0;
        l.model_retried = false;
        l.stopped_by_user = false;
        l.interrupt_for_queue = false;
        l.pending_thought_handoff = None;
        if !item.silent {
            self.scroll_to_bottom = true;
        }
        self.dispatch_opts(id, acc, item.text, item.files, !item.silent);
    }

    /// Запустить команду из блока кода в настоящем PTY (мини-терминале).
    pub fn run_code_block(&mut self, chat_id: &str, block_key: &str, cmd: &str) {
        let cwd = self
            .live
            .get(chat_id)
            .map(|l| l.s.folder.clone())
            .filter(|p| p.is_dir())
            .unwrap_or_else(crate::config::home);
        let full_key = format!("{chat_id}:{block_key}");
        if let Some(old) = self.active_cmds.remove(&full_key) {
            old.pty.kill();
        }
        match crate::pty::PtyRun::spawn(cmd, &cwd, Some(self.ctx.clone())) {
            Ok(pty) => {
                if let Some(l) = self.live.get_mut(chat_id) {
                    if l.s.cmd_runs.remove(block_key).is_some() {
                        let _ = l.s.save();
                    }
                }
                self.active_cmds.insert(
                    full_key,
                    ActiveCmd {
                        chat_id: chat_id.to_string(),
                        key: block_key.to_string(),
                        cmd: cmd.to_string(),
                        pty,
                        focus_pending: true,
                        was_pwd: false,
                        interrupted: false,
                        handed_off: false,
                        shown_once: false,
                    },
                );
                self.ctx.request_repaint();
            }
            Err(e) => self.toast(e),
        }
    }

    /// Остановить команду в мини-терминале (первое нажатие — Ctrl+C, повторное — kill).
    pub fn stop_code_block(&mut self, full_key: &str) {
        if let Some(c) = self.active_cmds.get_mut(full_key) {
            if !c.interrupted {
                c.interrupted = true;
                c.pty.send_ctrl_c();
            } else {
                c.pty.kill();
            }
            self.ctx.request_repaint();
        }
    }

    /// Проверяем завершившиеся мини-терминалы: сохраняем вывод в сессию и автоматически
    /// передаём результат агенту, чтобы он подхватил и продолжил диалог.
    fn poll_active_cmds(&mut self) {
        let done_keys: Vec<String> = self
            .active_cmds
            .iter()
            .filter(|(_, c)| c.pty.is_finished())
            .map(|(k, _)| k.clone())
            .collect();
        for full_key in done_keys {
            let Some(c) = self.active_cmds.remove(&full_key) else { continue };
            let output = c.pty.output();
            let code = c.pty.exit_code().unwrap_or(-1);
            if let Some(l) = self.live.get_mut(&c.chat_id) {
                l.s.cmd_runs.insert(
                    c.key.clone(),
                    crate::store::CmdLog {
                        command: c.cmd.clone(),
                        output: output.clone(),
                        exit_code: code,
                    },
                );
                let _ = l.s.save();
            }
            if !c.handed_off {
                self.handoff_command_result(&c.chat_id, &c.cmd, Some(code), &output);
            }
        }
    }

    /// Автоподхват результата мини-терминала агентом (без лишнего пузыря от пользователя).
    fn handoff_command_result(&mut self, chat_id: &str, cmd: &str, exit_code: Option<i32>, output: &str) {
        let Some(running) = self.live.get(chat_id).map(|l| l.running) else { return };
        let trimmed = tail_chars(output.trim(), 4000);
        let status_line = match exit_code {
            Some(code) => format!("Код выхода: {code}"),
            None => "Команда ещё выполняется (промежуточный вывод)".to_string(),
        };
        let out_block = if trimmed.is_empty() {
            "(вывод пуст)".to_string()
        } else {
            format!("```\n{trimmed}\n```")
        };
        let prompt = format!(
            "[my-agents] Пользователь выполнил команду в мини-терминале:\n```sh\n{cmd}\n```\n{status_line}\nВывод:\n{out_block}\n\nПрокомментируй результат и продолжи задачу."
        );
        if running {
            if let Some(l) = self.live.get_mut(chat_id) {
                l.queue.push(QueuedMsg {
                    id: uuid::Uuid::new_v4().to_string(),
                    text: prompt,
                    files: vec![],
                    at: Utc::now(),
                    silent: true,
                });
            }
            return;
        }
        let pick = {
            let Some(l) = self.live.get(chat_id) else { return };
            self.chat_pick(l)
        };
        let prefer = self.live.get(chat_id).map(|l| l.s.account.clone());
        let acc = match self.choose_account(pick.provider, prefer.as_deref(), pick.model.as_deref()) {
            Ok(a) => a,
            Err(e) => {
                self.toast(e);
                return;
            }
        };
        if self.open.as_deref() == Some(chat_id) {
            self.sync_session_pick(chat_id, &pick);
        }
        if let Some(l) = self.live.get_mut(chat_id) {
            l.retries = 0;
            l.model_retried = false;
            l.stopped_by_user = false;
            l.interrupt_for_queue = false;
            l.pending_thought_handoff = None;
        }
        self.dispatch_opts(chat_id, acc, prompt, vec![], false);
    }

    /// Отправить текст агенту чата на аккаунте `acc` (сам решает, нужен ли
    /// перезапуск и передача истории). Сообщение пользователя уже в переписке.
    fn dispatch(&mut self, id: &str, acc: Account, text: String, files: Vec<PathBuf>) {
        // Название по смыслу придумываем сразу по первому сообщению, не дожидаясь конца ответа:
        // иначе всё время, пока агент работает, чат называется копией запроса.
        let first = self.live.get(id).is_some_and(|l| !l.s.title_manual && !l.s.title_auto && is_first_turn(l));
        self.dispatch_opts(id, acc, text, files, true);
        if first {
            self.maybe_generate_title(id);
        }
    }

    fn dispatch_opts(&mut self, id: &str, acc: Account, text: String, files: Vec<PathBuf>, has_new_user: bool) {
        let model_name = {
            let s = &self.live[id].s;
            self.model_name(acc.provider, s.model.as_deref())
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let l = self.live.get_mut(id).unwrap();
        l.last_silent_prompt = if has_new_user { None } else { Some(text.clone()) };
        let now = Utc::now();
        let handoff = match ensure_agent_for_account(l, &acc, now, &tx, &ctx) {
            Ok(h) => h,
            Err(e) => {
                l.s.messages.push(Msg::Notice { text: e, at: now });
                let _ = l.s.save();
                return;
            }
        };
        let thoughts = l.pending_thought_handoff.take();
        let user_count = l.s.messages.iter().filter(|m| matches!(m, Msg::User { .. })).count();
        let prior_users = if has_new_user { user_count > 1 } else { user_count >= 1 };
        // «/навык» должен стоять в начале сообщения, иначе CLI его не узнает.
        let to_send = if handoff && prior_users && !text.starts_with('/') {
            let _ = l.s.write_history(has_new_user);
            l.s.handoff_prompt_opts(
                &format!("{} ({model_name})", acc.provider.name()),
                &text,
                has_new_user,
                thoughts.as_ref().map(|(w, t)| (w.as_str(), t.as_str())),
            )
        } else if !text.starts_with('/') {
            match thoughts.or_else(|| trailing_switch_unfinished_thinking(&l.s.messages)) {
                Some((who, th)) => prepend_unfinished_thinking(&who, &th, &text),
                None => text,
            }
        } else {
            text
        };
        l.s.handoff_pending = false;
        l.s.messages.push(Msg::Assistant {
            account: acc.id.clone(),
            provider: acc.provider,
            model: model_name,
            effort: l.s.effort.clone(),
            parts: vec![],
            at: now,
            done: false,
            error: None,
        });
        l.running = true;
        let _ = l.s.save();
        let msg_id = if has_new_user {
            l.s.messages.iter().rev().find_map(|m| match m {
                Msg::User { uuid, .. } => uuid.clone(),
                _ => None,
            })
        } else {
            None
        };
        if let Some(a) = l.agent.as_mut() {
            a.prompt_as(&to_send, &files, msg_id.as_deref().unwrap_or(""));
        }
        let folder = l.s.folder.clone();
        self.invalidate_chats(&folder);
        self.remote_dirty_chats.insert(id.to_string());
        self.remote_snapshot_dirty = true;
        self.flush_remote_now();
    }

    /// Подобрать запасной аккаунт того же провайдера и отметить упавший до сброса лимита.
    fn pick_failover_account(&mut self, id: &str, failed_account: &str) -> Option<Account> {
        let l = self.live.get(id)?;
        if l.retries >= 3 {
            return None;
        }
        let (provider, model) = (l.s.provider.unwrap_or(Provider::Claude), l.s.model.clone());
        let soon = Utc::now() + chrono::Duration::minutes(20);
        let reset = self.accounts.get(failed_account).and_then(|st| st.limits.iter().filter_map(|x| x.resets_at).filter(|t| *t > Utc::now()).min());
        if let Some(st) = self.accounts.get_mut(failed_account) {
            st.blocked_until = Some(reset.unwrap_or(soon).min(Utc::now() + chrono::Duration::hours(12)).max(soon));
        }
        self.probe(failed_account);
        let acc = self.choose_account(provider, None, model.as_deref()).ok()?;
        (acc.id != failed_account).then_some(acc)
    }

    /// Ответ упал из-за лимита до начала работы: помечаем аккаунт и молча повторяем
    /// последнее сообщение на следующем аккаунте пула (сохранив размышления, если они уже были).
    fn failover(&mut self, id: &str, failed_account: &str) -> bool {
        let Some((text, files, has_new_user)) = self.live.get(id).and_then(|l| {
            if let Some(p) = &l.last_silent_prompt {
                return Some((p.clone(), vec![], false));
            }
            l.s.messages.iter().rev().find_map(|m| match m {
                Msg::User { text, files, .. } => Some((text.clone(), files.iter().map(PathBuf::from).collect::<Vec<_>>(), true)),
                _ => None,
            })
        }) else {
            return false;
        };
        let Some(acc) = self.pick_failover_account(id, failed_account) else { return false };
        let l = self.live.get_mut(id).unwrap();
        // Убираем неудачный ответ — пользователь видит только удачный, но забираем его размышления.
        if let Some(i) = l.s.messages.iter().rposition(|m| matches!(m, Msg::Assistant { .. })) {
            let removed = l.s.messages.remove(i);
            if let Some(th) = take_unfinished_thinking(&removed) {
                l.pending_thought_handoff = Some(th);
            }
        }
        if let Some(mut a) = l.agent.take() {
            a.kill();
        }
        l.agent_account = None;
        l.retries += 1;
        self.dispatch_opts(id, acc, text, files, has_new_user);
        true
    }

    /// Лимит исчерпан посреди работы (инструменты уже выполнялись): сохраняем сделанное
    /// и последние размышления в history.md и бесшовно продолжаем на следующем аккаунте.
    fn failover_midturn(&mut self, id: &str, failed_account: &str) -> bool {
        let Some(acc) = self.pick_failover_account(id, failed_account) else { return false };
        let model_name = {
            let s = &self.live[id].s;
            self.model_name(acc.provider, s.model.as_deref())
        };
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let l = self.live.get_mut(id).unwrap();
        strip_trailing_limit_text(l);
        finish_turn(l, None);
        if let Some(mut a) = l.agent.take() {
            a.kill();
        }
        l.agent_account = None;
        l.s.handoff_pending = true;
        l.restart_needed = true;
        l.retries += 1;
        let now = Utc::now();
        if let Err(e) = ensure_agent_for_account(l, &acc, now, &tx, &ctx) {
            l.s.messages.push(Msg::Notice { text: e, at: now });
            let _ = l.s.save();
            return true;
        }
        let _ = l.s.write_history(false);
        let cont = "Предыдущая модель прервалась на середине работы из-за лимита. Изучи историю и её последние размышления («💭»), затем продолжи выполнение задачи пользователя с того места, на котором она остановилась.";
        let to_send = l.s.handoff_prompt_opts(&format!("{} ({model_name})", acc.provider.name()), cont, false, None);
        l.s.handoff_pending = false;
        l.s.messages.push(Msg::Assistant {
            account: acc.id.clone(),
            provider: acc.provider,
            model: model_name,
            effort: l.s.effort.clone(),
            parts: vec![],
            at: now,
            done: false,
            error: None,
        });
        l.running = true;
        let _ = l.s.save();
        if let Some(a) = l.agent.as_mut() {
            a.prompt_as(&to_send, &[], "");
        }
        let folder = l.s.folder.clone();
        self.invalidate_chats(&folder);
        true
    }

    /// Модель не подошла аккаунту (например, на бесплатном тарифе): один раз пробуем
    /// следующую основную модель и говорим об этом в чате.
    fn switch_model_and_retry(&mut self, id: &str) -> bool {
        let Some(l) = self.live.get(id) else { return false };
        let provider = l.s.provider.unwrap_or(Provider::Claude);
        let old = l.s.model.clone();
        let (main, _) = self.split_models(provider);
        let usable: Vec<&ModelInfo> = main.iter().filter(|m| m.id != "default").collect();
        let cur = old.as_ref().and_then(|o| usable.iter().position(|m| &m.id == o));
        let next = match cur {
            Some(i) if i + 1 < usable.len() => usable.get(i + 1),
            _ => usable.iter().find(|m| Some(&m.id) != old.as_ref()),
        };
        let Some(next) = next.map(|m| (*m).clone()) else { return false };
        let Some((text, files, has_new_user)) = (if let Some(p) = &l.last_silent_prompt {
            Some((p.clone(), vec![], false))
        } else {
            l.s.messages.iter().rev().find_map(|m| match m {
                Msg::User { text, files, .. } => Some((text.clone(), files.iter().map(PathBuf::from).collect::<Vec<_>>(), true)),
                _ => None,
            })
        }) else {
            return false;
        };
        let prefer = l.s.account.clone();
        let Ok(acc) = self.choose_account(provider, Some(&prefer), Some(&next.id)) else { return false };
        let old_name = self.model_name(provider, old.as_deref());
        let l = self.live.get_mut(id).unwrap();
        l.model_retried = true;
        if let Some(i) = l.s.messages.iter().rposition(|m| matches!(m, Msg::Assistant { .. })) {
            let removed = l.s.messages.remove(i);
            if let Some(th) = take_unfinished_thinking(&removed) {
                l.pending_thought_handoff = Some(th);
            }
        }
        if let Some(mut a) = l.agent.take() {
            a.kill();
        }
        l.agent_account = None;
        l.restart_needed = true;
        l.s.model = Some(next.id.clone());
        l.s.effort = match &l.s.effort {
            Some(e) if next.efforts.contains(e) => Some(e.clone()),
            _ => next.default_effort.clone(),
        };
        if !next.fast {
            l.s.fast = false;
        }
        let msg = format!("{} «{old_name}» {} «{}».", crate::i18n::t("Модель", "Model"), crate::i18n::t("недоступна для этого аккаунта, переключаюсь на", "is not available for this account, switching to"), next.name);
        l.s.messages.push(Msg::Notice { text: msg, at: Utc::now() });
        let _ = l.s.save();
        if self.pick.model == old {
            self.pick.model = Some(next.id.clone());
            self.pick.effort = next.default_effort.clone();
            self.save_pick();
        }
        self.dispatch_opts(id, acc, text, files, has_new_user);
        true
    }

    pub fn stop(&mut self) {
        let Some(id) = self.open.clone() else { return };
        if let Some(l) = self.live.get_mut(&id) {
            l.stopped_by_user = true;
            l.interrupt_for_queue = false;
            if let Some(a) = l.agent.as_mut() {
                a.interrupt();
            }
            self.remote_dirty_chats.insert(id);
            self.flush_remote_now();
        }
    }

    pub fn answer(&mut self, chat: &str, req_idx: usize, option: &str) {
        let Some(l) = self.live.get_mut(chat) else { return };
        if req_idx >= l.approvals.len() {
            return;
        }
        let req = l.approvals.remove(req_idx);
        if let Some(a) = l.agent.as_mut() {
            a.answer(&req, option);
        }
        self.remote_dirty_chats.insert(chat.to_string());
        self.remote_snapshot_dirty = true;
        self.flush_remote_now();
    }

    /// Ответ на вопрос агента; None — отказаться отвечать.
    pub fn answer_ask(&mut self, chat: &str, idx: usize, answers: Option<Vec<Vec<String>>>) {
        let Some(l) = self.live.get_mut(chat) else { return };
        if idx >= l.asks.len() {
            return;
        }
        let req = l.asks.remove(idx);
        // След в переписке: что спросили и что ответили (как карточка «ответ получен» в Claude).
        let asked: Vec<Part> = req
            .questions
            .iter()
            .enumerate()
            .filter(|(_, q)| !q.secret && !q.question.trim().is_empty())
            .map(|(i, q)| Part::Asked { question: q.question.trim().to_string(), answer: answers.as_ref().and_then(|a| a.get(i)).map(|a| a.join(", ")).unwrap_or_default() })
            .collect();
        if !asked.is_empty() {
            if let Some(Msg::Assistant { parts, .. }) = l.s.last_assistant() {
                parts.extend(asked);
            }
        }
        self.ask_drafts.remove(&req.id.to_string());
        self.ask_seen.remove(&req.id.to_string());
        if let Some(a) = l.agent.as_mut() {
            a.answer_ask(&req, answers.as_deref());
        }
        self.remote_dirty_chats.insert(chat.to_string());
        self.remote_snapshot_dirty = true;
        self.flush_remote_now();
    }

    fn set_commands(&mut self, p: Provider, mut c: Vec<(String, String)>) {
        merge_skills_into(&mut c, &self.user_skills);
        if self.commands.get(&p) != Some(&c) {
            save_commands(p, &c);
            self.commands.insert(p, c);
        }
    }

    // ---------- события ----------

    pub fn pump(&mut self) {
        while let Ok((key, ev)) = self.rx.try_recv() {
            if let Some(acc) = key.strip_prefix("acc:") {
                self.on_account_event(acc.to_string(), ev);
            } else if let Some(acc) = key.strip_prefix("login:") {
                self.on_login_event(acc.to_string(), ev);
            } else if key == "mcp-sync:" {
                match ev {
                    AgentEvent::Commands(skills) => {
                        self.user_skills = skills;
                        for p in Provider::ALL {
                            let mut cur = self.commands.get(&p).cloned().unwrap_or_default();
                            merge_skills_into(&mut cur, &self.user_skills);
                            self.commands.insert(p, cur);
                        }
                    }
                    AgentEvent::Notice(_) => {
                        for c in self.active_cmds.values_mut() {
            c.pty.kill();
        }
        self.active_cmds.clear();
        for l in self.live.values_mut() {
                            l.restart_needed = true;
                        }
                    }
                    _ => {}
                }
            } else if key == "attach:" {
                if let AgentEvent::Notice(list) = ev {
                    for l in list.lines().filter(|l| !l.trim().is_empty()) {
                        let p = PathBuf::from(l.trim());
                        if !self.attachments.contains(&p) {
                            self.attachments.push(p);
                        }
                    }
                }
            } else if key == crate::dictation::SINK_KEY {
                if let AgentEvent::Notice(res) = ev {
                    self.on_dictation(&res);
                }
            } else if let Some(rest) = key.strip_prefix("suggest:") {
                if let AgentEvent::Notice(raw) = ev {
                    self.on_suggestion(rest, &raw);
                }
            } else if let Some(chat_id) = key.strip_prefix("title:") {
                if let AgentEvent::Notice(title) = ev {
                    self.on_title_generated(chat_id.to_string(), title);
                }
            } else if let Some(node) = key.strip_prefix("imp:") {
                if let AgentEvent::Notice(msg) = ev {
                    self.on_imported(node.to_string(), msg);
                }
            } else if let Some(parent) = key.strip_prefix("pick:") {
                if let AgentEvent::Notice(p) = ev {
                    self.on_folder_picked(&parent.to_string(), p);
                }
            } else {
                // Только события текущего запуска агента этого чата.
                let (chat, gen) = key.split_once('#').unwrap_or((key.as_str(), ""));
                if self.live.get(chat).is_some_and(|l| l.gen.to_string() == gen) {
                    let chat = chat.to_string();
                    self.on_chat_event(&chat, ev);
                }
            }
        }
        self.poll_active_cmds();
        self.pump_remote();
        // Плановое обновление лимитов.
        if self.last_tick.elapsed() > Duration::from_secs(10) {
            self.last_tick = Instant::now();
            let due: Vec<String> = self
                .cfg
                .accounts
                .iter()
                .filter(|a| {
                    let active = self.live.values().any(|l| l.agent_account.as_deref() == Some(a.id.as_str()));
                    let every = if active { LIMITS_EVERY_ACTIVE } else { LIMITS_EVERY };
                    self.accounts.get(&a.id).is_some_and(|s| s.status.logged_in == Some(true) && !s.probing && s.limits_at.is_none_or(|t| t.elapsed() > every))
                })
                .map(|a| a.id.clone())
                .collect();
            for id in due {
                self.probe(&id);
            }
        }
    }

    fn on_account_event(&mut self, acc: String, ev: AgentEvent) {
        let st = self.accounts.entry(acc.clone()).or_default();
        match ev {
            AgentEvent::Status(s) => {
                if s.logged_in.is_some() {
                    st.status.logged_in = s.logged_in;
                }
                if s.who.is_some() {
                    st.status.who = s.who;
                }
                if s.plan.is_some() {
                    st.status.plan = s.plan;
                }
            }
            AgentEvent::Catalog(c) => {
                save_catalog(&acc, &c);
                st.catalog = c;
                self.fix_pick();
            }
            AgentEvent::Limits(l) => {
                if l.iter().all(|x| x.used_pct < FULL) {
                    st.blocked_until = None;
                }
                st.limits = l;
                st.limits_at = Some(Instant::now());
                self.remote_snapshot_dirty = true;
            }
            AgentEvent::Notice(n) if n == "__probe_done" => st.probing = false,
            AgentEvent::Commands(c) => {
                if let Some(p) = self.cfg.account(&acc).map(|a| a.provider) {
                    self.set_commands(p, c);
                }
            }
            _ => {}
        }
    }

    fn on_login_event(&mut self, acc: String, ev: AgentEvent) {
        let done = {
            let st = self.accounts.entry(acc.clone()).or_default();
            let Some(l) = st.login.as_mut() else { return };
            match ev {
                AgentEvent::LoginLine(s) => {
                    l.lines.push(s);
                    None
                }
                AgentEvent::LoginUrl(u) => {
                    l.url = Some(u);
                    None
                }
                AgentEvent::LoginDone(ok) => {
                    l.done = Some(ok);
                    Some(ok)
                }
                _ => None,
            }
        };
        if let Some(ok) = done {
            let st = self.accounts.get_mut(&acc).unwrap();
            if ok {
                st.status.logged_in = Some(true);
                st.blocked_until = None;
            }
            st.probing = false;
            self.probe(&acc);
        }
    }

    fn on_chat_event(&mut self, id: &str, ev: AgentEvent) {
        let mut limits_for: Option<(String, Vec<Limit>)> = None;
        let mut catalog_for: Option<(String, Vec<ModelInfo>)> = None;
        let mut try_failover: Option<(String, bool, Option<String>)> = None;
        let mut try_model_switch = false;
        let mut trigger_title = false;
        let mut trigger_suggest = false;
        let mut commands_for: Option<Vec<(String, String)>> = None;
        let mut drain_queue = false;
        let mut dispatch_fallback: Option<QueuedMsg> = None;
        let mut notify_ev: Option<crate::notify::NotifyEvent> = None;
        let mut mark_snapshot_dirty = false;
        {
            let Some(l) = self.live.get_mut(id) else { return };
            let account = l.agent_account.clone().unwrap_or_else(|| l.s.account.clone());
            let chat_title = l.s.title.clone();
            let chat_folder = l.s.folder.to_string_lossy().into_owned();
            let prov_name = l.s.provider.map(|p| p.name()).unwrap_or("Agent");
            let mut save = begin_claude_background_turn(l, &ev);
            mark_snapshot_dirty |= save;
            match ev {
                AgentEvent::Started { native_id, .. } => {
                    if let Some(g) = l.s.segments.last_mut() {
                        if g.account == account && g.native_id.is_none() {
                            g.native_id = Some(native_id);
                            save = true;
                        }
                    }
                }
                AgentEvent::TextDelta { key, text } => with_parts(l, |parts| match parts.last_mut() {
                    Some(Part::Text { key: k, text: t }) if *k == key => t.push_str(&text),
                    _ => parts.push(Part::Text { key, text }),
                }),
                AgentEvent::TextFull { key, text } => with_parts(l, |parts| {
                    if let Some(Part::Text { text: t, .. }) = parts.iter_mut().rev().find(|p| matches!(p, Part::Text { key: k, .. } if *k == key)) {
                        *t = text;
                    } else {
                        parts.push(Part::Text { key, text });
                    }
                }),
                // Пустые «размышления» не показываем: только текст, и не с пробелов.
                AgentEvent::ThinkingDelta(d) => with_parts(l, |parts| add_thinking(parts, d)),
                AgentEvent::Plan(items) => with_parts(l, |parts| set_plan(parts, items)),
                AgentEvent::Commands(c) => commands_for = Some(c),
                AgentEvent::Ask(r) => {
                    let body = r
                        .questions
                        .first()
                        .map(|q| q.question.clone())
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| r.detail.clone());
                    notify_ev = Some(crate::notify::NotifyEvent {
                        kind: crate::notify::NotifyKind::Ask,
                        title: format!("{prov_name} {}", crate::i18n::t("задаёт вопрос", "asks a question")),
                        subtitle: Some(chat_title.clone()),
                        body,
                        chat_id: Some(id.to_string()),
                        folder: Some(chat_folder.clone()),
                    });
                    mark_snapshot_dirty = true;
                    l.asks.push(r);
                }
                AgentEvent::ToolStart { id: tid, title, detail, files } => with_parts(l, |parts| {
                    if !parts.iter().any(|p| matches!(p, Part::Tool { id, .. } if *id == tid)) {
                        parts.push(Part::Tool { id: tid, title, detail, status: ToolStatus::Running, output: String::new(), files });
                    }
                }),
                AgentEvent::ToolEnd { id: tid, ok, output } => {
                    let out: String = output.replace('\r', "").chars().take(4000).collect();
                    for m in l.s.messages.iter_mut().rev() {
                        if let Msg::Assistant { parts, .. } = m {
                            if let Some(Part::Tool { status, output: o, .. }) = parts.iter_mut().find(|p| matches!(p, Part::Tool { id, .. } if *id == tid)) {
                                *status = if ok { ToolStatus::Ok } else { ToolStatus::Failed };
                                *o = out;
                                break;
                            }
                        }
                    }
                }
                AgentEvent::Approval(r) => {
                    let body = if r.detail.trim().is_empty() {
                        r.title.clone()
                    } else {
                        format!("{}: {}", r.title, r.detail)
                    };
                    notify_ev = Some(crate::notify::NotifyEvent {
                        kind: crate::notify::NotifyKind::Approval,
                        title: format!("{prov_name} {}", crate::i18n::t("просит разрешение", "asks for permission")),
                        subtitle: Some(chat_title.clone()),
                        body,
                        chat_id: Some(id.to_string()),
                        folder: Some(chat_folder.clone()),
                    });
                    mark_snapshot_dirty = true;
                    l.approvals.push(r);
                }
                AgentEvent::SteerFailed { id: msg_id, text, files } => {
                    rollback_steered_user(l, &msg_id);
                    save = true;
                    let item = QueuedMsg { id: msg_id, text, files, at: Utc::now(), silent: false };
                    if l.running {
                        l.queue.insert(0, item);
                    } else {
                        dispatch_fallback = Some(item);
                    }
                }
                AgentEvent::TurnDone { error } if l.running || l.s.provider != Some(Provider::Claude) => {
                    // Лимит исчерпан — перенесём на другой аккаунт (и до ответа, и посреди работы).
                    let empty = matches!(l.s.messages.last(), Some(Msg::Assistant { parts, .. }) if no_real_answer(parts));
                    let limit_err = error.as_deref().is_some_and(is_limit_error) || last_text_is_limit_error(l);
                    if limit_err && !l.background_turn {
                        l.running = false;
                        l.interrupt_for_queue = false;
                        try_failover = Some((account.clone(), empty, error));
                    } else if error.as_deref().is_some_and(is_model_unavailable_error) && empty && !l.model_retried && !l.background_turn {
                        l.running = false;
                        l.interrupt_for_queue = false;
                        try_model_switch = true;
                    } else {
                        let for_queue = std::mem::take(&mut l.interrupt_for_queue);
                        let user_stopped = std::mem::take(&mut l.stopped_by_user);
                        // После «Стоп» CLI отвечает ошибкой вроде error_during_execution — это не сбой.
                        let effective_err = if for_queue || user_stopped {
                            None
                        } else {
                            error
                        };
                        drain_queue = !l.queue.is_empty() && !user_stopped && (for_queue || effective_err.is_none());
                        let reply_preview = last_assistant_preview(l);
                        let err_for_notify = effective_err.clone();
                        finish_turn(l, effective_err);
                        save = true;
                        mark_snapshot_dirty = true;
                        if err_for_notify.is_none() && !l.s.title_manual && !l.s.title_auto && is_first_turn(l) {
                            trigger_title = true;
                        }
                        if err_for_notify.is_none() && !for_queue && !user_stopped && l.asks.is_empty() && l.queue.is_empty() {
                            trigger_suggest = true;
                        }
                        if !for_queue && !user_stopped {
                            if let Some(e) = err_for_notify {
                                notify_ev = Some(crate::notify::NotifyEvent {
                                    kind: crate::notify::NotifyKind::Error,
                                    title: format!("{prov_name} · {}", crate::i18n::t("Ошибка", "Error")),
                                    subtitle: Some(chat_title.clone()),
                                    body: e,
                                    chat_id: Some(id.to_string()),
                                    folder: Some(chat_folder.clone()),
                                });
                            } else if !drain_queue {
                                notify_ev = Some(crate::notify::NotifyEvent {
                                    kind: crate::notify::NotifyKind::Reply,
                                    title: format!("{prov_name} · {chat_title}"),
                                    subtitle: None,
                                    body: reply_preview.unwrap_or_else(|| crate::i18n::t("Ответ готов", "Reply ready").into()),
                                    chat_id: Some(id.to_string()),
                                    folder: Some(chat_folder.clone()),
                                });
                            }
                        }
                    }
                }
                // size = 0: агент знает только сколько занято, размер окна прежний.
                AgentEvent::Context { used, size } => {
                    let size = if size > 0 { size } else { l.context.map(|c| c.1).unwrap_or(0) };
                    l.context = Some((used, size));
                    l.s.context = l.context;
                }
                AgentEvent::Limits(x) => limits_for = Some((account.clone(), x)),
                AgentEvent::Catalog(c) => catalog_for = Some((account.clone(), c)),
                AgentEvent::Notice(n) => {
                    l.s.messages.push(Msg::Notice { text: n, at: Utc::now() });
                    save = true;
                }
                AgentEvent::Exited(err) => {
                    l.agent = None;
                    l.agent_account = None;
                    l.interrupt_for_queue = false;
                    l.stopped_by_user = false;
                    if l.running {
                        let e = match err {
                            Some(e) if !e.trim().is_empty() => format!("Агент завершился: {e}"),
                            _ => "Агент завершился, не закончив ответ".into(),
                        };
                        let empty = matches!(l.s.messages.last(), Some(Msg::Assistant { parts, .. }) if no_real_answer(parts));
                        if is_limit_error(&e) && !l.background_turn {
                            l.running = false;
                            try_failover = Some((account.clone(), empty, Some(e)));
                        } else if is_model_unavailable_error(&e) && empty && !l.model_retried && !l.background_turn {
                            l.running = false;
                            try_model_switch = true;
                        } else {
                            finish_turn(l, Some(e));
                            save = true;
                        }
                    }
                }
                _ => {}
            }
            if save {
                let _ = l.s.save();
            }
        }
        if let Some(c) = commands_for {
            if let Some(p) = self.live.get(id).and_then(|l| l.s.provider) {
                self.set_commands(p, c);
            }
        }
        if let Some((acc, x)) = limits_for {
            mark_snapshot_dirty = true;
            if let Some(st) = self.accounts.get_mut(&acc) {
                if x.iter().all(|l| l.used_pct < FULL) {
                    st.blocked_until = None;
                }
                st.limits = x;
                st.limits_at = Some(Instant::now());
            }
        }
        if let Some((acc, c)) = catalog_for {
            mark_snapshot_dirty = true;
            save_catalog(&acc, &c);
            if let Some(st) = self.accounts.get_mut(&acc) {
                st.catalog = c;
            }
        }
        if try_model_switch && !self.switch_model_and_retry(id) {
            if let Some(l) = self.live.get_mut(id) {
                l.running = true;
                finish_turn(l, Some(crate::i18n::t("Модель недоступна для этого аккаунта. Выбери другую модель в поле ввода.", "Model is not available for this account. Pick another model in the input bar.").into()));
                let _ = l.s.save();
            }
        }
        if let Some((acc, empty, orig_err)) = try_failover {
            let ok = if empty { self.failover(id, &acc) } else { self.failover_midturn(id, &acc) };
            if !ok {
                let fallback = crate::i18n::t("Лимит аккаунта исчерпан", "Account limit reached");
                let msg = self
                    .live
                    .get(id)
                    .and_then(|l| l.s.provider)
                    .and_then(|p| self.choose_account(p, None, None).err())
                    .or(orig_err)
                    .unwrap_or_else(|| fallback.into());
                if let Some(l) = self.live.get_mut(id) {
                    l.running = true;
                    finish_turn(l, Some(msg));
                    let _ = l.s.save();
                }
            }
        }
        if let Some(ev) = notify_ev {
            if let Some(srv) = self.remote.as_ref() {
                let k = match ev.kind {
                    crate::notify::NotifyKind::Reply => "reply",
                    crate::notify::NotifyKind::Approval => "approval",
                    crate::notify::NotifyKind::Ask => "ask",
                    crate::notify::NotifyKind::Error => "error",
                    crate::notify::NotifyKind::Test => "test",
                };
                srv.broadcast_event(k, id, &ev.title, &ev.body);
            }
            self.notifier.send(&self.cfg.notify, &self.cfg.remote, self.window_focused, ev);
        }
        self.remote_dirty_chats.insert(id.to_string());
        if mark_snapshot_dirty {
            self.remote_snapshot_dirty = true;
        }
        if trigger_title {
            self.maybe_generate_title(id);
        }
        if trigger_suggest {
            self.maybe_generate_suggestion(id);
        }
        if let Some(item) = dispatch_fallback {
            self.dispatch_queued_item(id, item, false);
        } else if drain_queue {
            self.dispatch_next_queued(id);
        }
    }

    /// Короткое название чата по смыслу первого сообщения (как в Claude): запускается сразу при отправке,
    /// а если не вышло — повторно после первого ответа.
    fn maybe_generate_title(&mut self, id: &str) {
        if self.title_in_flight.contains(id) {
            return;
        }
        let Some(l) = self.live.get(id) else { return };
        if l.s.title_manual || l.s.title_auto {
            return;
        }
        // Название — только по самому первому сообщению. Если оно пустое/приветствие, чат
        // остаётся с заголовком-первым-сообщением и посреди разговора не переименовывается.
        let user_text = l
            .s
            .messages
            .iter()
            .find_map(|m| match m {
                Msg::User { text, steered: false, .. } => Some(text.as_str()),
                _ => None,
            })
            .filter(|t| is_substantive_for_title(t))
            .map(|t| head_chars(t.trim(), 600));
        let Some(user_text) = user_text else {
            return;
        };
        let assistant_preview = last_assistant_preview(l).map(|s| head_chars(s.trim(), 400)).unwrap_or_default();
        let (chat_provider, chat_account) = (l.s.provider, l.s.account.clone());

        // Берём быстрый доступный аккаунт: приоритет Claude Haiku, затем Codex, затем Gemini.
        let picked = self.helper_account(chat_provider, &chat_account);
        let Ok(acc) = picked else { return };
        let Some(cmd) = acc.provider.command() else { return };

        self.title_in_flight.insert(id.to_string());
        let sink = self.sink(&format!("title:{id}"));
        let reply_part = if assistant_preview.is_empty() { String::new() } else { format!("Ответ агента:\n{assistant_preview}") };
        let prompt = format!(
            "Придумай короткое понятное название чата по смыслу (2–5 слов, без кавычек, без точки в конце, на языке запроса пользователя). Верни ТОЛЬКО само название и больше ничего.\n\nЗапрос пользователя:\n{user_text}\n\n{reply_part}"
        );
        std::thread::spawn(move || {
            // Зависший CLI не должен вечно держать заглушку вместо названия.
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(run_title_cli(&acc, &cmd, &prompt));
            });
            let raw = rx.recv_timeout(Duration::from_secs(40)).ok().flatten();
            let generated = raw.and_then(|raw| sanitize_generated_title(&raw));
            sink.send(AgentEvent::Notice(generated.unwrap_or_default()));
        });
    }

    /// Аккаунт для мелких служебных запросов (название чата, подсказка): сначала тот провайдер и аккаунт,
    /// в котором идёт сам чат, чтобы не тратить лимит чужого; потом остальные.
    fn helper_account(&self, chat_provider: Option<Provider>, chat_account: &str) -> Result<Account, String> {
        let mut order: Vec<Provider> = chat_provider.into_iter().collect();
        for p in [Provider::Claude, Provider::Codex, Provider::Gemini] {
            if !order.contains(&p) {
                order.push(p);
            }
        }
        let mut last = Err("нет аккаунтов".to_string());
        for p in order {
            let model = (p == Provider::Claude).then_some("haiku");
            last = self.choose_account(p, Some(chat_account), model);
            if last.is_ok() {
                break;
            }
        }
        last
    }

    fn on_title_generated(&mut self, id: String, title: String) {
        self.title_in_flight.remove(&id);
        let clean = title.trim();
        if clean.is_empty() {
            return;
        }
        let folder = {
            let Some(l) = self.live.get_mut(&id) else { return };
            if l.s.title_manual {
                return;
            }
            l.s.title = clean.to_string();
            l.s.title_auto = true;
            let _ = l.s.save();
            l.s.folder.clone()
        };
        self.invalidate_chats(&folder);
        self.remote_snapshot_dirty = true;
        notify_browser_group_rename(&id, clean);
    }

    /// После ответа агента просим быструю модель предсказать следующее сообщение пользователя
    /// (в его манере) и, если агент задал вопрос, предложить короткие ответы-кнопки.
    fn maybe_generate_suggestion(&mut self, id: &str) {
        if !self.cfg.prompt_suggestions || self.suggest_in_flight.contains(id) {
            return;
        }
        let Some(l) = self.live.get(id) else { return };
        let Some(reply) = last_assistant_preview(l) else { return };
        let users: Vec<String> = l
            .s
            .messages
            .iter()
            .filter_map(|m| match m {
                Msg::User { text, .. } if !text.trim().is_empty() => Some(head_chars(text.trim(), 300)),
                _ => None,
            })
            .collect();
        let recent: Vec<&String> = users.iter().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect();
        if recent.is_empty() {
            return;
        }
        let n_msgs = l.s.messages.len();
        let history = recent.iter().map(|u| format!("- {u}")).collect::<Vec<_>>().join("\n");
        let reply_tail = tail_chars(reply.trim(), 1500);
        let (chat_provider, chat_account) = (l.s.provider, l.s.account.clone());
        let picked = self.helper_account(chat_provider, &chat_account);
        let Ok(acc) = picked else { return };
        let Some(cmd) = acc.provider.command() else { return };
        self.suggest_in_flight.insert(id.to_string());
        let sink = self.sink(&format!("suggest:{id}:{n_msgs}"));
        let prompt = format!(
            "Ты помогаешь пользователю быстрее отвечать агенту. Ниже — последние сообщения пользователя (по ним видно, как он пишет) и последний ответ агента.\n\n\
Верни РОВНО одну строку, без пояснений:\n\
ПОДСКАЗКА: <самое вероятное следующее сообщение пользователя, 2–12 слов, на его языке и в его манере (регистр, сленг, пунктуация), от первого лица пользователя; если очевидного продолжения нет — «-»>\n\n\
Сообщения пользователя:\n{history}\n\nПоследний ответ агента:\n{reply_tail}"
        );
        std::thread::spawn(move || {
            let raw = run_title_cli(&acc, &cmd, &prompt).unwrap_or_default();
            sink.send(AgentEvent::Notice(raw));
        });
    }

    /// Нажали микрофон: начать запись (текст пойдёт в поле по ходу речи) или остановить её.
    pub fn toggle_dictation(&mut self) {
        let sink = self.sink(crate::dictation::SINK_KEY);
        let (target, base) = (self.open.clone(), self.composer.clone());
        self.dictation.toggle(target, base, &sink);
    }

    /// Esc во время записи: бросить диктовку и вернуть поле ввода как было.
    pub fn cancel_dictation(&mut self) {
        let base = self.dictation.base.clone();
        self.dictation.cancel();
        self.set_dictated_text(&base);
        self.quote_dictating = false;
    }

    /// Микрофон в поле ответа на цитату: текст идёт туда, а не в основное поле. Пока диктует основное поле, не вмешиваемся.
    pub fn toggle_dictation_for_quote(&mut self) {
        if self.dictation.is_busy() && !self.quote_dictating {
            return;
        }
        let base = self.quote.as_ref().map(|q| q.reply.clone()).unwrap_or_default();
        let sink = self.sink(crate::dictation::SINK_KEY);
        self.quote_dictating = true;
        let target = self.open.clone();
        self.dictation.toggle(target, base, &sink);
        if !self.dictation.is_busy() {
            self.quote_dictating = false;
        }
    }

    /// Записать текст диктовки в поле ввода того чата, где диктуют.
    fn set_dictated_text(&mut self, full: &str) {
        if self.quote_dictating {
            if let Some(q) = self.quote.as_mut() {
                q.reply = full.to_string();
            }
            return;
        }
        let target = self.dictation.target.clone();
        self.dictation.cursor_dirty = true;
        if target == self.open {
            self.composer = full.to_string();
        } else {
            self.composer_drafts.entry(target.unwrap_or_default()).or_default().text = full.to_string();
        }
    }

    fn on_dictation(&mut self, raw: &str) {
        use crate::dictation::{compose, Event};
        let Some(ev) = self.dictation.handle(raw) else { return };
        match ev {
            Event::Ready => {}
            Event::Partial(t) => {
                if self.dictation.is_busy() {
                    let full = compose(&self.dictation.base, &t);
                    self.set_dictated_text(&full);
                }
            }
            Event::Final(Some(t)) => {
                if t.trim().is_empty() {
                    let base = self.dictation.base.clone();
                    self.set_dictated_text(&base);
                    self.toast(crate::i18n::t("Речь не распознана", "No speech recognized"));
                } else {
                    let full = compose(&self.dictation.base, &t);
                    self.set_dictated_text(&full);
                }
            }
            Event::Final(None) => {}
            Event::Status(s) => self.toast(s),
            Event::Error(e) => self.toast(format!("{}: {e}", crate::i18n::t("Диктовка", "Dictation"))),
            Event::Exit => {}
        }
        if !self.dictation.is_busy() {
            self.quote_dictating = false;
        }
    }

    fn on_suggestion(&mut self, key_rest: &str, raw: &str) {
        let Some((chat, n)) = key_rest.rsplit_once(':') else { return };
        self.suggest_in_flight.remove(chat);
        let Ok(n) = n.parse::<usize>() else { return };
        // Пока считалась подсказка, чат мог уйти дальше: тогда она устарела.
        let fresh = self.live.get(chat).is_some_and(|l| !l.running && l.s.messages.len() == n && l.asks.is_empty());
        if !fresh || !self.cfg.prompt_suggestions {
            return;
        }
        let Some(text) = parse_suggestion(raw) else { return };
        self.suggest = Some(Suggest { chat: chat.to_string(), text: Some(text) });
    }

    pub fn shutdown(&mut self) {
        self.stop_remote();
        self.save_pick();
        self.save_drafts();
        for c in self.active_cmds.values_mut() {
            c.pty.kill();
        }
        self.active_cmds.clear();
        for l in self.live.values_mut() {
            if let Some(mut a) = l.agent.take() {
                a.kill();
            }
        }
        for st in self.accounts.values_mut() {
            if let Some(LoginState { proc: Some(p), .. }) = st.login.take() {
                p.kill();
            }
        }
    }
}

/// Находит активный токен «/имя» прямо перед кареткой (в начале текста или после пробела/переноса).
/// Пути вида «/home/user/file» (со вторым «/») не считаются командой.
pub fn active_slash_token(text: &str, cursor_chars: usize) -> Option<(usize, usize, &str)> {
    let cursor_byte = text
        .char_indices()
        .nth(cursor_chars)
        .map(|(b, _)| b)
        .unwrap_or(text.len());
    let before = &text[..cursor_byte];
    let tok_start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(b, c)| b + c.len_utf8())
        .unwrap_or(0);
    let tok = &before[tok_start..];
    let query = tok.strip_prefix('/')?;
    if query.contains('/') {
        return None;
    }
    Some((tok_start, cursor_byte, query))
}

/// Заменяет токен `/запрос` в диапазоне `tok_start..tok_end` на `/name ` и возвращает новую позицию каретки (в символах).
pub fn replace_slash_token(text: &str, tok_start: usize, tok_end: usize, name: &str) -> (String, usize) {
    let tail = &text[tok_end..];
    let needs_space = !tail.starts_with(char::is_whitespace);
    let ins = if needs_space { format!("/{name} ") } else { format!("/{name}") };
    let mut out = String::with_capacity(text.len() + ins.len());
    out.push_str(&text[..tok_start]);
    out.push_str(&ins);
    let cursor_chars = out.chars().count() + usize::from(!needs_space);
    out.push_str(tail);
    (out, cursor_chars)
}

fn merge_skills_into(target: &mut Vec<(String, String)>, skills: &[(String, String)]) {
    for (name, desc) in skills {
        if !target.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            target.push((name.clone(), desc.clone()));
        }
    }
}

fn node_with_path(nodes: &[Node], p: &Path) -> Option<String> {
    nodes.iter().find_map(|n| if n.path.as_deref() == Some(p) { Some(n.id.clone()) } else { node_with_path(&n.children, p) })
}

/// Версия из названия модели: «Opus 5.5» → [5, 5], «GPT-6.1-Sol» → [6, 1].
fn model_version(name: &str) -> Option<(Vec<u32>, String)> {
    let chars: Vec<char> = name.chars().collect();
    let start = chars.iter().position(|c| c.is_ascii_digit())?;
    let mut end = start;
    while end < chars.len() && (chars[end].is_ascii_digit() || (chars[end] == '.' && chars.get(end + 1).is_some_and(|c| c.is_ascii_digit()))) {
        end += 1;
    }
    let ver: Vec<u32> = chars[start..end].iter().collect::<String>().split('.').filter_map(|x| x.parse().ok()).collect();
    let family: String = chars[..start].iter().chain(chars[end..].iter()).collect::<String>().to_lowercase().replace(['-', '(', ')'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    Some((ver, family))
}

pub fn split_models(p: Provider, cat: &[ModelInfo]) -> (Vec<ModelInfo>, Vec<ModelInfo>) {
    let third_party = |m: &ModelInfo| p == Provider::Gemini && (m.id.starts_with("claude") || m.id.starts_with("gpt"));
    let versions: Vec<Option<(Vec<u32>, String)>> = cat.iter().map(|m| if m.id == "default" || third_party(m) { None } else { model_version(&m.name) }).collect();
    let top_major = versions.iter().flatten().filter_map(|(v, _)| v.first().copied()).max();
    let mut best: HashMap<String, usize> = HashMap::new();
    for (i, v) in versions.iter().enumerate() {
        if let Some((ver, fam)) = v {
            if ver.first().copied() < top_major {
                continue;
            }
            match best.get(fam) {
                Some(&j) if versions[j].as_ref().map(|x| &x.0) >= Some(ver) => {}
                _ => {
                    best.insert(fam.clone(), i);
                }
            }
        }
    }
    let keep: HashSet<usize> = best.values().copied().collect();
    let (mut main, mut more) = (vec![], vec![]);
    for (i, m) in cat.iter().enumerate() {
        if keep.contains(&i) {
            main.push(m.clone());
        } else if m.id != "default" {
            more.push(m.clone());
        }
    }
    if main.is_empty() {
        return (more, vec![]);
    }
    (main, more)
}

/// Папка, где живут чаты «Без папки» (у каждого своя подпапка).
pub fn scratch_root() -> PathBuf {
    crate::config::data_dir().join("no-folder")
}

/// Все чаты «Без папки»: (папка чата, описание).
pub fn scratch_chats() -> Vec<(PathBuf, Meta)> {
    let Ok(rd) = std::fs::read_dir(scratch_root()) else { return vec![] };
    let mut v: Vec<(PathBuf, Meta)> = rd.flatten().filter(|e| e.path().is_dir()).flat_map(|e| store::list(&e.path()).into_iter().map(move |m| (e.path(), m))).collect();
    v.sort_by_key(|(_, m)| std::cmp::Reverse(m.updated_at));
    v
}

fn live(s: Session) -> Live {
    Live {
        s,
        chips: vec![],
        agent: None,
        agent_account: None,
        running: false,
        background_turn: false,
        approvals: vec![],
        asks: vec![],
        queue: vec![],
        interrupt_for_queue: false,
        stopped_by_user: false,
        context: None,
        restart_needed: false,
        retries: 0,
        model_retried: false,
        gen: 0,
        show_from: 0,
        pending_thought_handoff: None,
        last_silent_prompt: None,
        pending_pick: None,
    }
}

fn tail_chars(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    if total <= max_chars {
        return s.to_string();
    }
    let start = s.char_indices().nth(total - max_chars).map(|(b, _)| b).unwrap_or(0);
    format!("…\n{}", s[start..].trim_start())
}

fn copy_attachments_to_session(session_dir: &Path, atts: Vec<PathBuf>) -> Vec<PathBuf> {
    let files_dir = session_dir.join("files");
    let mut files = vec![];
    for a in atts {
        let _ = std::fs::create_dir_all(&files_dir);
        let name = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let mut dst = files_dir.join(&name);
        let mut i = 1;
        while dst.exists() {
            dst = files_dir.join(format!("{i}-{name}"));
            i += 1;
        }
        if std::fs::copy(&a, &dst).is_ok() {
            files.push(dst);
        }
    }
    files
}

/// Последний выбранный режим разрешений для провайдера `p` (или безопасный режим по умолчанию).
fn provider_default_mode(cfg: &Config, p: Provider) -> Mode {
    cfg.provider_modes
        .get(p.cli())
        .copied()
        .unwrap_or_default()
        .normalize_for(p)
}

/// Разрешает итоговый `Pick` и обновляет `cfg.provider_modes`, не перенося режим
/// одного провайдера на другого и не перетирая глобальный режим при смене только модели/уровня.
fn resolve_pick_mode(cfg: &mut Config, cur: &Pick, mut p: Pick, in_new_chat: bool) -> (Pick, bool) {
    let provider_changed = p.provider != cur.provider;
    if provider_changed {
        p.mode = provider_default_mode(cfg, p.provider);
    } else {
        p.mode = p.mode.normalize_for(p.provider);
    }
    let key = p.provider.cli();
    let should_store = (p.provider == cur.provider && p.mode != cur.mode)
        || ((provider_changed || in_new_chat) && !cfg.provider_modes.contains_key(key));
    let cfg_changed = if should_store && cfg.provider_modes.get(key) != Some(&p.mode) {
        cfg.provider_modes.insert(key.to_string(), p.mode);
        true
    } else {
        false
    };
    if p.provider != Provider::Claude {
        p.ultra = false;
    }
    (p, cfg_changed)
}

fn apply_pick_to_live(l: &mut Live, old: &Pick, p: &Pick, from: String, to: String, now: DateTime<Utc>) {
    let had_answers = l.s.messages.iter().any(|m| matches!(m, Msg::Assistant { .. }));
    if old.provider != p.provider {
        // Другой агент: он получит историю.
        if had_answers {
            l.s.messages.push(Msg::Switch { from, to, handoff: true, at: now });
            l.s.handoff_pending = true;
        }
        l.restart_needed = true;
    } else {
        let model_changed = old.model != p.model || old.effort != p.effort;
        let opts_changed = old.mode != p.mode || old.ultra != p.ultra || old.fast != p.fast;
        if model_changed && had_answers {
            l.s.messages.push(Msg::Switch { from, to, handoff: false, at: now });
        }
        if opts_changed {
            l.restart_needed = true;
        } else if model_changed {
            let applied = match (&mut l.agent, &p.model) {
                (Some(a), Some(m)) if !l.running => a.set_model(m, p.effort.as_deref()),
                _ => false,
            };
            if !applied {
                l.restart_needed = true;
            }
        }
    }
    l.s.provider = Some(p.provider);
    l.s.model = p.model.clone();
    l.s.effort = p.effort.clone();
    l.s.mode = p.mode;
    l.s.ultracode = p.ultra;
    l.s.fast = p.fast;
}

/// Вставляет сообщение, досланное на лету (steer), в ленту текущего хода:
/// - если текущий ответ ещё пустой — ставит перед ним;
/// - иначе закрывает текущую часть ответа, добавляет сообщение пользователя и открывает продолжение ответа.
fn insert_steered_user(l: &mut Live, msg_id: String, text: String, files: Vec<PathBuf>, now: DateTime<Utc>) {
    let user_msg = Msg::User {
        text,
        files: files.iter().map(|f| f.to_string_lossy().into_owned()).collect(),
        at: now,
        uuid: Some(msg_id),
        steered: true,
    };
    if let Some(ai) = l.s.messages.iter().rposition(|m| matches!(m, Msg::Assistant { done: false, .. })) {
        let meta = match &l.s.messages[ai] {
            Msg::Assistant { account, provider, model, effort, parts, .. } => {
                (parts.is_empty(), account.clone(), *provider, model.clone(), effort.clone())
            }
            _ => unreachable!(),
        };
        if meta.0 {
            l.s.messages.insert(ai, user_msg);
        } else {
            if let Msg::Assistant { done, at, .. } = &mut l.s.messages[ai] {
                *done = true;
                // Время ответа — когда он закончился, а не когда агент начал работать.
                *at = now;
            }
            l.s.messages.push(user_msg);
            l.s.messages.push(Msg::Assistant {
                account: meta.1,
                provider: meta.2,
                model: meta.3,
                effort: meta.4,
                parts: vec![],
                at: now,
                done: false,
                error: None,
            });
        }
    } else {
        l.s.messages.push(user_msg);
    }
}

/// Откатывает оптимистично вставленное steer-сообщение, если `turn/steer` вернул ошибку.
fn rollback_steered_user(l: &mut Live, msg_id: &str) {
    let Some(ui) = l.s.messages.iter().rposition(|m| {
        matches!(m, Msg::User { uuid: Some(u), steered: true, .. } if u == msg_id)
    }) else {
        return;
    };
    let had_split = ui > 0
        && matches!(l.s.messages[ui - 1], Msg::Assistant { .. })
        && l.s.messages.get(ui + 1).is_some_and(|m| matches!(m, Msg::Assistant { parts, .. } if parts.is_empty()));
    if had_split {
        l.s.messages.remove(ui + 1);
    }
    l.s.messages.remove(ui);
    if had_split && l.running {
        if let Some(Msg::Assistant { done, .. }) = l.s.messages.get_mut(ui - 1) {
            *done = false;
        }
    }
}

impl App {
    /// Две кнопки быстрого ответа: агент закончил ход вопросом и дал варианты. Список вариантами (A/B/C) приоритетнее.
    /// Набор текста и вложения кнопки не прячут: они пропадают, только когда сообщение отправлено.
    pub fn reply_chips_for(&self, id: &str) -> Option<Vec<String>> {
        let l = self.live.get(id)?;
        if self.reply_dismissed.as_ref().is_some_and(|(c, n)| c == id && *n == l.s.messages.len()) {
            return None;
        }
        chips_of(l)
    }

    /// Варианты ответа под последним сообщением агента, пока ход закончен и пользователь ничего не печатает.
    pub fn reply_options_for(&self, id: &str) -> Option<ReplyOptions> {
        let l = self.live.get(id)?;
        if !self.composer.is_empty() || !self.attachments.is_empty() {
            return None;
        }
        if self.reply_dismissed.as_ref().is_some_and(|(c, n)| c == id && *n == l.s.messages.len()) {
            return None;
        }
        options_of(l)
    }
}

fn visible_queue_index(queue: &[QueuedMsg], idx: usize, msg_id: Option<&str>) -> Option<usize> {
    match msg_id {
        Some(id) => queue.iter().position(|q| !q.silent && q.id == id),
        None => queue.iter().enumerate().filter(|(_, q)| !q.silent).nth(idx).map(|(i, _)| i),
    }
}

/// Чат ждёт ответа пользователя: ход закончен, открытых запросов нет, последним сказал агент.
fn awaits_reply(l: &Live) -> bool {
    !l.running && l.approvals.is_empty() && l.asks.is_empty() && matches!(l.s.messages.last(), Some(Msg::Assistant { .. }))
}

/// Кнопки быстрого ответа. Карточка с вариантами из текста приоритетнее, даже когда она спрятана набором.
fn chips_of(l: &Live) -> Option<Vec<String>> {
    if l.chips.is_empty() || !awaits_reply(l) || options_of(l).is_some() {
        return None;
    }
    Some(l.chips.clone())
}

fn options_of(l: &Live) -> Option<ReplyOptions> {
    if !awaits_reply(l) {
        return None;
    }
    parse_reply_options(&last_assistant_preview(l)?)
}

fn last_assistant_preview(l: &Live) -> Option<String> {
    let Msg::Assistant { parts, .. } = l.s.messages.iter().rev().find(|m| matches!(m, Msg::Assistant { .. }))? else {
        return None;
    };
    parts.iter().rev().find_map(|p| match p {
        Part::Text { text, .. } if !text.trim().is_empty() => Some(crate::proto::split_reply_tag(text.trim()).0).filter(|t| !t.is_empty()),
        _ => None,
    })
}

/// Запускает или переподключает процесс CLI для аккаунта `acc`; возвращает `handoff`
/// (true, если нужен перенос истории, а не родной resume).
fn ensure_agent_for_account(l: &mut Live, acc: &Account, now: DateTime<Utc>, tx: &Sender<(String, AgentEvent)>, ctx: &egui::Context) -> Result<bool, String> {
    if l.s.account != acc.id {
        if l.s.messages.iter().any(|m| matches!(m, Msg::Assistant { .. })) {
            l.s.handoff_pending = true;
        }
        l.s.account = acc.id.clone();
        l.restart_needed = true;
    }
    let need_start = l.agent.is_none() || l.restart_needed || l.agent_account.as_deref() != Some(acc.id.as_str());
    let handoff = l.s.handoff_pending || l.s.segments.last().is_some_and(|g| g.account != acc.id);
    if need_start {
        if let Some(mut a) = l.agent.take() {
            a.kill();
        }
        let resume = if handoff { None } else { l.s.current_segment().and_then(|g| g.native_id.clone()) };
        if resume.is_none() {
            l.s.segments.push(Segment { account: acc.id.clone(), provider: acc.provider, native_id: None, started_at: now });
        }
        let opts = StartOpts {
            cwd: l.s.folder.clone(),
            resume,
            model: l.s.model.clone(),
            effort: l.s.effort.clone(),
            mode: l.s.mode,
            ultracode: l.s.ultracode,
            fast: l.s.fast,
            chat_id: Some(l.s.id.clone()),
            session_file: Some(l.s.dir().join("session.json")),
        };
        l.gen += 1;
        let sink = Sink { tx: tx.clone(), ctx: ctx.clone(), key: format!("{}#{}", l.s.id, l.gen) };
        let a = proto::start(acc, opts, sink)?;
        l.agent = Some(a);
        l.agent_account = Some(acc.id.clone());
        l.restart_needed = false;
    }
    Ok(handoff)
}

fn take_unfinished_thinking(m: &Msg) -> Option<(String, String)> {
    match m {
        Msg::Assistant { provider, model, parts, done, error, .. } if store::is_unfinished_assistant(parts, *done, error) => {
            store::unfinished_thinking(parts).map(|th| (format!("{} · {model}", provider.name()), th))
        }
        _ => None,
    }
}

/// Если прямо перед последним сообщением пользователя была смена модели после незавершённого ответа
/// (даже на том же провайдере/аккаунте), передадим размышления последнего шага новой модели.
fn trailing_switch_unfinished_thinking(messages: &[Msg]) -> Option<(String, String)> {
    let mut saw_user = false;
    let mut saw_switch = false;
    for m in messages.iter().rev() {
        match m {
            Msg::User { .. } if !saw_user => saw_user = true,
            Msg::Switch { .. } | Msg::Notice { .. } if saw_user => saw_switch = true,
            Msg::Assistant { .. } if saw_user && saw_switch => return take_unfinished_thinking(m),
            _ => return None,
        }
    }
    None
}

fn prepend_unfinished_thinking(who: &str, thoughts: &str, user_text: &str) -> String {
    format!(
        "[my-agents] Предыдущая модель ({who}) не закончила работу на последнем шаге. Вот её последние размышления перед остановкой (там могут быть зацепки или найденные ошибки):\n{thoughts}\n\nПродолжай с учётом этого. Новое сообщение пользователя:\n{user_text}"
    )
}

fn last_text_is_limit_error(l: &Live) -> bool {
    let Some(Msg::Assistant { parts, .. }) = l.s.messages.last() else { return false };
    parts.iter().rev().find_map(|p| match p {
        Part::Text { text, .. } if !text.trim().is_empty() => Some(store::is_limit_reply_text(text)),
        _ => None,
    }).unwrap_or(false)
}

fn strip_trailing_limit_text(l: &mut Live) {
    if let Some(Msg::Assistant { parts, .. }) = l.s.last_assistant() {
        while matches!(parts.last(), Some(Part::Text { text, .. }) if text.trim().is_empty() || store::is_limit_reply_text(text)) {
            parts.pop();
        }
    }
}

/// Похоже ли сообщение на «эта модель недоступна для аккаунта или тарифа».
pub fn is_model_unavailable_error(e: &str) -> bool {
    let e = e.to_lowercase();
    if is_limit_error(&e) {
        return false;
    }
    let about_model = e.contains("model") || e.contains("модел");
    let verdict = ["not supported", "not available", "unavailable", "does not exist", "not found", "no access", "have access", "not allowed", "not enabled", "upgrade", "недоступн", "не поддерж"];
    about_model && verdict.iter().any(|k| e.contains(k))
}

/// В ответе нет ничего, кроме сообщения о лимите (или вообще ничего).
fn no_real_answer(parts: &[Part]) -> bool {
    parts.iter().all(|p| match p {
        Part::Text { text, .. } => text.trim().is_empty() || store::is_limit_reply_text(text),
        Part::Thinking { .. } | Part::Plan { .. } | Part::Asked { .. } => true,
        Part::Tool { .. } => false,
    })
}

pub fn fmt_reset(t: DateTime<Utc>) -> String {
    let l = t.with_timezone(&chrono::Local);
    let at = crate::i18n::t("в", "at");
    if l.date_naive() == chrono::Local::now().date_naive() {
        format!("{at} {}", l.format("%H:%M"))
    } else {
        format!("{} {at} {}", l.format("%d.%m"), l.format("%H:%M"))
    }
}

/// Размышления копятся в одном блоке; пустые и из одних пробелов блок не создают.
fn add_thinking(parts: &mut Vec<Part>, d: String) {
    match parts.last_mut() {
        Some(Part::Thinking { text }) => text.push_str(&d),
        _ if d.trim().is_empty() => {}
        _ => parts.push(Part::Thinking { text: d }),
    }
}

/// План в сообщении один и обновляется на месте.
fn set_plan(parts: &mut Vec<Part>, items: Vec<proto::PlanItem>) {
    match parts.iter_mut().rev().find(|p| matches!(p, Part::Plan { .. })) {
        Some(Part::Plan { items: old }) => *old = items,
        _ => parts.push(Part::Plan { items }),
    }
}

fn begin_claude_background_turn(l: &mut Live, ev: &AgentEvent) -> bool {
    if l.running
        || !matches!(
            ev,
            AgentEvent::TextDelta { .. }
                | AgentEvent::TextFull { .. }
                | AgentEvent::ThinkingDelta(_)
                | AgentEvent::ToolStart { .. }
                | AgentEvent::Plan(_)
                | AgentEvent::Ask(_)
                | AgentEvent::Approval(_)
        )
    {
        return false;
    }
    let Some(Msg::Assistant { account, provider: Provider::Claude, model, effort, done: true, .. }) = l.s.last_assistant() else {
        return false;
    };
    if l.agent_account.as_ref() != Some(account) {
        return false;
    }
    let reply = Msg::Assistant {
        account: account.clone(),
        provider: Provider::Claude,
        model: model.clone(),
        effort: effort.clone(),
        parts: vec![],
        at: Utc::now(),
        done: false,
        error: None,
    };
    l.s.messages.push(reply);
    l.running = true;
    l.background_turn = true;
    true
}

fn with_parts(l: &mut Live, f: impl FnOnce(&mut Vec<Part>)) {
    if let Some(Msg::Assistant { parts, done: false, .. }) = l.s.messages.iter_mut().rev().find(|m| matches!(m, Msg::Assistant { done: false, .. })) {
        f(parts);
    }
}

fn finish_turn(l: &mut Live, error: Option<String>) {
    l.running = false;
    l.background_turn = false;
    l.approvals.clear();
    l.asks.clear();
    // Служебная строка с быстрыми ответами: вырезаем из текста, варианты запоминаем для кнопок.
    l.chips.clear();
    if error.is_none() {
        if let Some(Msg::Assistant { parts, .. }) = l.s.last_assistant() {
            if let Some(Part::Text { text, .. }) = parts.iter_mut().rev().find(|p| matches!(p, Part::Text { .. })) {
                let (clean, options) = crate::proto::split_reply_tag(text);
                if clean.len() != text.len() {
                    *text = clean;
                    l.chips = options;
                }
            }
        }
    }
    if let Some(Msg::Assistant { done, error: e, at, .. }) = l.s.last_assistant() {
        if !*done {
            *done = true;
            *e = error;
            // Время ответа — когда он закончился, а не когда агент начал работать.
            *at = Utc::now();
        }
    }
    for m in l.s.messages.iter_mut().rev() {
        if let Msg::Assistant { parts, .. } = m {
            for p in parts.iter_mut() {
                if let Part::Tool { status, .. } = p {
                    if *status == ToolStatus::Running {
                        *status = ToolStatus::Failed;
                    }
                }
            }
        }
    }
}

fn switch_draft_state(
    open: &mut Option<String>,
    composer: &mut String,
    attachments: &mut Vec<PathBuf>,
    drafts: &mut HashMap<String, ComposerDraft>,
    next: Option<String>,
) -> bool {
    if *open == next {
        return false;
    }
    let old_key = open.clone().unwrap_or_default();
    let cur_text = std::mem::take(composer);
    let cur_atts = std::mem::take(attachments);
    if cur_text.is_empty() && cur_atts.is_empty() {
        drafts.remove(&old_key);
    } else {
        drafts.insert(old_key, ComposerDraft { text: cur_text, attachments: cur_atts });
    }
    let next_key = next.clone().unwrap_or_default();
    if let Some(d) = drafts.get(&next_key).cloned() {
        *composer = d.text;
        *attachments = d.attachments;
    }
    *open = next;
    true
}

fn drafts_file() -> PathBuf {
    crate::config::data_dir().join("drafts.json")
}

fn load_drafts() -> HashMap<String, ComposerDraft> {
    let mut map: HashMap<String, ComposerDraft> = std::fs::read(drafts_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    for d in map.values_mut() {
        d.attachments.retain(|p| p.is_file());
    }
    map.retain(|_, d| !d.text.is_empty() || !d.attachments.is_empty());
    map
}

fn save_drafts_map(map: &HashMap<String, ComposerDraft>) {
    let f = drafts_file();
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_vec(map).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(tmp, f);
    }
}

fn commands_file(p: Provider) -> PathBuf {
    crate::config::data_dir().join("commands").join(format!("{p:?}.json").to_lowercase())
}

fn load_commands(p: Provider) -> Vec<(String, String)> {
    std::fs::read(commands_file(p)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_commands(p: Provider, c: &[(String, String)]) {
    let f = commands_file(p);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_vec(c).unwrap_or_default());
}

fn catalog_file(account: &str) -> PathBuf {
    crate::config::data_dir().join("catalog").join(format!("{account}.json"))
}

fn load_catalog(account: &str) -> Vec<ModelInfo> {
    std::fs::read(catalog_file(account)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_catalog(account: &str, c: &[ModelInfo]) {
    let f = catalog_file(account);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(f, serde_json::to_vec(c).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finishing_a_turn_moves_the_reply_tag_into_chips() {
        let folder = std::env::temp_dir().join(format!("my-agents-{}", uuid::Uuid::new_v4()));
        let mut l = live(Session::new(&folder, "claude-1", Provider::Claude, None, None, Mode::Auto));
        let now = Utc::now();
        l.s.messages.push(Msg::User { text: "сделай".into(), files: vec![], uuid: None, steered: false, at: now });
        l.s.messages.push(Msg::Assistant {
            account: "claude-1".into(),
            provider: Provider::Claude,
            model: "Sonnet 5.5".into(),
            effort: None,
            parts: vec![Part::Text { key: "k".into(), text: "Готово. Запустить?\n\n[[replies: Да, запускай | Не нужно]]".into() }],
            at: now,
            done: false,
            error: None,
        });
        l.running = true;
        finish_turn(&mut l, None);
        assert_eq!(l.chips, vec!["Да, запускай".to_string(), "Не нужно".to_string()]);
        assert_eq!(last_assistant_preview(&l).as_deref(), Some("Готово. Запустить?"));
        // ход без служебной строки сбрасывает старые кнопки
        l.s.messages.push(Msg::Assistant { account: "claude-1".into(), provider: Provider::Claude, model: "m".into(), effort: None, parts: vec![Part::Text { key: "k2".into(), text: "ок".into() }], at: now, done: false, error: None });
        finish_turn(&mut l, None);
        assert!(l.chips.is_empty());
    }

    #[test]
    fn claude_background_reply_survives_without_a_new_user_message() {
        let folder = std::env::temp_dir().join(format!("my-agents-{}", uuid::Uuid::new_v4()));
        let mut l = live(Session::new(&folder, "claude-1", Provider::Claude, None, Some("high".into()), Mode::Auto));
        l.agent_account = Some("claude-1".into());
        let now = Utc::now();
        l.s.messages.push(Msg::User { text: "Проследи за счётом".into(), files: vec![], uuid: None, steered: false, at: now });
        l.s.messages.push(Msg::Assistant {
            account: "claude-1".into(),
            provider: Provider::Claude,
            model: "Sonnet 5.5".into(),
            effort: Some("high".into()),
            parts: vec![Part::Text { key: "first".into(), text: "Слежу".into() }],
            at: now,
            done: false,
            error: None,
        });
        l.running = true;
        finish_turn(&mut l, None);
        let tool = AgentEvent::ToolStart { id: "send".into(), title: "Send".into(), detail: String::new(), files: vec![] };
        let text = AgentEvent::TextFull { key: "followup".into(), text: "Счёт отправлен".into() };
        assert!(!begin_claude_background_turn(&mut l, &AgentEvent::TurnDone { error: None }));
        assert!(begin_claude_background_turn(&mut l, &tool));
        assert!(l.running && l.background_turn);
        assert!(!begin_claude_background_turn(&mut l, &text));
        let AgentEvent::TextFull { key, text } = text else { unreachable!() };
        with_parts(&mut l, |parts| parts.push(Part::Text { key, text }));
        assert_eq!(last_assistant_preview(&l).as_deref(), Some("Счёт отправлен"));
        finish_turn(&mut l, None);
        assert!(!l.running && !l.background_turn);
        l.s.save().unwrap();
        let saved = Session::load(&folder, &l.s.id).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(matches!(
            &saved.messages[..],
            [Msg::User { .. }, Msg::Assistant { parts: first, done: true, .. },
             Msg::Assistant { parts: reply, done: true, model, .. }]
                if model == "Sonnet 5.5"
                    && matches!(&first[..], [Part::Text { text, .. }] if text == "Слежу")
                    && matches!(&reply[..], [Part::Text { text, .. }] if text == "Счёт отправлен")
        ));
    }

    #[test]
    fn thinking_and_plan_parts() {
        let mut parts = vec![];
        add_thinking(&mut parts, String::new());
        add_thinking(&mut parts, "  \n".into());
        assert!(parts.is_empty());
        add_thinking(&mut parts, "Думаю".into());
        add_thinking(&mut parts, " дальше".into());
        assert!(matches!(&parts[..], [Part::Thinking { text }] if text == "Думаю дальше"));
        let it = |t: &str, s| proto::PlanItem { text: t.into(), status: s };
        set_plan(&mut parts, vec![it("a", proto::PlanStatus::Pending)]);
        set_plan(&mut parts, vec![it("a", proto::PlanStatus::Done), it("b", proto::PlanStatus::Pending)]);
        assert_eq!(parts.iter().filter(|p| matches!(p, Part::Plan { .. })).count(), 1);
        assert!(matches!(&parts[1], Part::Plan { items } if items.len() == 2));
        // старый чат с пустым блоком размышлений и новый вариант Part читаются
        let old: Vec<Part> = serde_json::from_str(r#"[{"t":"Thinking","text":""},{"t":"Plan","items":[{"text":"x"}]}]"#).unwrap();
        assert!(matches!(&old[1], Part::Plan { items } if items[0].status == proto::PlanStatus::Pending));
    }

    #[test]
    fn recognizes_unavailable_model_errors() {
        assert!(is_model_unavailable_error("The 'gpt-6.1-sol' model is not supported when using Codex with a ChatGPT account"));
        assert!(is_model_unavailable_error("Model not found: gpt-6.1-sol"));
        assert!(is_model_unavailable_error("Эта модель недоступна для вашего тарифа"));
        assert!(!is_model_unavailable_error("You've hit your usage limit"));
        assert!(!is_model_unavailable_error("Command failed: permission denied"));
    }

    #[test]
    fn recognizes_limit_errors() {
        assert!(is_limit_error("Claude AI usage limit reached|1797110000"));
        assert!(is_limit_error("RESOURCE_EXHAUSTED: quota"));
        assert!(is_limit_error("You've hit your usage limit"));
        assert!(!is_limit_error("Command failed: permission denied"));
        assert!(is_limit_error("You've hit your 5-hour limit · resets 3:10am (Europe/Berlin)"));
        assert!(!is_limit_error("Set the line length limit to 100"));
        assert!(!is_limit_error("Когда агент упёрся в ошибку или лимит, приходит пуш."));
        assert!(!is_limit_error("Посмотреть лимиты аккаунтов можно справа."));
        assert!(is_limit_error("Лимит аккаунта исчерпан"));
        assert!(is_limit_error("Превышен лимит запросов"));
        let long_reply = format!("Объяснение работы:\n1. Пункт один\n2. Пункт два\n3. Пункт три\n4. Пункт четыре\n5. You've hit your usage limit — это пример текста ошибки.");
        assert!(!store::is_limit_reply_text(&long_reply));
        let limit_only = vec![Part::Text { key: "k".into(), text: "You've hit your 5-hour limit · resets 3:10am".into() }];
        assert!(no_real_answer(&limit_only));
        let real = vec![Part::Text { key: "k".into(), text: "Готово, поправил стили и учёл лимит.".into() }];
        assert!(!no_real_answer(&real));
    }

    #[test]
    fn main_models_are_newest_per_family() {
        let m = |id: &str, name: &str| ModelInfo { id: id.into(), name: name.into(), ..Default::default() };
        let cat = vec![
            m("default", "По умолчанию (Opus 5.5)"),
            m("opus", "Opus 5.5"),
            m("sonnet", "Sonnet 5.5"),
            m("fable", "Fable 5.2"),
            m("haiku", "Haiku 5.5"),
            m("fable51", "Fable 5.1"),
            m("haiku45", "Haiku 4.5"),
            m("sonnet5", "Sonnet 5"),
            m("opus48", "Opus 4.8"),
        ];
        let (main, more) = split_models(Provider::Claude, &cat);
        let names: Vec<_> = main.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, vec!["Opus 5.5", "Sonnet 5.5", "Fable 5.2", "Haiku 5.5"]);
        assert_eq!(more.len(), 4);
        let g = vec![m("gpt-6-luna", "GPT-6-Luna"), m("gpt-5.6-luna", "GPT-5.6-Luna"), m("gpt-6.1-sol", "GPT-6.1-Sol")];
        let (main, _) = split_models(Provider::Codex, &g);
        assert_eq!(main.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["GPT-6-Luna", "GPT-6.1-Sol"]);
        let a = vec![m("gemini-4-neon", "Gemini 4 Neon"), m("gemini-pro-orchestrator", "Orchestrator (Carbon)"), m("claude-opus-5-5", "Claude Opus 5.5")];
        let (main, more) = split_models(Provider::Gemini, &a);
        assert_eq!(main.len(), 1);
        assert_eq!(more.len(), 2);
    }

    #[test]
    fn trailing_unfinished_thoughts_passed_across_switch() {
        let now = Utc::now();
        let msgs = vec![
            Msg::User { text: "Найди баг".into(), files: vec![], at: now, uuid: None, steered: false },
            Msg::Assistant {
                account: "claude-1".into(),
                provider: Provider::Claude,
                model: "Opus 5.5".into(),
                effort: None,
                parts: vec![
                    Part::Tool { id: "t".into(), title: "Read".into(), detail: "a.rs".into(), status: ToolStatus::Ok, output: String::new(), files: vec![] },
                    Part::Thinking { text: "Нашёл ошибку в a.rs:10".into() },
                ],
                at: now,
                done: true,
                error: Some("You've hit your 5-hour limit".into()),
            },
            Msg::Switch { from: "Claude · Opus 5.5".into(), to: "Claude · Sonnet 5.5".into(), handoff: false, at: now },
            Msg::User { text: "Продолжай".into(), files: vec![], at: now, uuid: None, steered: false },
        ];
        let (who, th) = trailing_switch_unfinished_thinking(&msgs).unwrap();
        assert_eq!(who, "Claude · Opus 5.5");
        assert!(th.contains("a.rs:10"));
        let p = prepend_unfinished_thinking(&who, &th, "Продолжай");
        assert!(p.contains("Нашёл ошибку в a.rs:10") && p.ends_with("Продолжай"));
    }

    #[test]
    fn composer_drafts_isolated_per_chat_with_attachments() {
        let mut open: Option<String> = Some("chat-1".into());
        let mut composer = "черновик первого чата".to_string();
        let mut atts = vec![PathBuf::from("/tmp/shot.png")];
        let mut drafts = HashMap::new();

        // Переходим во второй чат: поле ввода и вложения очищаются, а черновик первого сохранён.
        assert!(switch_draft_state(&mut open, &mut composer, &mut atts, &mut drafts, Some("chat-2".into())));
        assert_eq!(open.as_deref(), Some("chat-2"));
        assert!(composer.is_empty() && atts.is_empty());

        // Пишем во втором чате и уходим в «Новый чат».
        composer = "второй".into();
        assert!(switch_draft_state(&mut open, &mut composer, &mut atts, &mut drafts, None));
        assert!(open.is_none() && composer.is_empty() && atts.is_empty());

        // Возвращаемся в первый чат: текст и прикреплённый файл на месте.
        assert!(switch_draft_state(&mut open, &mut composer, &mut atts, &mut drafts, Some("chat-1".into())));
        assert_eq!(composer, "черновик первого чата");
        assert_eq!(atts, vec![PathBuf::from("/tmp/shot.png")]);

        // Возвращаемся во второй: его черновик тоже на месте.
        assert!(switch_draft_state(&mut open, &mut composer, &mut atts, &mut drafts, Some("chat-2".into())));
        assert_eq!(composer, "второй");
        assert!(atts.is_empty());
    }

    #[test]
    fn steer_insert_and_rollback_handles_both_empty_and_active_assistant() {
        let now = Utc::now();
        // Случай 1: ассистент уже успел что-то написать — ответ делится, затем откат восстанавливает исходное состояние.
        let mut s = Session::new(Path::new("/tmp/x"), "codex-1", Provider::Codex, Some("gpt-6".into()), Some("high".into()), Mode::Auto);
        s.messages.push(Msg::User { text: "Сделай А".into(), files: vec![], at: now, uuid: Some("u1".into()), steered: false });
        s.messages.push(Msg::Assistant {
            account: "codex-1".into(),
            provider: Provider::Codex,
            model: "GPT-6".into(),
            effort: Some("high".into()),
            parts: vec![Part::Text { key: "k1".into(), text: "Начинаю".into() }],
            at: now,
            done: false,
            error: None,
        });
        let mut l = live(s);
        l.running = true;
        insert_steered_user(&mut l, "u2".into(), "И добавь Б".into(), vec![], now);
        assert_eq!(l.s.messages.len(), 4);
        assert!(matches!(l.s.messages[1], Msg::Assistant { done: true, .. }));
        assert!(matches!(&l.s.messages[2], Msg::User { text, steered: true, .. } if text == "И добавь Б"));
        assert!(matches!(l.s.messages[3], Msg::Assistant { done: false, ref parts, .. } if parts.is_empty()));

        rollback_steered_user(&mut l, "u2");
        assert_eq!(l.s.messages.len(), 2);
        assert!(matches!(l.s.messages[1], Msg::Assistant { done: false, .. }));

        // Случай 2: ассистент ещё пустой — steer вставляется перед ним, откат не трогает сам ответ.
        let mut s2 = Session::new(Path::new("/tmp/x"), "codex-1", Provider::Codex, Some("gpt-6".into()), None, Mode::Auto);
        s2.messages.push(Msg::User { text: "Сделай А".into(), files: vec![], at: now, uuid: Some("u1".into()), steered: false });
        s2.messages.push(Msg::Assistant {
            account: "codex-1".into(),
            provider: Provider::Codex,
            model: "GPT-6".into(),
            effort: None,
            parts: vec![],
            at: now,
            done: false,
            error: None,
        });
        let mut l2 = live(s2);
        l2.running = true;
        insert_steered_user(&mut l2, "u2".into(), "Уточнение".into(), vec![], now);
        assert_eq!(l2.s.messages.len(), 3);
        assert!(matches!(&l2.s.messages[1], Msg::User { text, steered: true, .. } if text == "Уточнение"));
        assert!(matches!(l2.s.messages[2], Msg::Assistant { done: false, .. }));

        rollback_steered_user(&mut l2, "u2");
        assert_eq!(l2.s.messages.len(), 2);
        assert!(matches!(l2.s.messages[1], Msg::Assistant { done: false, .. }));
    }

    #[test]
    fn inline_slash_token_works_at_start_and_mid_message() {
        let s1 = "/te";
        assert_eq!(active_slash_token(s1, s1.chars().count()), Some((0, s1.len(), "te")));

        let s2 = "сборка .ipa уже в папке\nтелефон подключён, отправь его /te";
        let (st, en, q) = active_slash_token(s2, s2.chars().count()).unwrap();
        assert_eq!(q, "te");
        let (replaced, cur) = replace_slash_token(s2, st, en, "telegram");
        assert_eq!(replaced, "сборка .ipa уже в папке\nтелефон подключён, отправь его /telegram ");
        assert_eq!(cur, replaced.chars().count());

        // Замена в середине текста сохраняет хвост.
        let s3 = "сделай /te пожалуйста";
        let cursor = "сделай /te".chars().count();
        let (st, en, q) = active_slash_token(s3, cursor).unwrap();
        assert_eq!(q, "te");
        let (replaced, cur) = replace_slash_token(s3, st, en, "telegram");
        assert_eq!(replaced, "сделай /telegram пожалуйста");
        assert_eq!(cur, "сделай /telegram ".chars().count());

        // Пути и URL не считаются слеш-командой.
        assert_eq!(active_slash_token("открой /home/user/file", "открой /home/user/file".chars().count()), None);
        assert_eq!(active_slash_token("https://example.com", 19), None);
        assert_eq!(active_slash_token("foo/bar", 7), None);
    }

    #[test]
    fn apply_pick_handles_simultaneous_model_and_mode_change() {
        let now = Utc::now();
        let mut s = Session::new(Path::new("/tmp/x"), "agy-1", Provider::Gemini, Some("gemini-4-neon".into()), Some("high".into()), Mode::Ask);
        s.messages.push(Msg::Assistant {
            account: "agy-1".into(),
            provider: Provider::Gemini,
            model: "Gemini 4 Neon".into(),
            effort: Some("high".into()),
            parts: vec![Part::Text { key: "k".into(), text: "Ок".into() }],
            at: now,
            done: true,
            error: None,
        });
        let mut l = live(s);
        let old = Pick { provider: Provider::Gemini, model: Some("gemini-4-neon".into()), effort: Some("high".into()), mode: Mode::Ask, ultra: false, fast: false };
        let new = Pick { provider: Provider::Gemini, model: Some("gemini-4-neon".into()), effort: Some("xhigh".into()), mode: Mode::Auto, ultra: false, fast: false };
        apply_pick_to_live(&mut l, &old, &new, "Gemini · high".into(), "Gemini · xhigh".into(), now);
        assert!(l.restart_needed);
        assert_eq!(l.s.mode, Mode::Auto);
        assert_eq!(l.s.effort.as_deref(), Some("xhigh"));
        assert!(matches!(l.s.messages.last(), Some(Msg::Switch { handoff: false, .. })));
    }

    #[test]
    fn old_chat_keeps_its_model_while_new_chat_uses_saved_pick() {
        let mut s_old = Session::new(Path::new("/tmp/a"), "claude-1", Provider::Claude, Some("opus".into()), Some("high".into()), Mode::Bypass);
        s_old.id = "old-chat".into();
        let l_old = live(s_old);

        let global_pick = Pick {
            provider: Provider::Gemini,
            model: Some("gemini-4-neon".into()),
            effort: Some("high".into()),
            mode: Mode::Auto,
            ultra: false,
            fast: false,
        };

        // У старого чата сохраняется своя модель и родной режим (Bypass, а не обрезанный remote_compat).
        let old_pick = Pick {
            provider: l_old.s.provider.unwrap(),
            model: l_old.s.model.clone(),
            effort: l_old.s.effort.clone(),
            mode: l_old.s.mode.normalize_for(Provider::Claude),
            ultra: l_old.s.ultracode,
            fast: l_old.s.fast,
        };
        assert_eq!(old_pick.provider, Provider::Claude);
        assert_eq!(old_pick.model.as_deref(), Some("opus"));
        assert_eq!(old_pick.mode, Mode::Bypass);
        assert_ne!(old_pick.provider, global_pick.provider);
    }

    #[test]
    fn collapse_descendants_closes_nested_groups_and_folders() {
        let mut leaf = Node::new("Ролики".into(), Some(PathBuf::from("/tmp/v")));
        leaf.id = "leaf".into();
        let mut sub = Node::new("Клиент".into(), None);
        sub.id = "sub".into();
        sub.children.push(leaf);
        let mut root = Node::new("Рабочие".into(), None);
        root.id = "root".into();
        root.children.push(sub);

        let mut expanded: HashSet<String> = ["root", "sub", "leaf", "other"].into_iter().map(String::from).collect();
        fn collect(nodes: &[Node], out: &mut Vec<String>) {
            for n in nodes {
                out.push(n.id.clone());
                collect(&n.children, out);
            }
        }
        let mut rem = Vec::new();
        collect(&root.children, &mut rem);
        for id in rem {
            expanded.remove(&id);
        }
        assert!(expanded.contains("root"));
        assert!(expanded.contains("other"));
        assert!(!expanded.contains("sub"));
        assert!(!expanded.contains("leaf"));
    }

    #[test]
    fn suggestion_parser_reads_text() {
        assert_eq!(parse_suggestion("ПОДСКАЗКА: «давай веб-страницу»").as_deref(), Some("давай веб-страницу"));
        assert_eq!(parse_suggestion("ПОДСКАЗКА: -"), None);
        assert_eq!(parse_suggestion("- **Подсказка:** ок, делай").as_deref(), Some("ок, делай"));
    }

    #[test]
    fn queue_index_of_the_phone_skips_silent_items() {
        let q = |id: &str, silent: bool| QueuedMsg { id: id.into(), text: id.into(), files: vec![], at: Utc::now(), silent };
        let queue = vec![q("a", true), q("b", false), q("c", true), q("d", false)];
        assert_eq!(visible_queue_index(&queue, 0, None), Some(1));
        assert_eq!(visible_queue_index(&queue, 1, None), Some(3));
        assert_eq!(visible_queue_index(&queue, 2, None), None);
        assert_eq!(visible_queue_index(&queue, 0, Some("d")), Some(3));
        assert_eq!(visible_queue_index(&queue, 0, Some("a")), None);
    }

    #[test]
    fn reply_options_come_from_a_list_after_a_question() {
        let t = "Выбери, как провести ближайший свободный час:\n\n1. Отдохнуть в тишине\n2. Встретиться или созвониться с кем-то\n3. Заняться тем, что давно откладывалось\n4. Попробовать что-то новое";
        let r = parse_reply_options(t).expect("options");
        assert_eq!(r.question, "Выбери, как провести ближайший свободный час:");
        assert_eq!(r.options.len(), 4);
        assert_eq!(r.options[0].0, "Отдохнуть в тишине");
        // вопрос и список уходят в карточку, текст перед ними остаётся
        assert_eq!(r.keep_lines, 0);
        let with_intro = format!("Окей, есть два пути.\n\n{t}");
        let r_i = parse_reply_options(&with_intro).unwrap();
        assert_eq!(with_intro.lines().take(r_i.keep_lines).collect::<Vec<_>>().join("\n").trim(), "Окей, есть два пути.");
        // вопрос после списка
        let t2 = "Могу так:\n- **Веб-страницу** — небольшой сайт\n- Скрипт на Python\n\nЧто из этого сделать?";
        let r2 = parse_reply_options(t2).expect("options after trailing question");
        assert_eq!(r2.options[0], ("Веб-страницу".to_string(), "небольшой сайт".to_string()));
        assert_eq!(r2.question, "Что из этого сделать?");
        // обычный итоговый список — не вопрос
        assert!(parse_reply_options("Что изменено:\n- app.rs\n- chat.rs\n- mod.rs").is_none());
        // один пункт или длинные пункты — не варианты
        assert!(parse_reply_options("Хочешь?\n- да").is_none());
        assert!(parse_reply_options(&format!("Какой вариант?\n- {}\n- b", "очень длинный ".repeat(12))).is_none());
        assert!(parse_reply_options("Просто текст без списка.").is_none());
    }

    #[test]
    fn semantic_title_helpers_skip_greetings_and_sanitize() {
        assert!(!is_substantive_for_title("привет"));
        assert!(!is_substantive_for_title("Привет!"));
        assert!(!is_substantive_for_title("hi"));
        assert!(!is_substantive_for_title("ок"));
        assert!(is_substantive_for_title("Почини выделение текста и сделай расширение для браузера"));

        assert_eq!(sanitize_generated_title("«Настройка браузерного расширения».").as_deref(), Some("Настройка браузерного расширения"));
        assert_eq!(sanitize_generated_title("**Фикс копирования текста**\nподробности").as_deref(), Some("Фикс копирования текста"));
        assert_eq!(sanitize_generated_title("   "), None);
    }

    #[test]
    fn provider_modes_stay_isolated_across_switches_and_old_chats() {
        let mut cfg = Config::default();
        let cur_gem = Pick { provider: Provider::Gemini, model: Some("g".into()), effort: Some("high".into()), mode: Mode::Bypass, ultra: false, fast: false };
        cfg.provider_modes.insert(Provider::Gemini.cli().into(), Mode::Bypass);

        // 1. Первое переключение с Gemini (Bypass) на Claude не должно переносить Bypass на Claude.
        let (p_claude, changed) = resolve_pick_mode(
            &mut cfg,
            &cur_gem,
            Pick { provider: Provider::Claude, model: Some("opus".into()), effort: Some("high".into()), mode: Mode::Bypass, ultra: false, fast: false },
            true,
        );
        assert!(changed);
        assert_eq!(p_claude.mode, Mode::Ask);
        assert_eq!(cfg.provider_modes.get(Provider::Claude.cli()), Some(&Mode::Ask));
        assert_eq!(cfg.provider_modes.get(Provider::Gemini.cli()), Some(&Mode::Bypass));

        // 2. Явный выбор режима у Claude запоминается только для Claude.
        let (p_claude_auto, changed) = resolve_pick_mode(
            &mut cfg,
            &p_claude,
            Pick { mode: Mode::Auto, ..p_claude.clone() },
            true,
        );
        assert!(changed);
        assert_eq!(p_claude_auto.mode, Mode::Auto);
        assert_eq!(cfg.provider_modes.get(Provider::Claude.cli()), Some(&Mode::Auto));

        // 3. Первое переключение на GPT (Codex) даёт CodexWorkspace, не перенося Auto/Bypass.
        let (p_codex, changed) = resolve_pick_mode(
            &mut cfg,
            &p_claude_auto,
            Pick { provider: Provider::Codex, model: Some("gpt-5".into()), effort: None, mode: Mode::Auto, ultra: false, fast: false },
            true,
        );
        assert!(changed);
        assert_eq!(p_codex.mode, Mode::CodexWorkspace);
        assert_eq!(cfg.provider_modes.get(Provider::Codex.cli()), Some(&Mode::CodexWorkspace));

        // 4. Явный выбор у GPT сохраняется, а возврат на Gemini и Claude восстанавливает их режимы.
        let (p_codex_rev, _) = resolve_pick_mode(&mut cfg, &p_codex, Pick { mode: Mode::CodexApproveForMe, ..p_codex.clone() }, true);
        let (back_gem, _) = resolve_pick_mode(&mut cfg, &p_codex_rev, cur_gem.clone(), true);
        assert_eq!(back_gem.mode, Mode::Bypass);
        let (back_claude, _) = resolve_pick_mode(&mut cfg, &back_gem, Pick { provider: Provider::Claude, model: Some("opus".into()), effort: None, mode: Mode::Bypass, ultra: false, fast: false }, true);
        assert_eq!(back_claude.mode, Mode::Auto);

        // 5. Смена только effort в старом чате Claude со старым Bypass не перетирает глобальный Auto для Claude.
        let old_claude_chat = Pick { provider: Provider::Claude, model: Some("opus".into()), effort: Some("high".into()), mode: Mode::Bypass, ultra: false, fast: false };
        let (_, changed) = resolve_pick_mode(
            &mut cfg,
            &old_claude_chat,
            Pick { effort: Some("medium".into()), ..old_claude_chat.clone() },
            false,
        );
        assert!(!changed);
        assert_eq!(cfg.provider_modes.get(Provider::Claude.cli()), Some(&Mode::Auto));
    }
}

fn head_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Идёт ли (закончился ли) самый первый ход чата: в переписке ровно одно «настоящее» сообщение пользователя.
fn is_first_turn(l: &Live) -> bool {
    l.s.messages.iter().filter(|m| matches!(m, Msg::User { steered: false, .. })).count() == 1
}

/// Разбор ответа быстрой модели: текст подсказки.
fn parse_suggestion(raw: &str) -> Option<String> {
    let clean = |v: &str| -> String { v.trim().trim_matches(|c: char| matches!(c, '"' | '«' | '»' | '`' | '*')).trim().to_string() };
    for line in raw.lines() {
        let line = line.trim().trim_start_matches(['*', '-', ' ']);
        if line.to_lowercase().starts_with("подсказка:") {
            let v = clean(&line["подсказка:".len()..]);
            if !(v.is_empty() || matches!(v.as_str(), "-" | "—" | "–" | "нет" | "none")) && v.chars().count() <= 200 {
                return Some(v);
            }
        }
    }
    None
}

/// Варианты ответа из конца сообщения агента: вопрос или призыв выбрать и список из 2–6 коротких
/// пунктов. Определяется сразу, без запросов к модели. Пустой результат — обычное сообщение.
pub fn parse_reply_options(text: &str) -> Option<ReplyOptions> {
    fn strip_md(s: &str) -> String {
        s.replace("**", "").replace('`', "").replace("__", "").trim().to_string()
    }
    fn item_of(line: &str) -> Option<String> {
        let l = line.trim_start();
        let rest = if let Some(r) = l.strip_prefix(['-', '*', '•']) {
            r.strip_prefix(' ')?
        } else {
            let digits = l.chars().take_while(char::is_ascii_digit).count();
            if digits == 0 || digits > 2 {
                return None;
            }
            let r = &l[digits..];
            r.strip_prefix(". ").or_else(|| r.strip_prefix(") "))?
        };
        let item = strip_list_number(&strip_md(rest)).to_string();
        (!item.is_empty()).then_some(item)
    }
    fn asks_to_choose(line: &str) -> bool {
        let l = line.to_lowercase();
        if l.trim_end().ends_with('?') {
            return true;
        }
        l.trim_end().ends_with(':')
            && ["выбер", "вариант", "какой", "какую", "какое", "какие", "что лучше", "предпочит", "хочешь", "хотите", "choose", "pick", "select", "which", "option", "prefer", "would you"].iter().any(|k| l.contains(k))
    }
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut end = lines.len();
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    // Завершающий вопрос после списка («Что выбираешь?») — запомним и пойдём искать список выше.
    let mut trailing_q: Option<String> = None;
    if item_of(lines[end - 1]).is_none() && lines[end - 1].trim().ends_with('?') && lines[end - 1].chars().count() <= 200 {
        trailing_q = Some(strip_md(lines[end - 1]));
        end -= 1;
        while end > 0 && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
    }
    let mut items: Vec<String> = vec![];
    let mut i = end;
    while i > 0 {
        if let Some(it) = item_of(lines[i - 1]) {
            items.push(it);
            i -= 1;
        } else if lines[i - 1].trim().is_empty() && i >= 2 && item_of(lines[i - 2]).is_some() {
            i -= 1;
        } else {
            break;
        }
    }
    items.reverse();
    if !(2..=6).contains(&items.len()) {
        return None;
    }
    let intro_idx = lines[..i].iter().rposition(|l| !l.trim().is_empty());
    let intro = intro_idx.map(|k| strip_md(lines[k]));
    let (question, keep_lines) = match (intro, trailing_q) {
        (Some(q), _) if asks_to_choose(&q) => (q, intro_idx.unwrap_or(i)),
        // Вопрос стоит после списка; вводную строку («Могу так:») уносим вместе со списком.
        (Some(q), Some(tq)) if q.ends_with(':') => (tq, intro_idx.unwrap_or(i)),
        (_, Some(tq)) => (tq, i),
        _ => return None,
    };
    let mut options = vec![];
    for it in items {
        if it.chars().count() > 110 {
            return None;
        }
        // «Название — пояснение» или «Название: пояснение» → заголовок и пояснение.
        let split = [" — ", " – ", " - ", ": "].iter().find_map(|sep| it.split_once(sep).filter(|(l, r)| l.chars().count() <= 48 && !r.trim().is_empty()));
        match split {
            Some((l, r)) => options.push((l.trim().to_string(), r.trim().to_string())),
            None => options.push((it.trim_end_matches(['.', ';', ',']).to_string(), String::new())),
        }
    }
    Some(ReplyOptions { question, options, keep_lines })
}

/// Убирает ведущий номер в квадратных скобках («[2] Текст» → «Текст»): у карточки вариантов свои буквы.
pub fn strip_list_number(s: &str) -> &str {
    let t = s.trim_start();
    if let Some(rest) = t.strip_prefix('[') {
        if let Some((num, tail)) = rest.split_once(']') {
            if (1..=2).contains(&num.len()) && num.chars().all(|c| c.is_ascii_digit()) && !tail.trim().is_empty() {
                return tail.trim_start();
            }
        }
    }
    s
}

/// Игнорируем короткие приветствия вроде «привет», чтобы не называть чат по ним.
fn is_substantive_for_title(text: &str) -> bool {
    let norm: String = text
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
        .collect();
    let words: Vec<&str> = norm.split_whitespace().collect();
    if words.is_empty() {
        return false;
    }
    const GREETINGS: &[&str] = &[
        "привет", "прив", "здарова", "здорово", "здравствуй", "здравствуйте", "ку", "йо", "хай",
        "добрый", "день", "вечер", "утро", "приветствую", "салют", "алло", "тут",
        "hi", "hello", "hey", "yo", "sup", "ok", "okay", "ок", "окей", "да", "нет", "ага", "угу",
    ];
    if words.len() <= 3 && words.iter().all(|w| GREETINGS.contains(w)) {
        return false;
    }
    norm.trim().chars().count() >= 4
}

fn sanitize_generated_title(raw: &str) -> Option<String> {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let trimmed = line
        .trim_start_matches(|c: char| matches!(c, '#' | '-' | '*' | '>' | '•' | ' '))
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | ':' | ';'))
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '«' | '»' | '*' | '_' | ' '))
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | ':' | ';'))
        .trim();
    let compact: String = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return None;
    }
    let out = if compact.chars().count() > 60 {
        format!("{}…", compact.chars().take(60).collect::<String>())
    } else {
        compact
    };
    Some(out)
}

fn run_title_cli(acc: &Account, cmd: &Path, prompt: &str) -> Option<String> {
    let cwd = crate::config::data_dir();
    let _ = std::fs::create_dir_all(&cwd);
    let env = acc.env();
    let args: Vec<String> = match acc.provider {
        Provider::Claude => vec![
            "-p".into(),
            "--model".into(),
            "haiku".into(),
            "--no-session-persistence".into(),
            "--tools".into(),
            String::new(),
            "--output-format".into(),
            "text".into(),
            prompt.into(),
        ],
        Provider::Codex => vec![
            "exec".into(),
            "-c".into(),
            "model_reasoning_effort=\"low\"".into(),
            "--skip-git-repo-check".into(),
            "--sandbox".into(),
            "read-only".into(),
            "--ephemeral".into(),
            prompt.into(),
        ],
        Provider::Gemini => vec!["-p".into(), prompt.into()],
    };
    let (ok, out, _) = crate::proto::proc::run(cmd, &args, &env, &cwd)?;
    if !ok {
        return None;
    }
    Some(out)
}

/// Уведомить мост браузерного расширения о новом названии чата, чтобы переименовать группу вкладок в Chromium.
fn notify_browser_group_rename(chat_id: &str, title: &str) {
    let chat_id = chat_id.to_string();
    let title = title.to_string();
    std::thread::spawn(move || {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        let run = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let uid = unsafe { libc::getuid() };
                let p = PathBuf::from(format!("/run/user/{uid}"));
                if p.is_dir() { p } else { PathBuf::from("/tmp") }
            });
        let sock = run.join("browser-mcp.sock");
        if let Ok(mut stream) = UnixStream::connect(&sock) {
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let payload = serde_json::json!({
                "cmd": "rename_group",
                "chat_id": chat_id,
                "title": title,
            });
            let _ = writeln!(stream, "{payload}");
        }
    });
}

/// Укорачивает длинный вывод/деталь инструмента для телефона по числу строк и байт (без разрыва UTF-8).
fn trim_remote_text(s: &str, max_lines: usize, max_bytes: usize) -> String {
    let mut out = String::new();
    for (i, line) in s.lines().take(max_lines).enumerate() {
        if i > 0 {
            if out.len() + 1 > max_bytes {
                break;
            }
            out.push('\n');
        }
        let remain = max_bytes.saturating_sub(out.len());
        if line.len() <= remain {
            out.push_str(line);
        } else {
            let mut end = remain;
            while end > 0 && !line.is_char_boundary(end) {
                end -= 1;
            }
            out.push_str(&line[..end]);
            out.push('…');
            break;
        }
    }
    out
}
