//! Экран «Настройки»: слева список разделов, справа содержимое — как страница
//! настроек в приложении Claude. Открывается шестерёнкой в шапке списка слева
//! или Ctrl+, ; закрывается Esc и кнопкой «Назад».

use super::theme::{self, icon, *};
use super::widgets::{self, danger_button, hand, icon_button, menu_sep, menu_width, primary_button, soft_button, soft_button_enabled, switch_row, tag_flow, toggle_switch, MenuItem};
use crate::app::App;
use crate::config::{Account, Provider};
use crate::i18n::{self, t, Lang};
use crate::mcp::{self, AccountList, NewServer, Op, PluginSet, Row, Status};
use egui::{Align, Color32, Frame, Layout, Margin, RichText, Sense, Stroke, Ui};
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

/// Данные не старше этого считаем свежими при открытии раздела.
const FRESH: Duration = Duration::from_secs(90);
const CELL_W: f32 = 120.0;
const ACT_W: f32 = 114.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Remote,
    Browser,
    Mcp,
    Limits,
    Plugins,
    Language,
    Accounts,
    About,
}

impl Section {
    const ALL: [Section; 8] = [Section::Remote, Section::Browser, Section::Mcp, Section::Limits, Section::Plugins, Section::Language, Section::Accounts, Section::About];

    fn title(self) -> &'static str {
        match self {
            Section::Remote => t("Телефон и пуши", "Remote & pushes"),
            Section::Browser => t("Браузер", "Browser"),
            Section::Mcp => t("MCP-серверы", "MCP servers"),
            Section::Limits => t("Лимиты", "Limits"),
            Section::Plugins => t("Плагины и расширения", "Plugins & extensions"),
            Section::Language => t("Язык", "Language"),
            Section::Accounts => t("Аккаунты", "Accounts"),
            Section::About => t("О приложении", "About"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Section::Remote => icon::MOBILE,
            Section::Browser => icon::GLOBE,
            Section::Mcp => icon::PLUG,
            Section::Limits => icon::GAUGE,
            Section::Plugins => icon::PUZZLE,
            Section::Language => icon::GLOBE,
            Section::Accounts => icon::USER,
            Section::About => icon::INFO,
        }
    }
}

/// Сообщения из фоновых потоков.
enum Msg {
    Servers { gen: u64, list: AccountList },
    Plugins { gen: u64, account: Account, result: Result<PluginSet, String> },
    Ops(Vec<(String, Result<(), String>)>),
    PluginToggled(Result<(), String>),
    ApnsTest(Result<usize, String>),
    BrowserStatus(BrowserStatus),
}

#[derive(Clone, Default)]
struct BrowserStatus {
    bridge_running: bool,
    ext_connected: bool,
    ws_port: u16,
    ext_version: String,
    browser_name: String,
    last_agent: String,
    open_tabs: Option<usize>,
    group_tabs: Option<usize>,
    error: Option<String>,
}

#[derive(Default)]
struct BrowserUi {
    loading: bool,
    loaded_at: Option<Instant>,
    status: BrowserStatus,
}

/// Что спрашиваем у пользователя прямо в строке сервера.
#[derive(Clone, PartialEq)]
enum Confirm {
    Sync(String),
    Remove(String, Provider),
}

#[derive(Default)]
struct McpUi {
    gen: u64,
    results: Vec<AccountList>,
    pending: HashSet<String>,
    loaded_at: Option<Instant>,
    confirm: Option<Confirm>,
    /// Идёт изменение конфигов.
    busy: bool,
    report: Vec<(String, Result<(), String>)>,
    form_open: bool,
    form: NewServer,
    form_targets: Vec<Provider>,
    form_err: Option<String>,
}

#[derive(Default)]
struct PluginsUi {
    gen: u64,
    results: Vec<(Account, Result<PluginSet, String>)>,
    pending: HashSet<String>,
    loaded_at: Option<Instant>,
    busy: bool,
    error: Option<String>,
}

#[derive(Default)]
struct RemoteUi {
    port_text: String,
    apns_testing: bool,
    apns_result: Option<Result<usize, String>>,
}

pub struct SettingsState {
    pub open: bool,
    section: Section,
    remote: RemoteUi,
    browser: BrowserUi,
    mcp: McpUi,
    plugins: PluginsUi,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl SettingsState {
    pub fn new() -> SettingsState {
        let (tx, rx) = std::sync::mpsc::channel();
        SettingsState { open: false, section: Section::Remote, remote: RemoteUi::default(), browser: BrowserUi::default(), mcp: McpUi::default(), plugins: PluginsUi::default(), tx, rx }
    }
}

/// Действия, которые собираем при отрисовке строки и выполняем после.
enum RowAct {
    Ask(Confirm),
    Cancel,
    Sync(String),
    Remove(String, Provider),
}

impl App {
    pub fn toggle_settings(&mut self) {
        if self.settings.open {
            self.settings.open = false;
        } else {
            self.settings.open = true;
            self.settings.mcp.confirm = None;
        }
    }

    pub fn settings_ui(&mut self, ui: &mut Ui) {
        self.settings_pump();
        // Esc: сначала снимает вопрос в строке сервера, потом закрывает экран.
        // Если фокус в поле ввода, Esc только убирает фокус.
        let typing = ui.ctx().egui_wants_keyboard_input();
        if !typing && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.settings.mcp.confirm.take().is_none() {
                self.settings.open = false;
                return;
            }
        }
        self.settings_load_section();

