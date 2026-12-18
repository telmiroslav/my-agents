//! Настройки: корни дерева папок и аккаунты.
//! Файл: ~/.config/my-agents/config.json.

use crate::proto::Mode;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Codex,
    Gemini,
}

impl Provider {
    pub const ALL: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Gemini];

    pub fn name(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Codex => "GPT",
            Provider::Gemini => "Gemini",
        }
    }

    pub fn cli(self) -> &'static str {
        match self {
            Provider::Claude => "Claude Code",
            Provider::Codex => "Codex CLI",
            Provider::Gemini => "Antigravity CLI",
        }
    }

    pub fn color(self) -> egui::Color32 {
        match self {
            Provider::Claude => egui::Color32::from_rgb(0xd9, 0x71, 0x50),
            Provider::Codex => egui::Color32::from_rgb(0x66, 0x79, 0xff),
            Provider::Gemini => egui::Color32::from_rgb(0xff, 0xff, 0xff),
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Provider::Claude => "C",
            Provider::Codex => "G",
            Provider::Gemini => "\u{f005}",
        }
    }

    fn binary(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::Gemini => "agy",
        }
    }

    fn fallbacks(self) -> &'static [&'static str] {
        match self {
            // Codex CLI, который ставится вместе с приложением ChatGPT.
            Provider::Codex => &["/usr/lib/chatgpt/resources/codex"],
            _ => &[],
        }
    }

    /// Полный путь к официальному CLI, если он установлен.
    pub fn command(self) -> Option<PathBuf> {
        find_command(self.binary(), self.fallbacks())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub provider: Provider,
    /// Подпись в интерфейсе: «Claude 1», «Рабочий Gemini»…
    pub label: String,
    /// Отдельная папка профиля CLI. None — обычный профиль CLI
    /// (тот же вход, что и в терминале).
    #[serde(default)]
    pub home: Option<PathBuf>,
}

impl Account {
    /// Создаёт папку отдельного профиля перед запуском CLI.
    pub fn ensure_home(&self) {
        if let Some(h) = &self.home {
            let _ = fs::create_dir_all(h);
        }
    }

    /// Переменные окружения, которые отделяют профиль этого аккаунта.
    pub fn env(&self) -> Vec<(String, String)> {
        let Some(h) = &self.home else { return vec![] };
        let h = h.to_string_lossy().into_owned();
        match self.provider {
            Provider::Claude => vec![("CLAUDE_CONFIG_DIR".into(), h)],
            Provider::Codex => vec![("CODEX_HOME".into(), h)],
            // agy хранит вход в системном хранилище ключей; для отдельного
            // профиля просим хранить его в файле внутри папки профиля.
            Provider::Gemini => vec![("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into())],
        }
    }

    /// Дополнительные аргументы CLI для профиля (у agy папка задаётся флагом).
    pub fn profile_args(&self) -> Vec<String> {
        match (&self.home, self.provider) {
            (Some(h), Provider::Gemini) => vec!["--gemini-dir".into(), h.to_string_lossy().into_owned()],
            _ => vec![],
        }
    }
}

/// Узел своего дерева: папка на диске или просто группа. Вложенность задаёт
/// пользователь, она не обязана совпадать с расположением папок на диске.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub children: Vec<Node>,
}

impl Node {
    pub fn new(name: String, path: Option<PathBuf>) -> Node {
        Node { id: format!("n{:08x}", rand::random::<u32>()), name, path, children: vec![] }
    }

    fn contains(&self, id: &str) -> bool {
        self.id == id || self.children.iter().any(|c| c.contains(id))
    }
}

fn find<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Node> {
    nodes.iter().find_map(|n| if n.id == id { Some(n) } else { find(&n.children, id) })
}

fn find_mut<'a>(nodes: &'a mut [Node], id: &str) -> Option<&'a mut Node> {
    for n in nodes.iter_mut() {
        if n.id == id {
            return Some(n);
        }
        if let Some(x) = find_mut(&mut n.children, id) {
            return Some(x);
        }
    }
    None
}