        egui::Panel::left("settings-nav")
            .exact_size(236.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(SIDEBAR).inner_margin(Margin::symmetric(12, 14)))
            .show(ui, |ui| self.settings_nav(ui));
        egui::CentralPanel::no_frame().frame(Frame::NONE.fill(BG).inner_margin(Margin { left: 32, right: 32, top: 26, bottom: 0 })).show(ui, |ui| {
            let s = self.settings.section;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                centered(ui, |ui| match s {
                    Section::Remote => self.remote_section(ui),
                    Section::Browser => self.browser_section(ui),
                    Section::Mcp => self.mcp_section(ui),
                    Section::Limits => self.limits_section(ui),
                    Section::Plugins => self.plugins_section(ui),
                    Section::Language => self.language_section(ui),
                    Section::Accounts => self.accounts_section(ui),
                    Section::About => self.about_section(ui),
                });
                ui.add_space(40.0);
            });
        });
    }

    fn settings_nav(&mut self, ui: &mut Ui) {
        let (brect, bresp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), Sense::click());
        if bresp.hovered() {
            ui.painter().rect_filled(brect, 8, Color32::from_white_alpha(10));
        }
        widgets::glyph(ui, egui::pos2(brect.left() + 14.0, brect.center().y), icon::BACK, 13.0, if bresp.hovered() { TEXT } else { TEXT2 });
        widgets::text_at(ui, brect.left() + 34.0, brect.center().y, t("Назад к чатам", "Back to chats"), 14.0, if bresp.hovered() { TEXT } else { TEXT2 }, brect.width() - 40.0);
        if hand(bresp).clicked() {
            self.settings.open = false;
        }
        ui.add_space(10.0);
        ui.label(RichText::new(t("Настройки", "Settings")).size(20.0).color(TEXT));
        ui.add_space(10.0);
        for s in Section::ALL {
            let selected = self.settings.section == s;
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
            let p = ui.painter_at(rect);
            if selected {
                p.rect_filled(rect, 8, CARD_HI);
            } else if resp.hovered() {
                p.rect_filled(rect, 8, Color32::from_white_alpha(7));
            }
            let col = if selected { TEXT } else { TEXT2 };
            widgets::glyph(ui, egui::pos2(rect.left() + 18.0, rect.center().y), s.icon(), 14.0, if selected { TEXT } else { FAINT });
            widgets::text_at(ui, rect.left() + 38.0, rect.center().y, s.title(), 14.5, col, rect.width() - 46.0);
            if hand(resp).clicked() {
                self.settings.section = s;
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.label(RichText::new(t("Ctrl+, — открыть и закрыть", "Ctrl+, toggles this page")).size(11.0).color(FAINT));
        });
    }

    // ---------- фоновые данные ----------

    fn settings_pump(&mut self) {
        while let Ok(m) = self.settings.rx.try_recv() {
            match m {
                Msg::Servers { gen, list } => {
                    let st = &mut self.settings.mcp;
                    if gen != st.gen {
                        continue;
                    }
                    st.pending.remove(&list.account.id);
                    st.results.retain(|r| r.account.id != list.account.id);
                    st.results.push(list);
                }
                Msg::Plugins { gen, account, result } => {
                    let st = &mut self.settings.plugins;
                    if gen != st.gen {
                        continue;
                    }
                    st.pending.remove(&account.id);
                    st.results.retain(|(a, _)| a.id != account.id);
                    st.results.push((account, result));
                }
                Msg::Ops(results) => {
                    let ok = results.iter().filter(|(_, r)| r.is_ok()).count();
                    let bad = results.len() - ok;
                    self.settings.mcp.busy = false;
                    if ok > 0 {
                        for l in self.live.values_mut() {
                            l.restart_needed = true;
                        }
                    }
                    self.toast(if bad == 0 {
                        format!("{} {ok}", t("Готово. Изменено профилей:", "Done. Profiles changed:"))
                    } else {
                        format!("{} {ok}, {} {bad}", t("Изменено профилей:", "Profiles changed:"), t("ошибок:", "errors:"))
                    });
                    self.settings.mcp.report = results;
                    self.mcp_refresh();
                }
                Msg::PluginToggled(r) => {
                    self.settings.plugins.busy = false;
                    self.settings.plugins.error = r.err();
                    self.plugins_refresh();
                }
                Msg::ApnsTest(r) => {
                    self.settings.remote.apns_testing = false;
                    self.settings.remote.apns_result = Some(r);
                }
                Msg::BrowserStatus(st) => {
                    self.settings.browser.loading = false;
                    self.settings.browser.loaded_at = Some(Instant::now());
                    self.settings.browser.status = st;
                }
            }
        }
    }

    /// Раздел открыт: подгружаем данные, если их нет или они устарели.
    fn settings_load_section(&mut self) {
        match self.settings.section {
            Section::Browser if self.settings.browser.loaded_at.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) && !self.settings.browser.loading => self.browser_refresh(),
            Section::Mcp if self.settings.mcp.loaded_at.is_none_or(|t| t.elapsed() > FRESH) && self.settings.mcp.pending.is_empty() && !self.settings.mcp.busy => self.mcp_refresh(),
            Section::Plugins if self.settings.plugins.loaded_at.is_none_or(|t| t.elapsed() > FRESH) && self.settings.plugins.pending.is_empty() && !self.settings.plugins.busy => self.plugins_refresh(),
            _ => {}
        }
    }

    fn browser_refresh(&mut self) {
        self.settings.browser.loading = true;
        let (tx, ctx) = (self.settings.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let st = probe_browser_bridge();
            let _ = tx.send(Msg::BrowserStatus(st));
            ctx.request_repaint();
        });
    }

    fn browser_start_bridge(&mut self) {
        self.settings.browser.loading = true;
        let (tx, ctx) = (self.settings.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            start_browser_bridge();
            std::thread::sleep(Duration::from_millis(450));
            let st = probe_browser_bridge();
            let _ = tx.send(Msg::BrowserStatus(st));
            ctx.request_repaint();
        });
    }

    // ---------- Браузер (универсальное расширение Chromium) ----------

    fn browser_section(&mut self, ui: &mut Ui) {
        let loading = self.settings.browser.loading;
        let st = self.settings.browser.status.clone();
        let mut do_refresh = false;
        let mut do_start = false;

        page_title(
            ui,
            t("Браузер", "Browser"),
            t(
                "Универсальное расширение Chromium для всех агентов (Claude, GPT, Gemini) без привязки к аккаунтам. Цвет рамки и группы вкладок подстраивается под активного агента.",
                "Universal Chromium extension for all agents (Claude, GPT, Gemini) with no account sign-in. Border and tab group color match the active agent.",
            ),
            |ui| {
                if loading {
                    ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                }
                if soft_button_enabled(ui, &format!("{}  {}", icon::REFRESH, t("Проверить", "Check")), !loading).clicked() {
                    do_refresh = true;
                }
            },
        );

        let ext_dir = browser_mcp_dir().join("extension");
        let ext_installed_dir = ext_dir.is_dir();

        // Карточка статуса подключения (как в настройках Claude).
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.horizontal(|ui| {
                    theme::app_logo(ui, 30.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new("My Agents Browser").size(16.0).color(TEXT));
                        let sub = if st.ext_connected {
                            format!(
                                "{} · v{}",
                                if st.browser_name.is_empty() { "Chromium" } else { &st.browser_name },
                                if st.ext_version.is_empty() { "1.0.0" } else { &st.ext_version }
                            )
                        } else if st.bridge_running {
                            t("Мост запущен, ожидает подключения расширения в Chromium", "Bridge is running, waiting for the Chromium extension").into()
                        } else {
                            t("Локальный мост не запущен", "Local bridge is not running").into()
                        };
                        ui.label(RichText::new(sub).size(12.5).color(TEXT2));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (lbl, col) = if st.ext_connected {
                            (t("Подключено", "Connected"), OK)
                        } else if st.bridge_running {
                            (t("Ждёт расширение", "Waiting for extension"), WARN)
                        } else {
                            (t("Не запущен", "Not running"), BAD)
                        };
                        status_chip(ui, lbl, col);
                    });
                });

                ui.add(egui::Separator::default().spacing(6.0));
                kv(
                    ui,
                    t("Локальный мост", "Local bridge"),
                    &if st.bridge_running {
                        format!("127.0.0.1:{}", if st.ws_port == 0 { 18765 } else { st.ws_port })
                    } else {
                        t("остановлен", "stopped").into()
                    },
                );
                if st.ext_connected {
                    if let Some(n) = st.open_tabs {
                        let grp = st.group_tabs.unwrap_or(0);
                        kv(
                            ui,
                            t("Вкладки в Chromium", "Chromium tabs"),
                            &if grp > 0 {
                                format!("{n} ({}: {grp})", t("в группе агента", "in agent group"))
                            } else {
                                n.to_string()
                            },
                        );
                    }
                    let who = match st.last_agent.as_str() {
                        "claude" => "Claude",
                        "codex" => "GPT",
                        "gemini" => "Gemini",
                        _ => t("Ожидание", "Idle"),
                    };
                    kv(ui, t("Последний активный агент", "Last active agent"), who);
                }
                if let Some(err) = &st.error {
                    ui.label(RichText::new(err).size(12.0).color(WARN));
                }

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    if !st.bridge_running {
                        if primary_button(ui, &format!("{}  {}", icon::PLAY, t("Запустить мост", "Start bridge")), !loading).clicked() {
                            do_start = true;
                        }
                    }
                    if ext_installed_dir {
                        if soft_button(ui, &format!("{}  {}", icon::FOLDER_OPEN, t("Папка расширения", "Extension folder"))).clicked() {
                            crate::proto::proc::open_url(&ext_dir.to_string_lossy());
                        }
                        if soft_button(ui, &format!("{}  {}", icon::COPY, t("Скопировать путь", "Copy path"))).clicked() {
                            ui.ctx().copy_text(ext_dir.to_string_lossy().into_owned());
                            self.toast(t("Путь скопирован", "Path copied"));
                        }
                    }
                });
            });
        });

        ui.add_space(12.0);

        // Карточка: агенты и цвета подсветки (1 в 1 с scr).
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(RichText::new(t("Цвета агентов и доступ", "Agent colors & access")).size(15.0).color(TEXT));
                ui.label(
                    RichText::new(t(
                        "Один MCP-сервер `browser` работает у всех аккаунтов. Цвет рамки вкладки, курсора и группы вкладок совпадает с цветом агента в `scr`.",
                        "One `browser` MCP server works across all accounts. Tab glow, cursor and tab group color match `scr`.",
                    ))
                    .size(12.5)
                    .color(TEXT2),
                );
                ui.add_space(4.0);
                let items: [(Provider, Color32, &str, &str); 3] = [
                    (Provider::Claude, Provider::Claude.color(), "claude", t("Оранжевая рамка и группа вкладок", "Orange border & tab group")),
                    (Provider::Codex, Provider::Codex.color(), "codex", t("Синяя рамка и группа вкладок", "Blue border & tab group")),
                    (Provider::Gemini, Provider::Gemini.color(), "gemini", t("Белая рамка и группа вкладок", "White border & tab group")),
                ];
                for (prov, accent, key, desc) in items {
                    let active = st.ext_connected && st.last_agent == key;
                    let pool_n = self.pool(prov).len();
                    Frame::NONE
                        .fill(if active { CARD_HI } else { SIDEBAR })
                        .stroke(Stroke::new(1.0, if active { accent.gamma_multiply(0.75) } else { BORDER }))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::hover());
                            let cy = r.center().y;
                            theme::paint_badge(ui, egui::Rect::from_center_size(egui::pos2(r.left() + 10.0, cy), egui::vec2(20.0, 20.0)), prov);
                            let nw = widgets::text_at(ui, r.left() + 28.0, cy, prov.name(), 14.0, TEXT, 80.0);
                            ui.painter().circle_filled(egui::pos2(r.left() + 28.0 + nw + 12.0, cy), 4.5, accent);
                            widgets::text_at(ui, r.left() + 28.0 + nw + 24.0, cy, desc, 12.0, TEXT2, (r.width() - (28.0 + nw + 110.0)).max(40.0));
                            let right_txt = format!("{pool_n} {}", t("акк.", "acc."));
                            let g = widgets::layout(ui, &right_txt, 11.5, FAINT, 70.0);
                            ui.painter().galley(egui::pos2(r.right() - g.size().x, cy - g.size().y / 2.0), g, FAINT);
                        });
                }
            });
        });

        ui.add_space(12.0);

        // Инструкция установки (если понадобится в другом браузере).
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.label(RichText::new(t("Установка в Chromium / Chrome / Brave", "Install in Chromium / Chrome / Brave")).size(15.0).color(TEXT));
                ui.label(RichText::new(t("1. Открой chrome://extensions и включи «Режим разработчика».", "1. Open chrome://extensions and enable Developer mode.")).size(12.5).color(TEXT2));
                ui.label(RichText::new(t("2. Нажми «Загрузить распакованное расширение» и выбери папку:", "2. Click “Load unpacked” and select the folder:")).size(12.5).color(TEXT2));
                ui.label(RichText::new(ext_dir.display().to_string()).monospace().size(12.0).color(TEXT));
                ui.label(RichText::new(t("3. После обновления файлов расширения нажми стрелку обновления на его карточке.", "3. After updating extension files, click the reload icon on its card.")).size(12.5).color(FAINT));
            });
        });

        if do_refresh {
            self.browser_refresh();
        }
        if do_start {
            self.browser_start_bridge();
        }
    }

    fn mcp_refresh(&mut self) {
        let st = &mut self.settings.mcp;
        st.gen += 1;
        st.loaded_at = Some(Instant::now());
        st.pending = self.cfg.accounts.iter().map(|a| a.id.clone()).collect();
        for a in self.cfg.accounts.clone() {
            let (tx, ctx, gen) = (self.settings.tx.clone(), self.ctx.clone(), self.settings.mcp.gen);
            std::thread::spawn(move || {
                let result = mcp::list_servers(&a);
                let _ = tx.send(Msg::Servers { gen, list: AccountList { account: a, result } });
                ctx.request_repaint();
            });
        }
    }

    fn plugins_refresh(&mut self) {
        let st = &mut self.settings.plugins;
        st.gen += 1;
        st.loaded_at = Some(Instant::now());
        st.pending = self.cfg.accounts.iter().map(|a| a.id.clone()).collect();
        for a in self.cfg.accounts.clone() {
            let (tx, ctx, gen) = (self.settings.tx.clone(), self.ctx.clone(), self.settings.plugins.gen);
            std::thread::spawn(move || {
                let result = mcp::list_plugins(&a);
                let _ = tx.send(Msg::Plugins { gen, account: a, result });
                ctx.request_repaint();
            });
        }
    }

    fn run_ops(&mut self, ops: Vec<Op>) {
        if ops.is_empty() || self.settings.mcp.busy {
            return;
        }
        self.settings.mcp.busy = true;
        self.settings.mcp.report.clear();
        let (tx, ctx) = (self.settings.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let res = ops.iter().map(|op| (op.what.clone(), mcp::apply(op))).collect();
            let _ = tx.send(Msg::Ops(res));
            ctx.request_repaint();
        });
    }

    // ---------- MCP-серверы ----------

    fn mcp_section(&mut self, ui: &mut Ui) {
        let loading = !self.settings.mcp.pending.is_empty();
        let busy = self.settings.mcp.busy;
        let cols: Vec<Provider> = Provider::ALL.into_iter().filter(|p| !self.pool(*p).is_empty()).collect();
        let mut refresh = false;
        let mut sync_all = false;
        page_title(ui, t("MCP-серверы", "MCP servers"), t("Какие серверы подключены у каждого агента и работают ли они. Изменения идут через официальные команды CLI.", "Which servers each agent has and whether they work. Changes go through each CLI's official commands."), |ui| {
            if loading || busy {
                ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
            }
            if soft_button_enabled(ui, &format!("{}  {}", icon::REFRESH, t("Проверить", "Check")), !loading && !busy).clicked() {
                refresh = true;
            }
            if soft_button_enabled(ui, &format!("{}  {}", icon::SWAP, t("Синхронизировать все", "Sync all")), !loading && !busy).clicked() {
                sync_all = true;
            }
        });
        if refresh {
            self.mcp_refresh();
        }
        if sync_all {
            let accs = self.cfg.accounts.clone();
            let excl = self.cfg.mcp_excluded.clone();
            self.settings.mcp.busy = true;
            self.settings.mcp.report.clear();
            let (tx, ctx) = (self.settings.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let res = mcp::auto_sync_accounts(&accs, &excl);
                let _ = tx.send(Msg::Ops(res));
                ctx.request_repaint();
            });
        }

        let lists: Vec<(Provider, Vec<AccountList>)> = cols
            .iter()
            .map(|p| {
                let ids: Vec<String> = self.pool(*p).into_iter().map(|a| a.id).collect();
                let mut v: Vec<AccountList> = ids.iter().filter_map(|id| self.settings.mcp.results.iter().find(|r| r.account.id == *id).cloned()).collect();
                v.sort_by_key(|r| ids.iter().position(|i| *i == r.account.id));
                (*p, v)
            })
            .collect();
        let rows = mcp::build_rows(&lists);

        // Ошибки опроса: CLI не установлен, не ответил…
        for (p, accs) in &lists {
            for al in accs {
                if let Err(e) = &al.result {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon::WARN).color(WARN).size(12.0));
                        ui.label(RichText::new(format!("{} · {}: {e}", p.name(), al.account.label)).size(12.0).color(TEXT2));
                    });
                }
            }
        }

        let mut acts: Vec<RowAct> = vec![];
        let n = cols.len();
        card(ui, |ui| {
            // Шапка таблицы.
            Frame::NONE.inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let gap = ui.spacing().item_spacing.x;
                    let name_w = (ui.available_width() - CELL_W * n as f32 - ACT_W - gap * (n as f32 + 1.0)).max(150.0);
                    ui.allocate_ui_with_layout(egui::vec2(name_w, 22.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_width(name_w);
                        ui.label(RichText::new(t("СЕРВЕР", "SERVER")).size(11.0).color(FAINT));
                    });
                    for p in &cols {
                        ui.allocate_ui_with_layout(egui::vec2(CELL_W, 22.0), Layout::left_to_right(Align::Center), |ui| {
                            ui.set_width(CELL_W);
                            theme::provider_badge(ui, *p, 18.0);
                            ui.label(RichText::new(p.name()).size(13.0).color(TEXT));
                            let pend = self.pool(*p).iter().any(|a| self.settings.mcp.pending.contains(&a.id));
                            if pend {
                                ui.add(egui::Spinner::new().size(11.0).color(FAINT));
                            }
                        });
                    }
                    ui.allocate_ui_with_layout(egui::vec2(ACT_W, 22.0), Layout::right_to_left(Align::Center), |ui| {
                        ui.set_width(ACT_W);
                        ui.label(RichText::new(t("ДЕЙСТВИЯ", "ACTIONS")).size(11.0).color(FAINT));
                    });
                });
            });
            if rows.is_empty() {
                ui.add(egui::Separator::default().spacing(0.0));
                Frame::NONE.inner_margin(Margin::symmetric(14, 18)).show(ui, |ui| {
                    if loading {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
                            ui.label(RichText::new(t("Проверяю серверы…", "Checking servers…")).color(TEXT2));
                        });
                    } else {
                        ui.label(RichText::new(t("Ни у одного агента пока нет MCP-серверов. Добавь первый кнопкой ниже.", "No agent has MCP servers yet. Add the first one below.")).color(TEXT2));
                    }
                });
            }
            for row in &rows {
                ui.add(egui::Separator::default().spacing(0.0));
                self.mcp_row(ui, row, &cols, busy, &mut acts);
            }
        });

        for a in acts {
            match a {
                RowAct::Ask(c) => self.settings.mcp.confirm = Some(c),
                RowAct::Cancel => self.settings.mcp.confirm = None,
                RowAct::Sync(name) => {
                    self.settings.mcp.confirm = None;
                    let before = self.cfg.mcp_excluded.len();
                    self.cfg.mcp_excluded.retain(|(n, _)| n != &name);
                    if self.cfg.mcp_excluded.len() != before {
                        self.save_cfg();
                    }
                    if let Some(r) = rows.iter().find(|r| r.name == name) {
                        let (ops, _) = mcp::plan_sync(r);
                        self.run_ops(ops);
                    }
                }
                RowAct::Remove(name, p) => {
                    self.settings.mcp.confirm = None;
                    if !self.cfg.mcp_excluded.iter().any(|(n, prov)| n == &name && *prov == p) {
                        self.cfg.mcp_excluded.push((name.clone(), p));
                        self.save_cfg();
                    }
                    if let Some(c) = rows.iter().find(|r| r.name == name).and_then(|r| r.cell(p)) {
                        let ops = mcp::plan_remove(&name, &c.present);
                        self.run_ops(ops);
                    }
                }
            }
        }

        // Результат последнего изменения.
        if !self.settings.mcp.report.is_empty() {
            ui.add_space(10.0);
            let mut close = false;
            card(ui, |ui| {
                Frame::NONE.inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t("Результат", "Result")).size(13.0).color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = icon_button(ui, icon::CROSS, t("Скрыть", "Dismiss"), false).clicked());
                    });
                    for (what, r) in &self.settings.mcp.report {
                        match r {
                            Ok(()) => ui.label(RichText::new(format!("{}  {what}", icon::CHECK)).size(12.5).color(OK)),
                            Err(e) => ui.label(RichText::new(format!("{}  {what}: {e}", icon::CROSS)).size(12.5).color(BAD)),
                        };
                    }
                });
            });
            if close {
                self.settings.mcp.report.clear();
            }
        }

        ui.add_space(14.0);
        self.mcp_add_form(ui, &cols, &rows);
    }

    fn mcp_row(&self, ui: &mut Ui, row: &Row, cols: &[Provider], busy: bool, acts: &mut Vec<RowAct>) {
        let confirm = self.settings.mcp.confirm.clone();
        let missing: Vec<Account> = row.missing_accounts();
        let can_sync = row.spec.is_some() && !row.managed && !missing.is_empty();
        let installed_providers: Vec<Provider> = cols.iter().copied().filter(|p| row.cell(*p).is_some_and(|c| c.status.is_some())).collect();
        let can_manage = !row.managed && row.spec.is_some() && (can_sync || !installed_providers.is_empty());
        Frame::NONE.inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
            const MCP_ROW_H: f32 = 46.0;
            let gap = ui.spacing().item_spacing.x;
            let total_w = ui.available_width();
            let name_w = (total_w - CELL_W * cols.len() as f32 - ACT_W - gap * (cols.len() as f32 + 1.0)).max(150.0);
            let (row_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, MCP_ROW_H), Sense::hover());

            let mut x = row_rect.left();
            let name_rect = egui::Rect::from_min_size(egui::pos2(x, row_rect.top() + 3.0), egui::vec2(name_w, MCP_ROW_H - 3.0));
            let mut name_ui = ui.new_child(egui::UiBuilder::new().max_rect(name_rect).layout(Layout::top_down(Align::Min)));
            name_ui.set_clip_rect(name_rect.intersect(ui.clip_rect()));
            name_ui.spacing_mut().interact_size.y = 0.0;
            name_ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            name_ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(&row.name).size(14.5).color(TEXT)).truncate());
                if row.managed {
                    small_tag(ui, t("плагин", "plugin")).on_hover_text(t("Этим сервером управляет плагин или облачный аккаунт, здесь его не изменить", "Managed by a plugin or a cloud account; it can't be changed here"));
                }
            });
            name_ui.horizontal(|ui| {
                small_tag(ui, row.transport.kind());
                ui.add(egui::Label::new(RichText::new(row.transport.label()).size(11.5).color(FAINT)).truncate()).on_hover_text(row.transport.label());
            });
            x += name_w + gap;

            for p in cols {
                let cell_rect = egui::Rect::from_min_size(egui::pos2(x, row_rect.top()), egui::vec2(CELL_W, MCP_ROW_H));
                let mut cell_ui = ui.new_child(egui::UiBuilder::new().max_rect(cell_rect).layout(Layout::left_to_right(Align::Center)));
                cell_ui.spacing_mut().item_spacing.x = 5.0;
                if let Some(cell) = row.cell(*p) {
                    let pool_n = self.pool(*p).len();
                    match cell.status {
                        Some(st) => {
                            let (label, col, hint) = status_look(st);
                            let mut tip = format!("{}: {label} — {hint}", p.name());
                            if cell.have < cell.total && !row.managed {
                                tip.push_str(&format!("\n{}: {}", t("Нет у аккаунтов", "Missing in accounts"), cell.missing.iter().map(|a| a.label.clone()).collect::<Vec<_>>().join(", ")));
                            }
                            if !cell.detail.is_empty() {
                                tip.push_str(&format!("\n{}", cell.detail));
                            }
                            let chip_text = if cell.have < cell.total && !row.managed { format!("{label} {}/{}", cell.have, pool_n) } else { label.to_string() };
                            status_chip(&mut cell_ui, &chip_text, col).on_hover_text(tip);
                        }
                        None if cell.total == 0 => {
                            if self.settings.mcp.pending.is_empty() {
                                cell_ui.label(RichText::new("—").size(13.0).color(FAINT));
                            } else {
                                cell_ui.add(egui::Spinner::new().size(12.0).color(FAINT));
                            }
                        }
                        None => {
                            cell_ui.label(RichText::new("—").size(13.0).color(FAINT));
                        }
                    }
                }
                x += CELL_W + gap;
            }

            let act_rect = egui::Rect::from_min_size(egui::pos2(x, row_rect.top()), egui::vec2(ACT_W, MCP_ROW_H));
            let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(Layout::right_to_left(Align::Center)));
            if can_manage {
                let dots = icon_button(&mut act_ui, icon::DOTS, t("Управление сервером", "Manage server"), false);
                egui::Popup::menu(&dots).width(250.0).show(|ui| {
                    menu_width(ui, 250.0);
                    if can_sync {
                        if MenuItem::new(t("Добавить всем агентам", "Add to all agents")).icon(icon::COPY).enabled(!busy).show(ui).clicked() {
                            acts.push(RowAct::Ask(Confirm::Sync(row.name.clone())));
                            ui.close();
                        }
                        if !installed_providers.is_empty() {
                            menu_sep(ui);
                        }
                    }
                    for p in &installed_providers {
                        let label = format!("{} {}", t("Удалить из", "Remove from"), p.name());
                        if MenuItem::new(&label).logo(*p).danger().enabled(!busy).show(ui).clicked() {
                            acts.push(RowAct::Ask(Confirm::Remove(row.name.clone(), *p)));
                            ui.close();
                        }
                    }
                });
            }
            if can_sync {
                let names: Vec<&str> = cols.iter().copied().filter(|p| row.cell(*p).is_some_and(|c| !c.missing.is_empty())).map(|p| p.name()).collect();
                let b = act_ui.add_enabled(
                    !busy,
                    egui::Button::new(RichText::new(format!("{} {}", icon::SWAP, t("Всем", "Sync"))).size(12.0).color(TEXT2))
                        .fill(CARD_HI)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(7)
                        .min_size(egui::vec2(0.0, 26.0)),
                );
                let b = if !busy { hand(b) } else { b };
                if b.on_hover_text(format!("{} ({}: {})", t("Сделать доступным всем агентам", "Make available to all agents"), t("нет у", "missing in"), names.join(", "))).clicked() {
                    acts.push(RowAct::Ask(Confirm::Sync(row.name.clone())));
                }
            }

            // Вопрос или подтверждение прямо под строкой.
            match &confirm {
                Some(Confirm::Sync(n)) if *n == row.name => {
                    let (ops, skipped) = mcp::plan_sync(row);
                    ui.add_space(8.0);
                    inline_bar(ui, |ui| {
                        let per = group_by_provider(&ops);
                        if ops.is_empty() {
                            ui.label(RichText::new(t("Копировать некуда или нельзя", "Nothing can be copied")).color(TEXT2));
                        } else {
                            ui.label(RichText::new(format!("{} «{}» → {}?", t("Добавить", "Add"), row.name, per)).color(TEXT));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if soft_button(ui, t("Отмена", "Cancel")).clicked() {
                                acts.push(RowAct::Cancel);
                            }
                            if !ops.is_empty() && primary_button(ui, t("Добавить", "Add"), !busy).clicked() {
                                acts.push(RowAct::Sync(row.name.clone()));
                            }
                        });
                    });
                    for s in skipped {
                        ui.label(RichText::new(format!("{}  {} {s}", icon::WARN, t("Пропущено:", "Skipped:"))).size(11.5).color(WARN));
                    }
                    ui.label(RichText::new(t("Переменные окружения и заголовки копируются как есть и нигде не показываются.", "Environment variables and headers are copied as they are and are never shown.")).size(11.0).color(FAINT));
                }
                Some(Confirm::Remove(n, p)) if *n == row.name => {
                    let profiles = row.cell(*p).map(|c| c.present.len()).unwrap_or(0);
                    ui.add_space(8.0);
                    inline_bar(ui, |ui| {
                        ui.label(RichText::new(format!("{} «{}» {} {} ({} {})?", t("Удалить", "Remove"), row.name, t("у агента", "from"), p.name(), profiles, t("проф.", "profiles"))).color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if soft_button(ui, t("Отмена", "Cancel")).clicked() {
                                acts.push(RowAct::Cancel);
                            }
                            if danger_button(ui, t("Удалить", "Remove"), !busy).clicked() {
                                acts.push(RowAct::Remove(row.name.clone(), *p));
                            }
                        });
                    });
                }
                _ => {}
            }
        });
    }

    fn mcp_add_form(&mut self, ui: &mut Ui, cols: &[Provider], rows: &[Row]) {
        let busy = self.settings.mcp.busy;
        let open = self.settings.mcp.form_open;
        ui.horizontal(|ui| {
            let label = if open { format!("{}  {}", icon::DOWN, t("Добавить сервер всем агентам", "Add a server to all agents")) } else { format!("{}  {}", icon::PLUS, t("Добавить сервер всем агентам", "Add a server to all agents")) };
            if soft_button(ui, &label).clicked() {
                self.settings.mcp.form_open = !open;
                if self.settings.mcp.form_targets.is_empty() {
                    self.settings.mcp.form_targets = cols.iter().copied().filter(|p| p.command().is_some()).collect();
                }
            }
        });
        if !open {
            return;
        }
        ui.add_space(8.0);
        let mut submit = false;
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let f = &mut self.settings.mcp.form;
                field_label(ui, t("Название", "Name"));
                ui.add(egui::TextEdit::singleline(&mut f.name).hint_text("my-server").desired_width(f32::INFINITY));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if option_button(ui, t("Команда (stdio)", "Command (stdio)"), !f.is_url).clicked() {
                        f.is_url = false;
                    }
                    if option_button(ui, t("Адрес (HTTP)", "URL (HTTP)"), f.is_url).clicked() {
                        f.is_url = true;
                    }
                });
                ui.add_space(4.0);
                if f.is_url {
                    field_label(ui, t("Адрес сервера", "Server URL"));
                    ui.add(egui::TextEdit::singleline(&mut f.url).hint_text("https://example.com/mcp").desired_width(f32::INFINITY));
                    field_label(ui, t("Заголовки — по одному в строке: Имя: значение (необязательно)", "Headers, one per line: Name: value (optional)"));
                    ui.add(egui::TextEdit::multiline(&mut f.headers_text).desired_rows(2).desired_width(f32::INFINITY));
                } else {
                    field_label(ui, t("Команда с аргументами", "Command with arguments"));
                    ui.add(egui::TextEdit::singleline(&mut f.command_line).hint_text("npx -y @modelcontextprotocol/server-filesystem /path").desired_width(f32::INFINITY));
                    field_label(ui, t("Переменные окружения — по одной в строке: КЛЮЧ=значение (необязательно)", "Environment variables, one per line: KEY=value (optional)"));
                    ui.add(egui::TextEdit::multiline(&mut f.env_text).desired_rows(2).desired_width(f32::INFINITY));
                }
                ui.add_space(8.0);
                field_label(ui, t("Добавить агентам", "Add to"));
                ui.horizontal(|ui| {
                    for p in cols {
                        let installed = p.command().is_some();
                        let mut on = self.settings.mcp.form_targets.contains(p) && installed;
                        let r = ui.add_enabled(installed, egui::Checkbox::new(&mut on, p.name()));
                        let r = if installed { hand(r) } else { r };
                        if r.changed() {
                            if on {
                                self.settings.mcp.form_targets.push(*p);
                            } else {
                                self.settings.mcp.form_targets.retain(|x| x != p);
                            }
                        }
                    }
                });
                if let Some(e) = &self.settings.mcp.form_err {
                    ui.add_space(4.0);
                    ui.label(RichText::new(e).size(12.5).color(BAD));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, t("Добавить", "Add"), !busy).clicked() {
                        submit = true;
                    }
                    ui.label(RichText::new(t("Секреты уходят прямо в конфиги агентов и нигде не показываются.", "Secrets go straight into the agents' configs and are never shown.")).size(11.5).color(FAINT));
                });
            });
        });
        if submit {
            self.submit_new_server(cols, rows);
        }
    }

    fn submit_new_server(&mut self, cols: &[Provider], rows: &[Row]) {
        let spec = match self.settings.mcp.form.to_spec() {
            Ok(s) => s,
            Err(e) => {
                self.settings.mcp.form_err = Some(e);
                return;
            }
        };
        let name = self.settings.mcp.form.name.trim().to_string();
        let before = self.cfg.mcp_excluded.len();
        self.cfg.mcp_excluded.retain(|(n, p)| !(n == &name && self.settings.mcp.form_targets.contains(p)));
        if self.cfg.mcp_excluded.len() != before {
            self.save_cfg();
        }
        let targets: Vec<Account> = cols
            .iter()
            .filter(|p| self.settings.mcp.form_targets.contains(p) && p.command().is_some())
            .flat_map(|p| self.pool(*p))
            // Профили, где такой сервер уже есть, не трогаем.
            .filter(|a| !rows.iter().any(|r| r.name == name && r.cells.iter().any(|(_, c)| c.present.iter().any(|x| x.id == a.id))))
            .collect();
        if targets.is_empty() {
            self.settings.mcp.form_err = Some(t("Некуда добавлять: выбери агента, у которого такого сервера ещё нет", "Nowhere to add: pick an agent that does not have this server yet").into());
            return;
        }
        let (ops, skipped) = mcp::plan_add(&name, &spec, &targets);
        self.settings.mcp.form_err = if ops.is_empty() { Some(skipped.join("; ")) } else { None };
        if ops.is_empty() {
            return;
        }
        if !skipped.is_empty() {
            self.toast(format!("{} {}", t("Пропущено:", "Skipped:"), skipped.join("; ")));
        }
        self.settings.mcp.form = NewServer::default();
        self.settings.mcp.form_open = false;
        self.run_ops(ops);
    }

    // ---------- лимиты ----------

    fn limits_section(&mut self, ui: &mut Ui) {
        let mut refresh = false;
        page_title(ui, t("Лимиты", "Limits"), t("Общие лимиты каждого агента по всем его аккаунтам.", "Shared limits of each agent across all its accounts."), |ui| {
            if soft_button(ui, &format!("{}  {}", icon::REFRESH, t("Обновить", "Refresh"))).clicked() {
                refresh = true;
            }
        });
        if refresh {
            for a in self.cfg.accounts.clone() {
                self.probe(&a.id);
            }
        }
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
                let mut on = self.cfg.show_limits;
                if switch_row(ui, icon::GAUGE, t("Панель лимитов справа", "Limits panel on the right"), t("В узком окне она скрывается сама.", "It hides itself in a narrow window."), &mut on).changed() {
                    self.cfg.show_limits = on;
                    self.save_cfg();
                }
            });
        });
        ui.add_space(16.0);
        self.limits_content(ui);
    }

    // ---------- плагины ----------

    fn plugins_section(&mut self, ui: &mut Ui) {
        let loading = !self.settings.plugins.pending.is_empty();
        let mut refresh = false;
        page_title(ui, t("Плагины и расширения", "Plugins & extensions"), t("Плагины и навыки каждого агента. Включать и выключать можно там, где у CLI есть такая команда.", "Plugins and skills of each agent. They can be toggled where the CLI has a command for it."), |ui| {
            if loading || self.settings.plugins.busy {
                ui.add(egui::Spinner::new().size(14.0).color(ACCENT));
            }
            if soft_button_enabled(ui, &format!("{}  {}", icon::REFRESH, t("Обновить", "Refresh")), !loading).clicked() {
                refresh = true;
            }
        });
        if refresh {
            self.plugins_refresh();
        }
        if let Some(e) = self.settings.plugins.error.clone() {
            ui.label(RichText::new(format!("{}  {e}", icon::WARN)).size(12.5).color(BAD));
            ui.add_space(6.0);
        }
        let mut toggles: Vec<(Account, String, bool)> = vec![];
        for p in Provider::ALL {
            let pool = self.pool(p);
            if pool.is_empty() {
                continue;
            }
            card(ui, |ui| {
                Frame::NONE.inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        theme::provider_badge(ui, p, 22.0);
                        ui.label(RichText::new(p.name()).size(15.5).color(TEXT));
                        ui.label(RichText::new(p.cli()).size(12.0).color(FAINT));
                    });
                    if p == Provider::Codex {
                        ui.label(RichText::new(t("В Codex CLI нет команды включения и выключения плагинов: только установка и удаление.", "Codex CLI has no command to enable or disable plugins, only install and remove.")).size(11.5).color(FAINT));
                    }
                    for a in &pool {
                        let res = self.settings.plugins.results.iter().find(|(x, _)| x.id == a.id).map(|(_, r)| r.clone());
                        if pool.len() > 1 {
                            ui.add_space(6.0);
                            ui.label(RichText::new(&a.label).size(12.0).color(TEXT2));
                        }
                        ui.add_space(4.0);
                        match res {
                            None => {
                                ui.horizontal(|ui| {
                                    ui.add(egui::Spinner::new().size(12.0).color(FAINT));
                                    ui.label(RichText::new(t("загружаю…", "loading…")).size(12.0).color(FAINT));
                                });
                            }
                            Some(Err(e)) => {
                                ui.label(RichText::new(format!("{}: {e}", t("нет данных", "no data"))).size(12.5).color(FAINT));
                            }
                            Some(Ok(set)) => plugin_set_ui(ui, p, a, &set, self.settings.plugins.busy, &mut toggles),
                        }
                    }
                });
            });
            ui.add_space(10.0);
        }
        if let Some((acc, id, enable)) = toggles.into_iter().next() {
            self.settings.plugins.busy = true;
            let (tx, ctx) = (self.settings.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                let r = mcp::toggle_plugin(&acc, &id, enable);
                let _ = tx.send(Msg::PluginToggled(r));
                ctx.request_repaint();
            });
        }
    }

    // ---------- удалённый доступ и уведомления ----------

    fn remote_section(&mut self, ui: &mut Ui) {
        page_title(
            ui,
            t("Телефон и уведомления", "Remote & notifications"),
            t("Уведомления на Linux-десктоп, встроенный сервер для iPhone (Tailscale / Wi-Fi) и прямые push-уведомления Apple APNs.", "Linux desktop notifications, built-in server for iPhone (Tailscale / Wi-Fi), and direct Apple APNs pushes."),
            |_| {},
        );

        // 1. Десктоп-уведомления Linux
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}  {}", icon::BELL, t("Уведомления на ПК (Linux)", "Desktop notifications (Linux)"))).size(15.0).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if soft_button(ui, t("Тест", "Test")).clicked() {
                            self.notifier.send_desktop_test();
                        }
                    });
                });
                ui.add_space(6.0);
                let mut desk = self.cfg.notify.desktop_enabled;
                if switch_row(ui, "", t("Показывать системные уведомления", "Show system notifications"), t("Когда окно не в фокусе и агент закончил ответ, просит разрешение, задал вопрос или возникла ошибка.", "When the window is unfocused and an agent finishes a reply, asks permission, asks a question, or hits an error."), &mut desk).changed() {
                    self.cfg.notify.desktop_enabled = desk;
                    self.save_cfg();
                }
            });
        });

        ui.add_space(12.0);

        // 2. Встроенный сервер для iPhone
        if self.settings.remote.port_text.is_empty() {
            self.settings.remote.port_text = self.cfg.remote.port.to_string();
        }
        let (_, hosts) = self.detected_remote_hosts();
        let base_url = self.remote_base_url();

        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}  {}", icon::MOBILE, t("Удалённый доступ для iPhone", "iPhone Remote Control"))).size(15.0).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (dot, status) = match (&self.remote, &self.remote_err) {
                            (Some(srv), _) => (OK, format!("{} {}", t("Слушает", "Listening on"), srv.local_addr())),
                            (None, Some(e)) => (BAD, format!("{}: {e}", t("Ошибка", "Error"))),
                            (None, None) => (FAINT, t("Выключен", "Off").into()),
                        };
                        ui.label(RichText::new(status).size(12.0).color(dot));
                        let (dr, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 4.0, dot);
                    });
                });
                ui.add_space(6.0);
                let mut enabled = self.cfg.remote.enabled;
                if switch_row(
                    ui,
                    "",
                    t("Включить сервер удалённого доступа", "Enable Remote Control server"),
                    t("Доступ с iPhone из любой сети через встроенный туннель (без VPN и доп. приложений). Подключение по QR-коду.", "Access from iPhone from any network via built-in tunnel (no VPN or extra apps). Pair via QR code."),
                    &mut enabled,
                )
                .changed()
                {
                    self.cfg.remote.enabled = enabled;
                    self.save_cfg();
                    if enabled {
                        self.start_remote();
                    } else {
                        self.stop_remote();
                    }
                }
                ui.add_space(6.0);
                let mut tunnel_on = self.cfg.remote.tunnel;
                if switch_row(
                    ui,
                    "",
                    t("Встроенный интернет-туннель", "Built-in internet tunnel"),
                    t("Автоматически поднимается при запуске my-agents и выключается при закрытии. Работает с мобильного интернета.", "Starts automatically when my-agents launches and closes on exit. Works over cellular."),
                    &mut tunnel_on,
                )
                .changed()
                {
                    self.cfg.remote.tunnel = tunnel_on;
                    self.save_cfg();
                    if self.cfg.remote.enabled {
                        self.start_remote();
                    }
                }
                if let Some(srv) = self.remote.as_ref() {
                    let tstatus = srv.tunnel_status();
                    if tstatus != crate::remote::tunnel::TunnelStatus::Off {
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let (col, text) = match tstatus {
                                crate::remote::tunnel::TunnelStatus::Downloading => (WARN, t("Загрузка встроенного туннеля...", "Downloading built-in tunnel...").into()),
                                crate::remote::tunnel::TunnelStatus::Starting => (WARN, t("Подключение встроенного туннеля...", "Connecting built-in tunnel...").into()),
                                crate::remote::tunnel::TunnelStatus::Ready(ref u) => (OK, format!("{} {u}", t("Туннель активен:", "Tunnel active:"))),
                                crate::remote::tunnel::TunnelStatus::Error(ref e) => (BAD, format!("{} {e}", t("Ошибка туннеля:", "Tunnel error:"))),
                                crate::remote::tunnel::TunnelStatus::Off => (FAINT, String::new()),
                            };
                            let (dr, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), Sense::hover());
                            ui.painter().circle_filled(dr.center(), 3.5, col);
                            ui.label(RichText::new(text).size(12.0).color(col));
                        });
                    }
                }
                ui.add_space(8.0);
                let mut need_restart = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t("Порт:", "Port:")).size(13.0).color(TEXT2));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.settings.remote.port_text).desired_width(72.0));
                    if r.lost_focus() {
                        if let Ok(p) = self.settings.remote.port_text.trim().parse::<u16>() {
                            if p >= 1024 && p != self.cfg.remote.port {
                                self.cfg.remote.port = p;
                                self.save_cfg();
                                need_restart = true;
                            }
                        } else {
                            self.settings.remote.port_text = self.cfg.remote.port.to_string();
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(t("Адрес для QR:", "QR address:")).size(13.0).color(TEXT2));
                    let placeholder = format!("{} ({base_url})", t("Авто", "Auto"));
                    if ui.add(egui::TextEdit::singleline(&mut self.cfg.remote.public_url).hint_text(placeholder).desired_width(260.0)).lost_focus() {
                        self.save_cfg();
                    }
                });
                if !hosts.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(t("Найденные адреса:", "Detected addresses:")).size(11.5).color(FAINT));
                        for (label, ip) in &hosts {
                            let url = format!("http://{ip}:{}", self.cfg.remote.port);
                            let active = self.cfg.remote.public_url.trim() == url;
                            if option_button(ui, &format!("{label}: {ip}"), active).clicked() {
                                self.cfg.remote.public_url = if active { String::new() } else { url };
                                self.save_cfg();
                            }
                        }
                    });
                }
                if need_restart && self.cfg.remote.enabled {
                    self.start_remote();
                }

                // QR-привязка устройства
                if self.remote.is_some() {
                    ui.add(egui::Separator::default().spacing(14.0));
                    let active_pair = self.remote.as_ref().and_then(|s| s.active_pairing());
                    match active_pair {
                        Some(sess) => {
                            let uri = crate::remote::pairing_uri(&base_url, &sess.code);
                            let secs = (sess.expires_at - chrono::Utc::now()).num_seconds().max(0);
                            ui.horizontal_top(|ui| {
                                if let Some(qr) = crate::remote::qr::encode(uri.as_bytes()) {
                                    paint_qr(ui, &qr, 184.0);
                                }
                                ui.add_space(12.0);
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(t("Отсканируй в приложении My Agents на iPhone", "Scan in the My Agents iPhone app")).size(14.0).color(TEXT));
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(format!("{}: {base_url}", t("Адрес", "Address"))).monospace().size(12.5).color(TEXT2));
                                    ui.label(RichText::new(format!("{}: {}", t("Одноразовый код", "One-time code"), sess.code)).monospace().size(13.5).color(ACCENT));
                                    ui.label(RichText::new(format!("{} {}:{:02}", t("Код действует ещё", "Expires in"), secs / 60, secs % 60)).size(11.5).color(FAINT));
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if soft_button(ui, &format!("{}  {}", icon::COPY, t("Копировать код", "Copy code"))).clicked() {
                                            ui.ctx().copy_text(sess.code.clone());
                                            self.toast(t("Код скопирован", "Code copied"));
                                        }
                                        if soft_button(ui, t("Обновить", "Refresh")).clicked() {
                                            if let Some(srv) = self.remote.as_ref() {
                                                srv.start_pairing();
                                            }
                                        }
                                        if soft_button(ui, t("Отмена", "Cancel")).clicked() {
                                            if let Some(srv) = self.remote.as_ref() {
                                                srv.clear_pairing();
                                            }
                                        }
                                    });
                                });
                            });
                        }
                        None => {
                            ui.horizontal(|ui| {
                                if primary_button(ui, &format!("{}  {}", icon::QRCODE, t("Подключить устройство (QR-код)", "Pair device (QR code)")), true).clicked() {
                                    if let Some(srv) = self.remote.as_ref() {
                                        srv.start_pairing();
                                    }
                                }
                                ui.label(RichText::new(t("Одноразовый код привязки действует 3 минуты", "One-time pairing code is valid for 3 minutes")).size(12.0).color(FAINT));
                            });
                        }
                    }
                }

                // Привязанные устройства
                ui.add(egui::Separator::default().spacing(14.0));
                let online = self.remote.as_ref().map(|s| s.online_devices()).unwrap_or_default();
                let mut revoke_id: Option<String> = None;
                let mut revoke_all = false;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} ({})", t("Подключённые устройства", "Paired devices"), self.cfg.remote.devices.len())).size(13.5).color(TEXT2));
                    if self.cfg.remote.devices.len() > 1 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if soft_button(ui, t("Отключить все", "Revoke all")).clicked() {
                                revoke_all = true;
                            }
                        });
                    }
                });
                if self.cfg.remote.devices.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(t("Пока нет привязанных устройств.", "No paired devices yet.")).size(12.0).color(FAINT));
                } else {
                    ui.add_space(6.0);
                    for d in &self.cfg.remote.devices {
                        let is_on = online.contains(&d.id);
                        Frame::NONE.fill(CARD_HI).corner_radius(9).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let (dr, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                                ui.painter().circle_filled(dr.center(), 4.0, if is_on { OK } else { FAINT });
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    let mut meta = format!("{} · {}", if is_on { t("онлайн", "online") } else { t("офлайн", "offline") }, crate::store::fmt_time(&d.paired_at));
                                    if d.apns_token.is_some() {
                                        meta.push_str(" · APNs ✓");
                                    }
                                    ui.label(RichText::new(&d.name).size(13.5).color(TEXT));
                                    ui.label(RichText::new(meta).size(11.5).color(FAINT));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if soft_button(ui, t("Отключить", "Revoke")).clicked() {
                                        revoke_id = Some(d.id.clone());
                                    }
                                });
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
                if revoke_all {
                    self.revoke_all_remote_devices();
                } else if let Some(id) = revoke_id {
                    self.revoke_remote_device(&id);
                }
            });
        });

        ui.add_space(12.0);

        // 3. Apple APNs прямые пуши на iPhone
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("{}  {}", icon::BOLT, t("Push-уведомления на iPhone (Apple APNs)", "iPhone Push Notifications (Apple APNs)"))).size(15.0).color(TEXT));
                ui.label(RichText::new(t("ПК отправляет пуши напрямую в Apple APNs с помощью ключа .p8 из Apple Developer Portal — внешний сервер не нужен.", "Your PC pushes directly to Apple APNs using a .p8 Auth Key from Apple Developer Portal — no external server needed.")).size(12.0).color(FAINT));
                ui.add_space(6.0);
                let mut changed = false;
                let mut apns_on = self.cfg.remote.apns.enabled;
                if switch_row(ui, "", t("Включить Apple APNs", "Enable Apple APNs"), t("Присылать пуши на заблокированный iPhone при ответах и запросах разрешений.", "Deliver push notifications to your locked iPhone on replies and approvals."), &mut apns_on).changed() {
                    self.cfg.remote.apns.enabled = apns_on;
                    changed = true;
                }
                ui.add_space(6.0);
                let field_row = |ui: &mut Ui, label: &str, val: &mut String, hint: &str| -> bool {
                    let mut c = false;
                    ui.horizontal(|ui| {
                        ui.add_sized([120.0, 24.0], egui::Label::new(RichText::new(label).size(12.5).color(TEXT2)));
                        if ui.add(egui::TextEdit::singleline(val).hint_text(hint).desired_width(f32::INFINITY)).lost_focus() {
                            c = true;
                        }
                    });
                    c
                };
                if field_row(ui, t("Файл ключа (.p8):", "Key file (.p8):"), &mut self.cfg.remote.apns.key_path, "/path/to/AuthKey_XXXXXXXXXX.p8") {
                    changed = true;
                }
                if field_row(ui, "Key ID:", &mut self.cfg.remote.apns.key_id, "10 символов (например AB12CD34EF)") {
                    changed = true;
                }
                if field_row(ui, "Team ID:", &mut self.cfg.remote.apns.team_id, "10 символов из Apple Developer") {
                    changed = true;
                }
                if field_row(ui, "Bundle ID:", &mut self.cfg.remote.apns.bundle_id, "com.myagents.ios") {
                    changed = true;
                }
                let mut sb = self.cfg.remote.apns.sandbox;
                if widgets::checkbox(ui, &mut sb, RichText::new(t("Режим Sandbox (для отладочных сборок из Xcode)", "Sandbox mode (for Xcode debug builds)")).size(12.5).color(TEXT2)).changed() {
                    self.cfg.remote.apns.sandbox = sb;
                    changed = true;
                }
                if changed {
                    self.save_cfg();
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let testing = self.settings.remote.apns_testing;
                    if soft_button_enabled(ui, t("Отправить тестовый пуш на iPhone", "Send test push to iPhone"), !testing && self.cfg.remote.apns.enabled).clicked() {
                        self.settings.remote.apns_testing = true;
                        self.settings.remote.apns_result = None;
                        let rcfg = self.cfg.remote.clone();
                        let tx = self.settings.tx.clone();
                        let ctx = self.ctx.clone();
                        std::thread::spawn(move || {
                            let n = crate::notify::Notifier::new();
                            let res = n.test_apns(&rcfg);
                            let _ = tx.send(Msg::ApnsTest(res));
                            ctx.request_repaint();
                        });
                    }
                    if testing {
                        ui.add(egui::Spinner::new().size(13.0).color(ACCENT));
                    } else if let Some(res) = &self.settings.remote.apns_result {
                        match res {
                            Ok(n) => {
                                ui.label(RichText::new(format!("{}  {} ({n})", icon::CHECK, t("Отправлено", "Sent"))).size(12.5).color(OK));
                            }
                            Err(e) => {
                                ui.label(RichText::new(format!("{}  {e}", icon::WARN)).size(12.0).color(BAD));
                            }
                        }
                    }
                });
            });
        });
    }

    // ---------- язык ----------

    fn language_section(&mut self, ui: &mut Ui) {
        page_title(ui, t("Язык", "Language"), t("Язык интерфейса и язык, на котором отвечают агенты.", "Interface language and the language agents reply in."), |_| {});
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(t("Язык интерфейса", "Interface language")).size(14.5).color(TEXT));
                ui.add_space(6.0);
                let cur = i18n::lang();
                ui.horizontal(|ui| {
                    for (l, name) in [(Lang::Ru, "Русский"), (Lang::En, "English")] {
                        if option_button(ui, name, cur == l).clicked() && cur != l {
                            i18n::set_lang(l);
                            self.cfg.language = l.code().into();
                            self.save_cfg();
                        }
                    }
                });
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(t("Язык ответов агентов", "Agents' reply language")).size(14.5).color(TEXT));
                ui.label(RichText::new(t("Добавляется к системным инструкциям Claude, GPT и Gemini. Применяется со следующего сообщения: агент перезапустится с тем же разговором.", "Appended to the system instructions of Claude, GPT and Gemini. Applies from the next message: the agent restarts and keeps the same conversation.")).size(12.0).color(FAINT));
                ui.add_space(6.0);
                let cur = self.cfg.reply_language.clone();
                ui.horizontal(|ui| {
                    for (code, name) in [("", t("Не указывать", "Don't specify")), ("ru", "Русский"), ("en", "English")] {
                        if option_button(ui, name, cur == code).clicked() && cur != code {
                            self.cfg.reply_language = code.into();
                            i18n::set_reply_lang(code);
                            self.save_cfg();
                            // Уже запущенные агенты перезапустятся с новой инструкцией.
                            for l in self.live.values_mut() {
                                l.restart_needed = true;
                            }
                        }
                    }
                });
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
                let mut on = self.cfg.prompt_suggestions;
                if switch_row(
                    ui,
                    icon::BOLT,
                    t("Подсказки следующего сообщения", "Next message suggestions"),
                    t("После ответа агента в поле ввода появляется серый вариант вашего ответа: Tab или → вставляет его. Если агент задал вопрос, под ним — кнопки с ответами. Для подсказки каждый раз делается короткий запрос к быстрой модели.", "After a reply, a grey suggestion of your next message appears in the input: Tab or → accepts it. If the agent asked a question, answer buttons appear under it. Each suggestion costs one short request to a fast model."),
                    &mut on,
                )
                .changed()
                {
                    self.cfg.prompt_suggestions = on;
                    if !on {
                        self.suggest = None;
                    }
                    self.save_cfg();
                }
            });
        });
    }

    // ---------- аккаунты ----------

    fn accounts_section(&mut self, ui: &mut Ui) {
        let mut add_for: Option<Provider> = None;
        page_title(ui, t("Аккаунты", "Accounts"), t("Аккаунты одного агента работают как общий пул. Переименовывать и менять порядок можно в списке слева.", "Accounts of one agent work as a shared pool. Rename and reorder them in the sidebar."), |ui| {
            let btn = primary_button(ui, &format!("{}  {}", icon::PLUS, t("Добавить аккаунт", "Add account")), true);
            egui::Popup::menu(&btn).width(260.0).show(|ui| {
                menu_width(ui, 260.0);
                for p in Provider::ALL {
                    let installed = p.command().is_some();
                    let label = if installed { format!("{}  ·  {}", p.name(), p.cli()) } else { format!("{} — {} {}", p.name(), p.cli(), t("не установлен", "is not installed")) };
                    if MenuItem::new(&label).logo(p).enabled(installed).show(ui).clicked() {
                        add_for = Some(p);
                        ui.close();
                    }
                }
            });
        });
        if let Some(p) = add_for {
            self.add_account(p);
        }
        for p in Provider::ALL {
            let pool = self.pool(p);
            if pool.is_empty() {
                continue;
            }
            card(ui, |ui| {
                Frame::NONE.inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        theme::provider_badge(ui, p, 22.0);
                        ui.label(RichText::new(p.name()).size(15.0).color(TEXT));
                        if p.command().is_none() {
                            ui.label(RichText::new(format!("{} {}", p.cli(), t("не установлен", "is not installed"))).size(12.0).color(BAD));
                        }
                    });
                    for a in &pool {
                        ui.add(egui::Separator::default().spacing(8.0));
                        let st = self.accounts.get(&a.id);
                        let logged = st.and_then(|s| s.status.logged_in);
                        let probing = st.is_some_and(|s| s.probing);
                        let who = st.and_then(|s| s.status.who.clone());
                        let plan = st.and_then(|s| s.status.plan.clone()).map(|p| super::sidebar::pretty_plan(&p));
                        let (dot, text) = match logged {
                            Some(true) => (OK, who.unwrap_or_else(|| t("вход выполнен", "signed in").into())),
                            Some(false) => (BAD, t("вход не выполнен", "not signed in").into()),
                            None if probing => (FAINT, t("проверяю…", "checking…").into()),
                            None => (FAINT, t("нет данных", "no data").into()),
                        };
                        let mut login = false;
                        let mut refresh = false;
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, dot);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(RichText::new(&a.label).color(TEXT));
                                ui.label(RichText::new(text).size(12.0).color(FAINT));
                            });
                            if let Some(pl) = plan {
                                Frame::NONE.fill(p.color().gamma_multiply(0.22)).corner_radius(5).inner_margin(Margin::symmetric(6, 1)).show(ui, |ui| {
                                    ui.label(RichText::new(pl).size(11.0).color(TEXT));
                                });
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                login = soft_button(ui, &format!("{}  {}", icon::SIGNIN, if logged == Some(true) { t("Войти заново", "Sign in again") } else { t("Войти", "Sign in") })).clicked();
                                refresh = icon_button(ui, icon::REFRESH, t("Обновить данные", "Refresh"), false).clicked();
                            });
                        });
                        if login {
                            self.start_login(&a.id);
                        }
                        if refresh {
                            self.probe(&a.id);
                        }
                    }
                });
            });
            ui.add_space(10.0);
        }
    }

    // ---------- о приложении ----------

    fn about_section(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            theme::app_logo(ui, 36.0);
            ui.add_space(4.0);
            ui.label(RichText::new("My Agents").size(24.0).color(TEXT));
        });
        ui.add_space(2.0);
        ui.label(RichText::new(t("Чат-оболочка над официальными CLI: Claude Code, Codex, Antigravity.", "A chat shell over the official CLIs: Claude Code, Codex, Antigravity.")).size(13.0).color(TEXT2));
        ui.add_space(14.0);
        let cfg_file = crate::config::config_file();
        let data = crate::config::data_dir();
        let items: Vec<(String, std::path::PathBuf, bool)> = vec![
            (t("Файл настроек", "Settings file").to_string(), cfg_file.clone(), true),
            (t("Папка данных (профили аккаунтов, кэши)", "Data folder (account profiles, caches)").to_string(), data.clone(), false),
            (t("Папка чатов «Без папки»", "“No folder” chats").to_string(), crate::app::scratch_root(), false),
        ];
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                kv(ui, t("Версия", "Version"), env!("CARGO_PKG_VERSION"));
                for (label, path, is_file) in &items {
                    ui.add(egui::Separator::default().spacing(8.0));
                    ui.horizontal(|ui| {
                        let left_w = (ui.available_width() - 110.0).max(160.0);
                        ui.allocate_ui_with_layout(egui::vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                            ui.set_width(left_w);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(label).color(TEXT));
                            ui.add(egui::Label::new(RichText::new(path.display().to_string()).size(12.0).color(FAINT)).truncate());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if soft_button(ui, &format!("{}  {}", icon::FOLDER_OPEN, t("Открыть", "Open"))).clicked() {
                                // Файл не открываем редактором: показываем его папку.
                                let target = if *is_file { path.parent().map(|p| p.to_path_buf()).unwrap_or(path.clone()) } else { path.clone() };
                                let _ = std::fs::create_dir_all(&target);
                                crate::proto::proc::open_url(&target.to_string_lossy());
                            }
                        });
                    });
                }
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(t("Официальные CLI", "Official CLIs")).size(14.5).color(TEXT));
                for p in Provider::ALL {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        theme::provider_badge(ui, p, 18.0);
                        ui.label(RichText::new(p.cli()).color(TEXT2));
                        match p.command() {
                            Some(c) => ui.add(egui::Label::new(RichText::new(c.display().to_string()).size(12.0).color(FAINT)).truncate()),
                            None => ui.label(RichText::new(t("не установлен", "not installed")).size(12.0).color(BAD)),
                        };
                    });
                }
            });
        });
    }
}

// ---------- мелкие части интерфейса ----------

/// Колонка контента посередине, не шире 900 пикселей.
fn centered(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    let w = ui.available_width().min(900.0);
    let pad = ((ui.available_width() - w) / 2.0).max(0.0);
    ui.horizontal_top(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(w);
            f(ui);
        });
    });
}

fn page_title(ui: &mut Ui, title: &str, sub: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(24.0).color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), right);
    });
    ui.add_space(2.0);
    ui.label(RichText::new(sub).size(13.0).color(TEXT2));
    ui.add_space(14.0);
}

fn card(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    Frame::NONE.fill(CARD).stroke(Stroke::new(1.0, BORDER)).corner_radius(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        f(ui);
    });
}

fn inline_bar(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    Frame::NONE.fill(CARD_HI).corner_radius(9).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| f(ui));
    });
}

fn field_label(ui: &mut Ui, s: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(s).size(12.0).color(TEXT2));
}

fn kv(ui: &mut Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).color(TEXT2));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(v).color(TEXT)));
    });
}

fn small_tag(ui: &mut Ui, s: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(s.to_string(), egui::FontId::proportional(10.5), TEXT2);
    let w = g.size().x + 10.0;
    let h = 16.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, 4, Color32::from_white_alpha(18));
    ui.painter().rect_stroke(rect, 4, Stroke::new(1.0, Color32::from_white_alpha(26)), egui::StrokeKind::Inside);
    ui.painter().galley(egui::pos2(rect.left() + 5.0, rect.center().y - g.size().y / 2.0), g, TEXT2);
    resp
}