fn take(nodes: &mut Vec<Node>, id: &str) -> Option<Node> {
    if let Some(i) = nodes.iter().position(|n| n.id == id) {
        return Some(nodes.remove(i));
    }
    nodes.iter_mut().find_map(|n| take(&mut n.children, id))
}

/// Id строки «Без папки» в дереве: это не настоящий узел, а место среди корневых
/// элементов, которое пользователь выбирает перетаскиванием.
pub const NO_FOLDER: &str = "__no_folder";

/// Закреплённый чат.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pinned {
    pub folder: PathBuf,
    pub id: String,
}

/// Что выбрано в поле ввода: провайдер, модель, уровень рассуждения и режим.
/// Конкретный аккаунт выбирается сам из пула провайдера.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    pub provider: Provider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub mode: Mode,
    /// Claude: Ultracode.
    #[serde(default)]
    pub ultra: bool,
    /// Codex: быстрый режим.
    #[serde(default)]
    pub fast: bool,
}

/// Привязанное удалённое устройство (iPhone и т.д.).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub platform: String,
    /// Постоянный открытый ключ X25519 телефона (hex). Им телефон доказывает, кто он, при каждом
    /// подключении; секретная часть есть только на самом телефоне. Записи старых версий с
    /// токеном вместо ключа не подходят к новому шифрованию и отбрасываются при запуске.
    #[serde(default)]
    pub public_key: String,
    pub paired_at: chrono::DateTime<chrono::Utc>,
    #[serde(default)]
    pub apns_token: Option<String>,
    #[serde(default)]
    pub apns_sandbox: bool,
    /// Виды уведомлений (`reply`, `approval`, `ask`, `error`), выключенные на этом устройстве.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub muted_kinds: Vec<String>,
}

/// Настройки push-уведомлений на iPhone.
///
/// По умолчанию ПК отправляет пуши через встроенный Cloudflare Worker Push Relay (без ключей на ПК;
/// включение и выбор типов уведомлений делаются на самом iPhone). Поля `.p8` нужны только для
/// собственной сборки iOS со своим Apple Developer аккаунтом и задаются через `config.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApnsConfig {
    /// Переопределение адреса Push Relay (например, свой Cloudflare Worker).
    /// Если пусто — используется `MY_AGENTS_PUSH_RELAY_URL` или встроенный адрес.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relay_url: String,
    /// Отключить отправку пушей с этого ПК (обычно управляется на iPhone).
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    /// Необязательный прямой режим для собственной сборки iOS: путь к файлу AuthKey_XXXXXX.p8.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team_id: String,
    #[serde(default = "default_bundle_id", skip_serializing_if = "is_default_bundle_id")]
    pub bundle_id: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sandbox: bool,
}

impl Default for ApnsConfig {
    fn default() -> Self {
        Self {
            relay_url: String::new(),
            disabled: false,
            key_path: String::new(),
            key_id: String::new(),
            team_id: String::new(),
            bundle_id: default_bundle_id(),
            sandbox: false,
        }
    }
}

fn default_bundle_id() -> String {
    "com.myagents.ios".into()
}

fn is_default_bundle_id(s: &str) -> bool {
    s.is_empty() || s == "com.myagents.ios"
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Настройки встроенного сервера удалённого доступа.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Постоянный 32-байтный секрет (hex) для шифрования адреса туннеля, чтобы iPhone переподключался сам без повторного QR.
    #[serde(default)]
    pub tunnel_secret: String,
    /// Секретный ключ X25519 этого ПК (hex) для сквозного шифрования с телефоном. Его открытая часть
    /// уходит телефону в QR-коде. Новый ключ — значит, все телефоны придётся привязать заново.
    #[serde(default)]
    pub server_key: String,
    /// Адрес привязки сокета: по умолчанию "0.0.0.0" (доступ по локальной сети и через встроенный туннель).
    #[serde(default = "default_remote_bind")]
    pub bind: String,
    #[serde(default = "default_remote_port")]
    pub port: u16,
    #[serde(default)]
    pub devices: Vec<PairedDevice>,
    #[serde(default)]
    pub apns: ApnsConfig,
}