fn status_chip(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), color);
    let pad_x = 9.0;
    let dot_d = 6.0;
    let gap = 5.0;
    let w = pad_x + dot_d + gap + galley.size().x + pad_x;
    let h = 23.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::hover());
    ui.painter().rect_filled(rect, 11, color.gamma_multiply(0.16));
    ui.painter().rect_stroke(rect, 11, Stroke::new(1.0, color.gamma_multiply(0.4)), egui::StrokeKind::Inside);
    let cy = rect.center().y;
    ui.painter().circle_filled(egui::pos2(rect.left() + pad_x + dot_d / 2.0, cy), dot_d / 2.0, color);
    ui.painter().galley(egui::pos2(rect.left() + pad_x + dot_d + gap, cy - galley.size().y / 2.0), galley, color);
    resp
}

/// Подпись, цвет и подсказка статуса.
fn status_look(s: Status) -> (&'static str, Color32, &'static str) {
    match s {
        Status::Ok => (t("Работает", "Works"), OK, t("Сервер ответил на проверку", "The server answered the health check")),
        Status::Enabled => (t("Включён", "Enabled"), Color32::from_rgb(0x8f, 0xb8, 0x9c), t("Включён в настройках. Этот CLI не проверяет, отвечает ли сервер", "Enabled in the config. This CLI does not check whether the server answers")),
        Status::Failed => (t("Ошибка", "Error"), BAD, t("Не удалось подключиться", "Could not connect")),
        Status::NeedsAuth => (t("Нужен вход", "Sign-in needed"), WARN, t("Серверу нужна авторизация: войди через CLI агента", "The server needs authorization: sign in through the agent's CLI")),
        Status::NotChecked => (t("Не проверен", "Not checked"), FAINT, t("CLI пока не проверял сервер (например, папка не доверена)", "The CLI has not checked this server (for example the folder is not trusted)")),
        Status::Disabled => (t("Выключен", "Disabled"), FAINT, t("Выключен в настройках агента", "Turned off in the agent's config")),
    }
}