fn default_remote_bind() -> String {
    "0.0.0.0".into()
}

fn default_remote_port() -> u16 {
    8787
}

impl Default for RemoteConfig {
    fn default() -> Self {
        RemoteConfig {
            enabled: false,
            tunnel_secret: String::new(),
            server_key: String::new(),
            bind: default_remote_bind(),
            port: default_remote_port(),
            devices: vec![],
            apns: ApnsConfig::default(),
        }
    }
}

/// Настройки уведомлений (десктоп Linux + iPhone APNs).
/// Все типы уведомлений (ответы, разрешения, вопросы, ошибки) всегда включены;
/// на ПК уведомления показываются только когда окно не в фокусе.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotifyConfig {
    /// Показывать системные уведомления на Linux-десктопе (только когда окно не в фокусе).
    #[serde(default = "yes")]
    pub desktop_enabled: bool,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        NotifyConfig {
            desktop_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Своё дерево папок (поле roots старых версий больше не используется).
    #[serde(default)]
    pub tree: Vec<Node>,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default = "yes")]
    pub show_limits: bool,
    /// Серая подсказка следующего сообщения в поле ввода (Tab или → — принять) и кнопки быстрых ответов.
    #[serde(default = "yes")]
    pub prompt_suggestions: bool,
    #[serde(default)]
    pub accounts_collapsed: bool,
    #[serde(default)]
    pub pinned_collapsed: bool,
    #[serde(default)]
    pub collapsed_providers: Vec<Provider>,
    #[serde(default)]
    pub pinned: Vec<Pinned>,
    /// Язык интерфейса: «ru» или «en».
    #[serde(default = "default_language")]
    pub language: String,
    /// Язык ответов агентов: пусто — не указывать, «ru» или «en».
    #[serde(default)]
    pub reply_language: String,
    /// Сколько корневых узлов дерева стоит выше строки «Без папки» (0 — она сверху).
    #[serde(default)]
    pub no_folder_pos: usize,
    /// Последний выбор пользователя (провайдер, модель, уровень, режим): сохраняется
    /// между переходами по чатам и перезапусками приложения.
    #[serde(default)]
    pub last_pick: Option<Pick>,
    /// Последний выбранный режим разрешений отдельно для каждого провайдера (ключ — `Provider::cli()`):
    /// «разрешать всё» у Gemini не переезжает на Claude и GPT.
    #[serde(default)]
    pub provider_modes: std::collections::HashMap<String, crate::proto::Mode>,
    /// Встроенный сервер удалённого доступа для iPhone (локальная сеть и туннель, всё со сквозным шифрованием) и привязанные устройства.
    #[serde(default)]
    pub remote: RemoteConfig,
    /// Уведомления на десктоп и iPhone.
    #[serde(default)]
    pub notify: NotifyConfig,
    /// MCP-серверы, которые пользователь явно удалил у конкретного провайдера:
    /// автосинхронизация не будет добавлять их туда обратно.
    #[serde(default)]
    pub mcp_excluded: Vec<(String, Provider)>,
}

fn default_language() -> String {
    "ru".into()
}

fn yes() -> bool {
    true
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}


pub fn config_file() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
    base.join("my-agents").join("config.json")
}

/// Папка с данными приложения: профили аккаунтов, кэш моделей.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"));
    base.join("my-agents")
}

fn is_executable(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

pub fn find_command(name: &str, fallbacks: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        let p = dir.join(name);
        if is_executable(&p) {
            return Some(p);
        }
    }
    let local = home().join(".local/bin").join(name);
    if is_executable(&local) {
        return Some(local);
    }
    fallbacks.iter().map(PathBuf::from).find(|p| is_executable(p))
}