/// «GPT (1), Gemini (2)» — куда будет добавлен сервер.
fn group_by_provider(ops: &[Op]) -> String {
    let mut parts: Vec<(Provider, usize)> = vec![];
    for o in ops {
        match parts.iter_mut().find(|(p, _)| *p == o.account.provider) {
            Some((_, n)) => *n += 1,
            None => parts.push((o.account.provider, 1)),
        }
    }
    parts.iter().map(|(p, n)| if *n > 1 { format!("{} ({n})", p.name()) } else { p.name().to_string() }).collect::<Vec<_>>().join(", ")
}

fn paint_qr(ui: &mut Ui, qr: &crate::remote::qr::QrCode, size_px: f32) {
    let quiet = 4usize;
    let total = qr.size + quiet * 2;
    let cell = (size_px / total as f32).floor().max(2.0);
    let side = cell * total as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 10, Color32::WHITE);
    let dark = Color32::from_rgb(0x14, 0x14, 0x14);
    for y in 0..qr.size {
        for x in 0..qr.size {
            if qr.get(x, y) {
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + (x + quiet) as f32 * cell, rect.top() + (y + quiet) as f32 * cell),
                    egui::vec2(cell, cell),
                );
                p.rect_filled(r, 0, dark);
            }
        }
    }
}