impl Default for Config {
    fn default() -> Self {
        Config {
            tree: vec![],
            accounts: default_accounts(),
            show_limits: true,
            prompt_suggestions: true,
            accounts_collapsed: false,
            pinned_collapsed: false,
            collapsed_providers: vec![],
            pinned: vec![],
            language: default_language(),
            reply_language: String::new(),
            no_folder_pos: 0,
            last_pick: None,
            provider_modes: Default::default(),
            remote: RemoteConfig::default(),
            notify: NotifyConfig::default(),
            mcp_excluded: vec![],
        }
    }
}

fn default_accounts() -> Vec<Account> {
    Provider::ALL
        .iter()
        .map(|p| Account { id: format!("{}-1", p.binary()), provider: *p, label: format!("{} 1", p.name()), home: None })
        .collect()
}

impl Config {
    pub fn load() -> Config {
        let f = config_file();
        match fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str::<Config>(&s).ok()) {
            Some(mut c) => {
                if c.accounts.is_empty() {
                    c.accounts = default_accounts();
                    let _ = c.save();
                }
                c
            }
            None => {
                let c = Config::default();
                if !f.exists() {
                    let _ = c.save();
                }
                c
            }
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let f = config_file();
        if let Some(d) = f.parent() {
            fs::create_dir_all(d)?;
        }
        // Старые поля (agents, roots, terminal_font_size) не сохраняем.
        // Пишем атомарно через временный файл, чтобы не потерять конфиг при внезапном выключении.
        let tmp = f.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        fs::rename(tmp, f)
    }