/// Крупная кнопка-вариант: выбранная подсвечена.
fn option_button(ui: &mut Ui, text: &str, selected: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(text).size(14.0).color(if selected { ON_ACCENT } else { TEXT })).fill(if selected { ACCENT } else { CARD_HI }).corner_radius(9).min_size(egui::vec2(110.0, 32.0));
    hand(ui.add(b))
}

fn plugin_set_ui(ui: &mut Ui, p: Provider, acc: &Account, set: &PluginSet, busy: bool, toggles: &mut Vec<(Account, String, bool)>) {
    let can_toggle = mcp::plugin_toggle_args(p, "x", true).is_some();
    let (own, builtin): (Vec<_>, Vec<_>) = set.plugins.iter().partition(|x| !x.builtin);
    if own.is_empty() {
        ui.label(RichText::new(t("Плагины не установлены", "No plugins installed")).size(12.5).color(FAINT));
    }
    let mut draw = |ui: &mut Ui, pl: &mcp::Plugin| {
        ui.horizontal(|ui| {
            let left_w = (ui.available_width() - 104.0).max(120.0);
            ui.allocate_ui_with_layout(egui::vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(left_w);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&pl.name).size(13.5).color(if pl.enabled { TEXT } else { TEXT2 }));
                    if !pl.version.is_empty() {
                        ui.label(RichText::new(&pl.version).size(11.0).color(FAINT));
                    }
                });
                if !pl.note.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&pl.note).size(11.5).color(FAINT)).truncate());
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if can_toggle {
                    let mut on = pl.enabled;
                    let r = ui.add_enabled_ui(!busy, |ui| toggle_switch(ui, &mut on)).inner;
                    if r.changed() {
                        toggles.push((acc.clone(), pl.id.clone(), on));
                    }
                } else {
                    status_chip(ui, if pl.enabled { t("Включён", "Enabled") } else { t("Выключен", "Disabled") }, if pl.enabled { OK } else { FAINT });
                }
            });
        });
    };
    for pl in &own {
        draw(ui, pl);
    }
    if !builtin.is_empty() {
        ui.add_space(4.0);
        let ch = egui::CollapsingHeader::new(RichText::new(format!("{} ({})", t("Встроенные", "Built-in"), builtin.len())).size(12.0).color(TEXT2)).id_salt(("builtin", &acc.id)).show(ui, |ui| {
            ui.add_space(2.0);
            for pl in &builtin {
                draw(ui, pl);
            }
        });
        hand(ch.header_response);
    }
    ui.add_space(6.0);
    match &set.skills {
        None => {
            ui.label(RichText::new(format!("{}: {}", t("Навыки", "Skills"), t("нет данных", "no data"))).size(12.0).color(FAINT));
        }
        Some(v) if v.is_empty() => {
            ui.label(RichText::new(format!("{}: {}", t("Навыки", "Skills"), t("нет", "none"))).size(12.0).color(FAINT));
        }
        Some(v) => {
            let ch = egui::CollapsingHeader::new(RichText::new(format!("{}: {}", t("Навыки", "Skills"), v.len())).size(12.5).color(TEXT2)).id_salt(("skills", &acc.id)).show(ui, |ui| {
                ui.add_space(4.0);
                // Группируем по префиксу «плагин:навык», чтобы было сразу понятно, откуда взялся каждый навык.
                let mut groups: Vec<(String, Vec<(String, Option<String>)>)> = vec![];
                for s in v {
                    let (grp, short, tip) = match s.split_once(':') {
                        Some((g, rest)) => (g.to_string(), rest.to_string(), Some(s.clone())),
                        None => (String::new(), s.clone(), None),
                    };
                    match groups.iter_mut().find(|(k, _)| *k == grp) {
                        Some((_, list)) => list.push((short, tip)),
                        None => groups.push((grp, vec![(short, tip)])),
                    }
                }
                let multi = groups.len() > 1 || groups.iter().any(|(k, _)| !k.is_empty());
                for (grp, list) in &groups {
                    if multi {
                        let title = if grp.is_empty() { t("Личные", "Personal") } else { grp.as_str() };
                        ui.label(RichText::new(format!("{title} ({})", list.len())).size(11.5).color(FAINT));
                    }
                    tag_flow(ui, list);
                    ui.add_space(6.0);
                }
            });
            hand(ch.header_response);
        }
    }
}

/// Папка внешнего моста к браузеру (`bridge.py` и `extension/`), в репозиторий не входит.
/// Задаётся `MY_AGENTS_BROWSER_MCP_DIR`, по умолчанию `~/.local/share/my-agents/browser-mcp`.
fn browser_mcp_dir() -> std::path::PathBuf {
    std::env::var_os("MY_AGENTS_BROWSER_MCP_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| crate::config::data_dir().join("browser-mcp"))
}

fn browser_sock_path() -> std::path::PathBuf {
    let run = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let uid = unsafe { libc::getuid() };
            let p = std::path::PathBuf::from(format!("/run/user/{uid}"));
            if p.is_dir() { p } else { std::path::PathBuf::from("/tmp") }
        });
    run.join("browser-mcp.sock")
}

fn browser_unix_rpc(req_json: &str) -> Result<serde_json::Value, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let sock = browser_sock_path();
    let mut stream = UnixStream::connect(&sock).map_err(|e| format!("bridge offline: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream.write_all(req_json.as_bytes()).map_err(|e| e.to_string())?;
    stream.write_all(b"\n").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|e| e.to_string())?;
    serde_json::from_str(line.trim()).map_err(|e| e.to_string())
}

fn probe_browser_bridge() -> BrowserStatus {
    let mut st = BrowserStatus::default();
    let Ok(val) = browser_unix_rpc(r#"{"cmd":"status"}"#) else {
        return st;
    };
    st.bridge_running = true;
    if let Some(res) = val.get("result") {
        st.ext_connected = res.get("connected").and_then(|v| v.as_bool()).unwrap_or(false);
        st.ws_port = res.get("ws_port").and_then(|v| v.as_u64()).unwrap_or(18765) as u16;
        st.last_agent = res.get("last_agent").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Some(ext) = res.get("extension") {
            st.ext_version = ext.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string();
            st.browser_name = ext.get("browser").and_then(|v| v.as_str()).unwrap_or("").to_string();
        }
    }
    if st.ext_connected {
        if let Ok(tabs) = browser_unix_rpc(r#"{"cmd":"call","tool":"tabs_context_mcp","args":{},"agent":"agent"}"#) {
            if let Some(res) = tabs.get("result") {
                st.open_tabs = res.get("availableTabs").and_then(|v| v.as_array()).map(|a| a.len());
                st.group_tabs = res.get("groupTabs").and_then(|v| v.as_array()).map(|a| a.len());
            }
        }
    }
    st
}