    pub fn account(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    // ---------- закреплённые чаты ----------

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|p| p.id == id)
    }

    pub fn toggle_pin(&mut self, folder: &Path, id: &str) {
        if self.is_pinned(id) {
            self.pinned.retain(|p| p.id != id);
        } else {
            self.pinned.push(Pinned { folder: folder.to_path_buf(), id: id.to_string() });
        }
    }

    /// Переставить закреплённый чат `id` перед (`after = false`) или после (`after = true`) чата `target`.
    pub fn place_pinned(&mut self, id: &str, target: &str, after: bool) -> bool {
        if id == target {
            return false;
        }
        let Some(from) = self.pinned.iter().position(|p| p.id == id) else { return false };
        if !self.pinned.iter().any(|p| p.id == target) {
            return false;
        }
        let item = self.pinned.remove(from);
        let to = self.pinned.iter().position(|p| p.id == target).unwrap_or(self.pinned.len());
        let ins = if after { (to + 1).min(self.pinned.len()) } else { to };
        self.pinned.insert(ins, item);
        true
    }

    // ---------- дерево ----------

    pub fn node(&self, id: &str) -> Option<&Node> {
        find(&self.tree, id)
    }

    pub fn node_mut(&mut self, id: &str) -> Option<&mut Node> {
        find_mut(&mut self.tree, id)
    }

    /// Добавить узел внутрь `parent` (None — в корень).
    pub fn add_node(&mut self, parent: Option<&str>, node: Node) {
        match parent.and_then(|p| find_mut(&mut self.tree, p)) {
            Some(p) => p.children.push(node),
            None => self.tree.push(node),
        }
    }

    pub fn remove_node(&mut self, id: &str) -> Option<Node> {
        let anchor = self.nf_anchor();
        let n = take(&mut self.tree, id);
        self.nf_restore(anchor, Some(id));
        n
    }

    /// Где стоит «Без папки» среди корневых узлов (индекс, не больше их числа).
    pub fn no_folder_pos(&self) -> usize {
        self.no_folder_pos.min(self.tree.len())
    }

    /// Корневые узлы выше строки «Без папки».
    fn nf_anchor(&self) -> Vec<String> {
        self.tree[..self.no_folder_pos()].iter().map(|n| n.id.clone()).collect()
    }

    /// После правки дерева «Без папки» остаётся сразу под ближайшим из прежних соседей сверху.
    fn nf_restore(&mut self, anchor: Vec<String>, skip: Option<&str>) {
        self.no_folder_pos = anchor
            .iter()
            .rev()
            .filter(|id| Some(id.as_str()) != skip)
            .find_map(|id| self.tree.iter().position(|n| n.id == *id))
            .map(|i| i + 1)
            .unwrap_or(0);
    }

    /// Поставить «Без папки» рядом с корневым узлом `target`.
    pub fn place_no_folder(&mut self, target: &str, after: bool) -> bool {
        let Some(i) = self.tree.iter().position(|n| n.id == target) else { return false };
        self.no_folder_pos = if after { i + 1 } else { i };
        true
    }

    /// Переместить узел внутрь другого (None — в корень). Нельзя вложить узел
    /// сам в себя или в своего потомка.
    pub fn move_node(&mut self, id: &str, into: Option<&str>) -> bool {
        if id == NO_FOLDER {
            // «Без папки» живёт только среди корневых элементов: в корень — в самый конец.
            if into.is_some() {
                return false;
            }
            self.no_folder_pos = self.tree.len();
            return true;
        }
        if let Some(target) = into {
            match self.node(id) {
                Some(n) if !n.contains(target) => {}
                _ => return false,
            }
            // Вкладывать можно только в группу: папка в папку не кладётся.
            if self.node(target).is_some_and(|t| t.path.is_some()) {
                return false;
            }
        }
        let anchor = self.nf_anchor();
        let Some(n) = take(&mut self.tree, id) else { return false };
        self.add_node(into, n);
        self.nf_restore(anchor, Some(id));
        true
    }

    /// Поставить узел рядом с другим: перед ним или после него (на том же уровне).
    /// Любой из двух может быть строкой «Без папки», но она остаётся среди корневых.
    pub fn place_node(&mut self, id: &str, target: &str, after: bool) -> bool {
        if id == target {
            return false;
        }
        if id == NO_FOLDER {
            return self.place_no_folder(target, after);
        }
        if self.node(id).is_some_and(|n| n.contains(target)) {
            return false;
        }
        let anchor = self.nf_anchor();
        let Some(n) = take(&mut self.tree, id) else { return false };
        if target == NO_FOLDER {
            self.nf_restore(anchor, Some(id));
            let p = self.no_folder_pos();
            self.tree.insert(p, n);
            if !after {
                self.no_folder_pos = p + 1;
            }
            return true;
        }
        fn insert(list: &mut Vec<Node>, target: &str, after: bool, n: &mut Option<Node>) -> bool {
            if let Some(i) = list.iter().position(|x| x.id == target) {
                list.insert(if after { i + 1 } else { i }, n.take().unwrap());
                return true;
            }
            list.iter_mut().any(|x| insert(&mut x.children, target, after, n))
        }
        let mut cell = Some(n);
        if !insert(&mut self.tree, target, after, &mut cell) {
            if let Some(n) = cell {
                self.tree.push(n);
            }
        }
        self.nf_restore(anchor, Some(id));
        true
    }

    /// Переставить аккаунт `id` сразу после аккаунта `after_id`.
    pub fn move_account_after(&mut self, id: &str, after_id: &str) {
        if id == after_id {
            return;
        }
        let Some(from) = self.accounts.iter().position(|a| a.id == id) else { return };
        let a = self.accounts.remove(from);
        let to = self.accounts.iter().position(|x| x.id == after_id).map(|i| i + 1).unwrap_or(self.accounts.len());
        self.accounts.insert(to, a);
    }

    /// Переставить аккаунт `id` перед аккаунтом `before` (тот же провайдер).
    pub fn move_account(&mut self, id: &str, before: &str) {
        if id == before {
            return;
        }
        let Some(from) = self.accounts.iter().position(|a| a.id == id) else { return };
        let a = self.accounts.remove(from);
        let to = self.accounts.iter().position(|x| x.id == before).unwrap_or(self.accounts.len());
        self.accounts.insert(to, a);
    }

    /// Сдвинуть аккаунт на одну позицию среди аккаунтов своего провайдера.
    pub fn shift_account(&mut self, id: &str, up: bool) {
        let Some(a) = self.account(id).cloned() else { return };
        let same: Vec<String> = self.accounts.iter().filter(|x| x.provider == a.provider).map(|x| x.id.clone()).collect();
        let Some(i) = same.iter().position(|x| *x == a.id) else { return };
        if up && i > 0 {
            self.move_account(id, &same[i - 1].clone());
        } else if !up && i + 1 < same.len() {
            let after = same[i + 1].clone();
            self.move_account(&after, id);
        }
    }

    /// Новый аккаунт провайдера. Первый аккаунт использует обычный профиль CLI,
    /// следующие получают свою папку, чтобы входы не пересекались.
    pub fn add_account(&mut self, provider: Provider) -> Account {
        let n = self.accounts.iter().filter(|a| a.provider == provider).count() + 1;
        let mut i = n;
        let id = loop {
            let id = format!("{}-{i}", provider.binary());
            if self.account(&id).is_none() {
                break id;
            }
            i += 1;
        };
        let home = if n == 1 { None } else { Some(data_dir().join("accounts").join(&id)) };
        let a = Account { id, provider, label: format!("{} {n}", provider.name()), home };
        self.accounts.push(a.clone());
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_moves_and_refuses_cycles() {
        let mut c = Config::default();
        let a = Node::new("A".into(), None);
        let b = Node::new("B".into(), None);
        let (ia, ib) = (a.id.clone(), b.id.clone());
        c.add_node(None, a);
        c.add_node(None, b);
        assert!(c.move_node(&ib, Some(&ia)));
        assert_eq!(c.tree.len(), 1);
        assert_eq!(c.tree[0].children[0].id, ib);
        // A внутрь своего потомка B — нельзя
        assert!(!c.move_node(&ia, Some(&ib)));
        assert!(c.move_node(&ib, None));
        assert_eq!(c.tree.len(), 2);
        // в папку (узел с путём) ничего не вкладывается
        let f = Node::new("F".into(), Some(PathBuf::from("/tmp")));
        let fid = f.id.clone();
        c.add_node(None, f);
        assert!(!c.move_node(&ib, Some(&fid)));
        assert!(c.node(&fid).unwrap().children.is_empty());
        // B перед A, потом после A
        assert!(c.place_node(&ib, &ia, false));
        assert_eq!(c.tree[0].id, ib);
        assert!(c.place_node(&ib, &ia, true));
        assert_eq!(c.tree[1].id, ib);
    }

    fn ids(c: &Config) -> Vec<String> {
        // Корневые узлы в порядке показа, «Без папки» — как «*».
        let mut v: Vec<String> = c.tree.iter().map(|n| n.name.clone()).collect();
        v.insert(c.no_folder_pos(), "*".into());
        v
    }

    fn id_of(c: &Config, name: &str) -> String {
        c.tree.iter().find(|n| n.name == name).unwrap().id.clone()
    }

    #[test]
    fn no_folder_is_a_movable_root_item() {
        let mut c = Config::default();
        for n in ["A", "B", "C"] {
            c.add_node(None, Node::new(n.into(), None));
        }
        // по умолчанию сверху
        assert_eq!(ids(&c), ["*", "A", "B", "C"]);
        let (a, b) = (id_of(&c, "A"), id_of(&c, "B"));
        // «Без папки» после B, потом перед A, потом в конец
        assert!(c.place_node(NO_FOLDER, &b, true));
        assert_eq!(ids(&c), ["A", "B", "*", "C"]);
        assert!(c.place_node(NO_FOLDER, &a, false));
        assert_eq!(ids(&c), ["*", "A", "B", "C"]);
        assert!(c.move_node(NO_FOLDER, None));
        assert_eq!(ids(&c), ["A", "B", "C", "*"]);
        // в группу её не положить
        let g = Node::new("G".into(), None);
        let gid = g.id.clone();
        c.add_node(None, g);
        assert!(!c.move_node(NO_FOLDER, Some(&gid)));
        // и рядом с вложенным узлом тоже
        assert!(c.move_node(&b, Some(&gid)));
        assert!(!c.place_node(NO_FOLDER, &b, false));
        assert_eq!(ids(&c), ["A", "C", "*", "G"]);
    }

    #[test]
    fn no_folder_stays_put_when_neighbours_move() {
        let mut c = Config::default();
        for n in ["A", "B", "C", "D"] {
            c.add_node(None, Node::new(n.into(), None));
        }
        let (a, b, cc, d) = (id_of(&c, "A"), id_of(&c, "B"), id_of(&c, "C"), id_of(&c, "D"));
        assert!(c.place_node(NO_FOLDER, &b, true));
        assert_eq!(ids(&c), ["A", "B", "*", "C", "D"]);
        // A уехал вниз — «Без папки» осталась под B
        assert!(c.place_node(&a, &d, true));
        assert_eq!(ids(&c), ["B", "*", "C", "D", "A"]);
        // удаление узла над ней сдвигает её вместе со всеми
        c.remove_node(&b);
        assert_eq!(ids(&c), ["*", "C", "D", "A"]);
        // узел можно бросить прямо перед ней и сразу после неё
        assert!(c.place_node(&cc, NO_FOLDER, false));
        assert_eq!(ids(&c), ["C", "*", "D", "A"]);
        assert!(c.place_node(&d, NO_FOLDER, false));
        assert_eq!(ids(&c), ["C", "D", "*", "A"]);
        assert!(c.place_node(&a, NO_FOLDER, false));
        assert_eq!(ids(&c), ["C", "D", "A", "*"]);
        assert!(c.place_node(&cc, NO_FOLDER, true));
        assert_eq!(ids(&c), ["D", "A", "*", "C"]);
    }

    #[test]
    fn old_config_without_no_folder_pos_puts_it_on_top() {
        let c: Config = serde_json::from_str(r#"{"tree":[{"id":"n1","name":"A"}]}"#).unwrap();
        assert_eq!(c.no_folder_pos(), 0);
        assert_eq!(c.tree.len(), 1);
    }

    #[test]
    fn accounts_reorder_within_provider() {
        let mut c = Config { accounts: vec![], ..Config::default() };
        let a1 = c.add_account(Provider::Claude).id;
        let _g = c.add_account(Provider::Codex).id;
        let a2 = c.add_account(Provider::Claude).id;
        c.shift_account(&a2, true);
        let order: Vec<_> = c.accounts.iter().filter(|a| a.provider == Provider::Claude).map(|a| a.id.clone()).collect();
        assert_eq!(order, vec![a2.clone(), a1.clone()]);
        c.shift_account(&a2, false);
        let order: Vec<_> = c.accounts.iter().filter(|a| a.provider == Provider::Claude).map(|a| a.id.clone()).collect();
        assert_eq!(order, vec![a1, a2]);
    }

    #[test]
    fn pinned_chats_reorder() {
        let mut c = Config::default();
        let f = Path::new("/tmp/f");
        for id in ["c1", "c2", "c3"] {
            c.toggle_pin(f, id);
        }
        fn order(c: &Config) -> Vec<&str> {
            c.pinned.iter().map(|p| p.id.as_str()).collect()
        }
        assert_eq!(order(&c), ["c1", "c2", "c3"]);
        assert!(c.place_pinned("c3", "c1", false));
        assert_eq!(order(&c), ["c3", "c1", "c2"]);
        assert!(c.place_pinned("c3", "c2", true));
        assert_eq!(order(&c), ["c1", "c2", "c3"]);
        assert!(!c.place_pinned("c1", "c1", false));
        assert!(!c.place_pinned("missing", "c1", false));
        assert!(!c.place_pinned("c1", "missing", true));
    }

    #[test]
    fn last_pick_roundtrips_and_defaults_for_old_configs() {
        let old: Config = serde_json::from_str(r#"{"tree":[]}"#).unwrap();
        assert!(old.last_pick.is_none());

        let mut c = Config::default();
        let p = Pick {
            provider: Provider::Gemini,
            model: Some("gemini-4-neon".into()),
            effort: Some("xhigh".into()),
            mode: Mode::Auto,
            ultra: false,
            fast: false,
        };
        c.last_pick = Some(p.clone());
        let json = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.last_pick, Some(p));
    }
}