fn start_browser_bridge() {
    let dir = browser_mcp_dir();
    let bridge = dir.join("bridge.py");
    if !bridge.exists() {
        return;
    }
    let venv_py = dir.join(".venv/bin/python");
    let py = match std::env::var_os("MY_AGENTS_BROWSER_MCP_PYTHON") {
        Some(p) => std::path::PathBuf::from(p),
        None if venv_py.exists() => venv_py,
        None => std::path::PathBuf::from("python3"),
    };
    let _ = std::process::Command::new(py)
        .arg(bridge)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_row_chips_and_buttons_are_vertically_centered() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(900.0, 400.0)));
        let mut row_rect_out = egui::Rect::NOTHING;
        let mut name_rect_out = egui::Rect::NOTHING;
        let mut chip_cy = 0.0_f32;
        let mut btn_cy = 0.0_f32;
        let mut dots_cy = 0.0_f32;
        let mut out = ctx.run_ui(raw, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                const MCP_ROW_H: f32 = 46.0;
                let total_w = ui.available_width();
                let (row_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, MCP_ROW_H), Sense::hover());
                row_rect_out = row_rect;
                let name_rect = egui::Rect::from_min_size(egui::pos2(row_rect.left(), row_rect.top() + 3.0), egui::vec2(280.0, MCP_ROW_H - 3.0));
                let mut name_ui = ui.new_child(egui::UiBuilder::new().max_rect(name_rect).layout(Layout::top_down(Align::Min)));
                name_ui.spacing_mut().interact_size.y = 0.0;
                name_ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                name_ui.horizontal(|ui| {
                    ui.add(egui::Label::new(RichText::new("example").size(14.5).color(TEXT)).truncate());
                    small_tag(ui, "плагин");
                });
                name_ui.horizontal(|ui| {
                    small_tag(ui, "http");
                    ui.add(egui::Label::new(RichText::new("https://example.com/mcp/").size(11.5).color(FAINT)).truncate());
                });
                name_rect_out = name_ui.min_rect();
                let cell_rect = egui::Rect::from_min_size(egui::pos2(row_rect.left() + 300.0, row_rect.top()), egui::vec2(CELL_W, MCP_ROW_H));
                let mut cell_ui = ui.new_child(egui::UiBuilder::new().max_rect(cell_rect).layout(Layout::left_to_right(Align::Center)));
                chip_cy = status_chip(&mut cell_ui, "Работает", OK).rect.center().y;
                let act_rect = egui::Rect::from_min_size(egui::pos2(row_rect.right() - ACT_W, row_rect.top()), egui::vec2(ACT_W, MCP_ROW_H));
                let mut act_ui = ui.new_child(egui::UiBuilder::new().max_rect(act_rect).layout(Layout::right_to_left(Align::Center)));
                dots_cy = icon_button(&mut act_ui, icon::DOTS, "Manage", false).rect.center().y;
                btn_cy = act_ui.add(egui::Button::new("Всем").min_size(egui::vec2(0.0, 26.0))).rect.center().y;
            });
        });
        out.textures_delta.clear();
        let row_cy = row_rect_out.center().y;
        assert!(name_rect_out.bottom() <= row_rect_out.bottom(), "name_ui overflowed bottom: name={name_rect_out:?} row={row_rect_out:?}");
        assert!((name_rect_out.center().y - row_cy).abs() < 2.5, "name_cy={} vs row_cy={row_cy} name={name_rect_out:?} row={row_rect_out:?}", name_rect_out.center().y);
        assert!((chip_cy - row_cy).abs() < 0.6, "chip_cy={chip_cy} vs row_cy={row_cy}");
        assert!((btn_cy - row_cy).abs() < 0.6, "btn_cy={btn_cy} vs row_cy={row_cy}");
        assert!((dots_cy - row_cy).abs() < 0.6, "dots_cy={dots_cy} vs row_cy={row_cy}");
    }
}
