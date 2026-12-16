//! Тестовый ПК для UI-тестов iOS: настоящий `RemoteServer` с выдуманными чатами вместо агентов.
//! Слушает только 127.0.0.1, `HOME` подменяется временной папкой — настоящие файлы и чаты не видны.
//!
//! Запуск: `cargo test ui_fixture_server -- --ignored --nocapture` (так делает `ios/tools/ui-test.sh`).

use super::*;
use crate::proto::{PlanItem, PlanStatus};
use crate::store::{Part, ToolStatus};

/// Выдуманные ключи и код только для тестового сервера: те же значения знают UI-тесты
/// (`MyAgentsUITests.swift`) и тест совместимости шифра (`e2e::tests::cross_platform_vector`).
const SERVER_SECRET: [u8; 32] = [0x11; 32];
const PHONE_SECRET: [u8; 32] = [0x22; 32];
const CODE: &str = "UITEST234567";

struct Chat {
    detail: RemoteChatDetail,
    updated_at: DateTime<Utc>,
}

struct Folder {
    id: String,
    name: String,
    path: String,
    chats: Vec<String>,
}

struct Fixture {
    home: PathBuf,
    chats: HashMap<String, Chat>,
    folders: Vec<Folder>,
    no_folder: Vec<String>,
    pinned: Vec<String>,
    new_pick: Pick,
    suggestions: bool,
    next: u32,
}

fn pick(provider: Provider, model: &str, effort: &str, mode: Mode) -> Pick {
    Pick { provider, model: Some(model.into()), effort: Some(effort.into()), mode, ultra: false, fast: false }
}

fn model(id: &str, name: &str, description: &str, fast: bool) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        name: name.into(),
        description: description.into(),
        efforts: vec!["low".into(), "medium".into(), "high".into()],
        default_effort: Some("medium".into()),
        fast,
    }
}

fn user(text: &str, files: Vec<String>, at: DateTime<Utc>) -> Msg {
    Msg::User { text: text.into(), files, at, uuid: Some("uuid-1".into()), steered: false }
}

fn answer(parts: Vec<Part>, at: DateTime<Utc>, done: bool) -> Msg {
    Msg::Assistant {
        account: "c1".into(),
        provider: Provider::Claude,
        model: "Opus".into(),
        effort: Some("high".into()),
        parts,
        at,
        done,
        error: None,
    }
}

fn text(body: impl Into<String>) -> Part {
    Part::Text { key: "t".into(), text: body.into() }
}

fn tool(title: &str, detail: &str, output: &str, files: Vec<String>) -> Part {
    Part::Tool {
        id: format!("tool-{title}-{detail}"),
        title: title.into(),
        detail: detail.into(),
        status: ToolStatus::Ok,
        output: output.into(),
        files,
    }
}

impl Fixture {
    fn new(home: PathBuf) -> Self {
        let mut fixture = Self {
            chats: HashMap::new(),
            folders: vec![
                Folder { id: "f-agents".into(), name: "my-agents".into(), path: home.join("projects/my-agents").to_string_lossy().into_owned(), chats: vec![] },
                Folder { id: "f-site".into(), name: "site".into(), path: home.join("projects/site").to_string_lossy().into_owned(), chats: vec![] },
            ],
            no_folder: vec![],
            pinned: vec!["demo".into()],
            new_pick: pick(Provider::Claude, "opus", "high", Mode::Ask),
            suggestions: true,
            next: 0,
            home,
        };
        fixture.fill();
        fixture
    }

    fn picture(&self, name: &str, color: [u8; 3]) -> String {
        let path = self.home.join("projects/my-agents").join(name);
        let mut img = image::RgbImage::new(480, 300);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let shade = ((x + y) % 120) as u8;
            *p = image::Rgb([color[0].saturating_sub(shade), color[1].saturating_sub(shade / 2), color[2]]);
        }
        img.save(&path).expect("fixture picture");
        path.to_string_lossy().into_owned()
    }

    fn add(&mut self, id: &str, title: &str, folder: Option<&str>, age_minutes: i64, messages: Vec<Msg>) -> &mut RemoteChatDetail {
        let path = match folder.and_then(|f| self.folders.iter_mut().find(|x| x.id == f)) {
            Some(f) => {
                f.chats.push(id.into());
                f.path.clone()
            }
            None => {
                self.no_folder.push(id.into());
                self.home.join("scratch").join(id).to_string_lossy().into_owned()
            }
        };
        let detail = RemoteChatDetail {
            id: id.into(),
            folder: path,
            title: title.into(),
            provider: Some(Provider::Claude),
            model: Some("opus".into()),
            effort: Some("high".into()),
            mode: Mode::Ask,
            native_mode: Some(Mode::Ask),
            context: Some((42_000, 200_000)),
            messages,
            ..Default::default()
        };
        let updated_at = Utc::now() - Duration::minutes(age_minutes);
        &mut self.chats.entry(id.into()).or_insert(Chat { detail, updated_at }).detail
    }

    fn fill(&mut self) {
        let now = Utc::now();
        let yesterday = now - Duration::days(1);
        let sent = self.picture("screenshot.png", [90, 140, 200]);
        let made = self.picture("chart.png", [200, 140, 90]);

        let report = format!(
            "## Итог разбора\n\n\
             | Файл | Строк |\n|---|---:|\n| main.rs | 120 |\n| app.rs | 4200 |\n\n\
             > Цитата: проверяй сборку после правок.\n\n\
             1. Первый пункт\n   - вложенный пункт\n2. Второй пункт\n\n\
             Документация: https://example.com/docs\n\n\
             ```bash\ncargo test --offline\n```\n\n\
             ![График]({made})"
        );
        self.add(
            "demo",
            "Разбор проекта",
            Some("f-agents"),
            5,
            vec![
                user("Посмотри проект и покажи главное", vec![sent.clone()], yesterday),
                answer(
                    vec![
                        Part::Thinking { text: "Сначала посмотрю структуру.".into() },
                        Part::Plan { items: vec![PlanItem { text: "Прочитать файлы".into(), status: PlanStatus::Done }] },
                        text("Смотрю файлы."),
                        tool("Bash", "ls -la", "total 2\nmain.rs\napp.rs", vec![]),
                        tool("Read", "src/main.rs", "fn main() {}", vec![]),
                        Part::Asked { question: "Показывать тесты?".into(), answer: "Да".into() },
                        text(report),
                    ],
                    yesterday + Duration::minutes(2),
                    true,
                ),
                Msg::Switch { from: "Claude · Opus".into(), to: "GPT · GPT-6".into(), handoff: true, at: now - Duration::minutes(20) },
                Msg::Notice { text: "Лимит аккаунта Claude 1 исчерпан, ответ повторён на Claude 2".into(), at: now - Duration::minutes(15) },
                user("Спасибо, а что с тестами?", vec![], now - Duration::minutes(10)),
                answer(vec![text("Все тесты проходят: **145** из 145.")], now - Duration::minutes(9), true),
            ],
        );

        let approve = self.add(
            "approve",
            "Деплой сайта",
            Some("f-site"),
            2,
            vec![user("Выкати сайт", vec![], now - Duration::minutes(3)), answer(vec![text("Готовлю выкладку.")], now - Duration::minutes(2), false)],
        );
        approve.running = true;
        approve.approvals = vec![RemoteApproval {
            index: 0,
            title: "Bash".into(),
            detail: "npm run deploy".into(),
            description: "Выложить сайт на сервер".into(),
            options: vec![
                RemoteApprovalOption { id: "allow".into(), label: "Разрешить".into(), kind: "allow".into() },
                RemoteApprovalOption { id: "always".into(), label: "Всегда в этом чате".into(), kind: "allow_always".into() },
                RemoteApprovalOption { id: "deny".into(), label: "Отклонить".into(), kind: "deny".into() },
            ],
        }];
        approve.queue = vec![RemoteQueuedMsg { id: "q1".into(), text: "Потом проверь главную".into(), files: vec![], at: now }];

        let ask = self.add("ask", "Выбор цвета", None, 8, vec![user("Перекрась кнопку", vec![], now - Duration::minutes(8))]);
        ask.asks = vec![RemoteAsk {
            index: 0,
            title: "Вопрос".into(),
            detail: String::new(),
            questions: vec![RemoteAskQuestion {
                id: "color".into(),
                header: "Цвет".into(),
                question: "Какой цвет кнопки?".into(),
                options: vec![
                    RemoteAskOption { label: "Синий".into(), description: "Как в макете".into() },
                    RemoteAskOption { label: "Зелёный".into(), description: String::new() },
                ],
                multi: false,
                other: true,
                secret: false,
            }],
        }];

        let chips = self.add(
            "chips",
            "Прогон тестов",
            None,
            12,
            vec![user("Проверь код", vec![], now - Duration::minutes(13)), answer(vec![text("Всё готово. Запустить тесты?")], now - Duration::minutes(12), true)],
        );
        chips.reply_chips = vec!["Да, запускай".into(), "Не нужно".into()];

        let options = self.add(
            "options",
            "План релиза",
            None,
            30,
            vec![
                user("Когда выпускаем?", vec![], now - Duration::minutes(31)),
                answer(vec![text("Есть два пути.\n\nЧто выбираем?\n\n- Сегодня вечером\n- Завтра утром")], now - Duration::minutes(30), true),
            ],
        );
        options.reply_options = Some(RemoteReplyOptions {
            question: "Что выбираем?".into(),
            options: vec![
                RemoteReplyOption { value: "Сегодня вечером".into(), note: String::new() },
                RemoteReplyOption { value: "Завтра утром".into(), note: String::new() },
            ],
            keep_lines: 1,
        });

        let long = (0..30)
            .flat_map(|i| {
                let at = now - Duration::days(3) + Duration::minutes(i);
                [user(&format!("Вопрос номер {i}"), vec![], at), answer(vec![text(format!("Ответ номер {i}"))], at, true)]
            })
            .collect();
        self.add("long", "Длинная переписка", Some("f-agents"), 4000, long);
    }

    fn meta(&self, id: &str) -> Option<RemoteChatMeta> {
        let chat = self.chats.get(id)?;
        let d = &chat.detail;
        Some(RemoteChatMeta {
            id: d.id.clone(),
            folder: d.folder.clone(),
            title: d.title.clone(),
            updated_at: chat.updated_at,
            provider: d.provider,
            running: d.running,
            pending_approvals: d.approvals.len(),
            pending_asks: d.asks.len(),
            titling: false,
        })
    }

    fn metas(&self, ids: &[String]) -> Vec<RemoteChatMeta> {
        ids.iter().filter_map(|id| self.meta(id)).collect()
    }

    fn snapshot(&self) -> RemoteSnapshot {
        let folders: Vec<RemoteNode> = self
            .folders
            .iter()
            .map(|f| RemoteNode { id: f.id.clone(), name: f.name.clone(), path: Some(f.path.clone()), chats: self.metas(&f.chats), children: vec![] })
            .collect();
        let catalogs = HashMap::from([
            (
                Provider::Claude,
                vec![
                    model("opus", "Opus", "Самая сильная модель", false),
                    model("sonnet", "Sonnet", "Быстрая на каждый день", false),
                    model("opus-old", "Opus (прошлая)", "", false),
                ],
            ),
            (Provider::Codex, vec![model("gpt", "GPT", "Модель Codex", true)]),
            (Provider::Gemini, vec![model("gemini-pro", "Gemini Pro", "", false)]),
        ]);
        let limit = |label: &str, used: f32| RemoteLimit { label: label.into(), used_pct: used, resets_at: Some(Utc::now() + Duration::hours(3)) };
        let account = |id: &str, label: &str, used: f32| RemoteAccountLimit {
            id: id.into(),
            label: label.into(),
            logged_in: Some(true),
            who: Some("tester@example.com".into()),
            plan: Some("Max".into()),
            exhausted: used >= 100.0,
            exhausted_third_party: used >= 100.0,
            limits: vec![limit("5 часов", used), limit("Неделя", used / 2.0)],
        };
        let modes = Provider::ALL
            .iter()
            .map(|&p| {
                let options = Mode::for_provider(p).iter().map(|&m| RemoteMode { id: m, label: m.label_for(p).into(), hint: m.hint_for(p).into() }).collect();
                (p, RemoteModes { default: Mode::for_provider(p)[0], options })
            })
            .collect();
        RemoteSnapshot {
            server_name: "Тестовый ПК".into(),
            tree: vec![RemoteNode { id: "g-work".into(), name: "Работа".into(), path: None, chats: vec![], children: folders }],
            no_folder_chats: self.metas(&self.no_folder),
            pinned: self.metas(&self.pinned),
            open_chat: None,
            pick: self.new_pick.clone(),
            new_chat_pick: Some(self.new_pick.clone()),
            catalogs,
            catalog_main: HashMap::from([(Provider::Claude, vec!["opus".into(), "sonnet".into()])]),
            limits: vec![
                RemoteProviderLimits { provider: Provider::Claude, accounts: vec![account("c1", "Claude 1", 100.0), account("c2", "Claude 2", 30.0)] },
                RemoteProviderLimits { provider: Provider::Codex, accounts: vec![account("x1", "GPT 1", 70.0)] },
                RemoteProviderLimits { provider: Provider::Gemini, accounts: vec![account("g1", "Gemini 1", 10.0)] },
            ],
            modes,
            prompt_suggestions: self.suggestions,
        }
    }

    /// Всё состояние заново уходит клиентам; сервер сам отбрасывает неизменившееся.
    fn publish(&self, srv: &RemoteServer) {
        for chat in self.chats.values() {
            srv.publish_chat(chat.detail.clone());
        }
        srv.publish_snapshot(self.snapshot());
    }

    fn fresh_id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}-{}", self.next)
    }

    /// Ответ «агента»: сразу готовый, а на слово «долго» — незаконченный, чтобы было что останавливать.
    fn say(&mut self, id: &str, body: &str, files: Vec<PathBuf>) {
        let Some(chat) = self.chats.get_mut(id) else { return };
        let now = Utc::now();
        let files = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let slow = body.contains("долго");
        chat.detail.messages.push(user(body, files, now));
        chat.detail.messages.push(answer(vec![text(format!("Принял: {body}"))], now, !slow));
        chat.detail.running = slow;
        chat.detail.reply_chips.clear();
        chat.detail.reply_options = None;
        chat.updated_at = now;
    }

    fn handle(&mut self, cmd: RemoteCmd, srv: &RemoteServer) {
        match cmd {
            RemoteCmd::CreateChat { folder_node, text, files, reply } => {
                let id = self.fresh_id("new");
                let title: String = text.chars().take(32).collect();
                let pick = self.new_pick.clone();
                let detail = self.add(&id, &title, folder_node.as_deref(), 0, vec![]);
                detail.provider = Some(pick.provider);
                detail.model = pick.model.clone();
                detail.effort = pick.effort.clone();
                detail.mode = pick.mode;
                detail.native_mode = Some(pick.mode);
                self.say(&id, &text, files);
                let _ = reply.send(Ok(Some(id)));
            }
            RemoteCmd::SendMessage { chat_id, text, files, reply, .. } => {
                match self.chats.get_mut(&chat_id) {
                    Some(chat) if chat.detail.running => {
                        let id = format!("q-{}", chat.detail.queue.len() + 2);
                        chat.detail.queue.push(RemoteQueuedMsg { id, text, files: vec![], at: Utc::now() });
                    }
                    _ => self.say(&chat_id, &text, files),
                }
                let _ = reply.send(Ok(()));
            }
            RemoteCmd::Stop { chat_id } => {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.detail.running = false;
                    chat.detail.approvals.clear();
                    if let Some(Msg::Assistant { done, .. }) = chat.detail.messages.last_mut() {
                        *done = true;
                    }
                }
            }
            RemoteCmd::AnswerApproval { chat_id, option_id, note, .. } => {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.detail.approvals.clear();
                    chat.detail.running = false;
                    let mut body = if option_id == "deny" { "Действие отклонено.".to_string() } else { "Действие разрешено.".to_string() };
                    if let Some(note) = note.filter(|n| !n.is_empty()) {
                        body.push_str(&format!(" Заметка: {note}"));
                    }
                    chat.detail.messages.push(answer(vec![text(body)], Utc::now(), true));
                }
            }
            RemoteCmd::AnswerAsk { chat_id, answers, .. } => {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.detail.asks.clear();
                    let chosen = answers.map(|a| a.concat().join(", ")).unwrap_or_else(|| "отклонено".into());
                    chat.detail.messages.push(answer(
                        vec![Part::Asked { question: "Какой цвет кнопки?".into(), answer: chosen.clone() }, text(format!("Ответ принят: {chosen}"))],
                        Utc::now(),
                        true,
                    ));
                }
            }
            RemoteCmd::SendQueuedNow { chat_id, msg_id, .. } => {
                let queued = self.take(&chat_id, msg_id);
                if let Some(q) = queued {
                    if let Some(chat) = self.chats.get_mut(&chat_id) {
                        chat.detail.messages.push(user(&q.text, q.files, Utc::now()));
                    }
                }
            }
            RemoteCmd::CancelQueued { chat_id, msg_id, .. } => {
                self.take(&chat_id, msg_id);
            }
            RemoteCmd::TakeQueued { chat_id, msg_id, reply, .. } => {
                let _ = reply.send(self.take(&chat_id, msg_id).map(|q| (q.text, q.files)));
            }
            RemoteCmd::RenameChat { chat_id, title, .. } => {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.detail.title = title;
                }
            }
            RemoteCmd::DeleteChat { chat_id, .. } => {
                self.chats.remove(&chat_id);
            }
            RemoteCmd::SetPick { pick, chat_id, .. } => match chat_id.filter(|id| !id.is_empty()) {
                Some(id) => {
                    if let Some(chat) = self.chats.get_mut(&id) {
                        let d = &mut chat.detail;
                        d.provider = Some(pick.provider);
                        d.model = pick.model;
                        d.effort = pick.effort;
                        d.mode = pick.mode;
                        d.native_mode = Some(pick.mode);
                        d.ultra = pick.ultra;
                        d.fast = pick.fast;
                    }
                }
                None => self.new_pick = pick,
            },
            RemoteCmd::SetPinned { chat_id, pinned, .. } => {
                self.pinned.retain(|id| *id != chat_id);
                if pinned {
                    self.pinned.push(chat_id);
                }
            }
            RemoteCmd::Resend { chat_id, index, text: edited, reply, .. } => {
                let result = match self.chats.get_mut(&chat_id) {
                    Some(chat) if index < chat.detail.messages.len() => {
                        // Правка начинает с самого сообщения, «Повторить» — с вопроса перед ответом.
                        let start = if edited.is_some() { index } else { index.saturating_sub(1) };
                        let original = match &chat.detail.messages[start] {
                            Msg::User { text, .. } => text.clone(),
                            _ => String::new(),
                        };
                        chat.detail.messages.truncate(start);
                        self.say(&chat_id, &edited.unwrap_or(original), vec![]);
                        Ok(())
                    }
                    _ => Err("сообщение не найдено".to_string()),
                };
                let _ = reply.send(result);
            }
            RemoteCmd::Commands { reply, .. } => {
                let _ = reply.send(vec![
                    ("review".into(), "Проверить изменения".into()),
                    ("whatsapp".into(), "Работа с WhatsApp".into()),
                ]);
            }
            RemoteCmd::AddFolder { path, reply, .. } => {
                let path = path.to_string_lossy().into_owned();
                let id = match self.folders.iter().find(|f| f.path == path) {
                    Some(f) => f.id.clone(),
                    None => {
                        let id = self.fresh_id("folder");
                        let name = Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.clone());
                        self.folders.push(Folder { id: id.clone(), name, path, chats: vec![] });
                        id
                    }
                };
                // Снимок должен уйти раньше ответа: телефон сразу ищет в нём новую папку.
                self.publish(srv);
                let _ = reply.send(Ok(id));
            }
            RemoteCmd::SetSuggestions { on } => self.suggestions = on,
            RemoteCmd::Accounts { reply } => {
                let _ = reply.send(vec![]);
            }
            RemoteCmd::OpenChatForRemote { chat_id, reply, .. } => {
                let _ = reply.send(self.chats.get(&chat_id).map(|c| c.detail.clone()));
            }
            RemoteCmd::DevicePaired(_) => arm_pairing(srv),
            RemoteCmd::RegisterPush { .. } | RemoteCmd::RefreshLimits => {}
        }
    }

    fn take(&mut self, chat_id: &str, msg_id: Option<String>) -> Option<RemoteQueuedMsg> {
        let queue = &mut self.chats.get_mut(chat_id)?.detail.queue;
        let at = queue.iter().position(|q| Some(&q.id) == msg_id.as_ref())?;
        Some(queue.remove(at))
    }
}

/// Код одноразовый: после каждой привязки взводим заново, чтобы тесты шли друг за другом.
fn arm_pairing(srv: &RemoteServer) {
    let session = PairingSession { code: CODE.into(), expires_at: Utc::now() + Duration::hours(12) };
    *srv.inner.pairing.lock().unwrap_or_else(|e| e.into_inner()) = Some(session);
}

/// Поднимает тестовый сервер с выдуманными папками и чатами на `127.0.0.1:port`.
fn start_fixture(port: u16) -> (RemoteServer, Fixture, mpsc::Receiver<RemoteCmd>) {
    let home = std::env::temp_dir().join(format!("myagents-fixture-{port}"));
    let _ = std::fs::remove_dir_all(&home);
    for dir in ["projects/my-agents", "projects/site", "projects/sandbox", "scratch"] {
        std::fs::create_dir_all(home.join(dir)).expect("fixture folders");
    }
    // Эти тесты запускают по одному, по имени: подмена окружения никому не мешает.
    for name in ["HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
        std::env::set_var(name, &home);
    }

    let device = PairedDevice {
        id: "uitest".into(),
        name: "UI test".into(),
        platform: "ios".into(),
        public_key: e2e::to_hex(&e2e::KeyPair::from_secret(PHONE_SECRET).public()),
        paired_at: Utc::now(),
        apns_token: None,
        apns_sandbox: false,
        muted_kinds: vec![],
    };
    // Данные готовим до запуска: иначе первые запросы увидят пустой сервер.
    let fixture = Fixture::new(home.clone());
    let (tx, rx) = mpsc::channel();
    let server_key = e2e::KeyPair::from_secret(SERVER_SECRET);
    let srv = RemoteServer::start_with("127.0.0.1", port, vec![device], tx, egui::Context::default(), server_key, None)
        .expect("fixture server");
    srv.sync_allowed_roots(vec![home]);
    arm_pairing(&srv);
    fixture.publish(&srv);
    (srv, fixture, rx)
}

/// Отвечает на команды сервера, пока `running()` возвращает `true`.
fn serve_fixture(srv: &RemoteServer, fixture: &mut Fixture, rx: &mpsc::Receiver<RemoteCmd>, running: impl Fn() -> bool) {
    while running() {
        match rx.recv_timeout(StdDuration::from_millis(100)) {
            Ok(cmd) => {
                fixture.handle(cmd, srv);
                fixture.publish(srv);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn fixture_port(default: u16) -> u16 {
    std::env::var("MYAGENTS_FIXTURE_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[test]
#[ignore = "запускает сервер для UI-тестов iOS и ждёт запросов"]
fn ui_fixture_server() {
    let port = fixture_port(18787);
    let seconds: u64 = std::env::var("MYAGENTS_FIXTURE_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(3600);
    let (srv, mut fixture, rx) = start_fixture(port);
    println!(
        "fixture server ready on {}, pairing link {}",
        srv.local_addr(),
        pairing_uri(&srv.server_public_key(), CODE, None, &[format!("127.0.0.1:{port}")])
    );
    let deadline = Instant::now() + StdDuration::from_secs(seconds);
    serve_fixture(&srv, &mut fixture, &rx, || Instant::now() < deadline);
    srv.stop();
}

/// Снимает ответы тестового сервера для юнит-тестов iOS через тот же шифрованный канал,
/// что у телефона. Запускает `ios/tools/make-fixtures.sh`.
#[test]
#[ignore = "пишет фикстуры iOS в папку из MYAGENTS_FIXTURE_OUT"]
fn dump_ios_fixtures() {
    let out = PathBuf::from(std::env::var("MYAGENTS_FIXTURE_OUT").expect("MYAGENTS_FIXTURE_OUT"));
    std::fs::create_dir_all(&out).expect("fixture output folder");
    let (srv, mut fixture, rx) = start_fixture(fixture_port(18788));
    let addr = srv.local_addr();
    let server_key = srv.server_public_key();
    let worker = std::thread::spawn(move || {
        let mut client = session::client::Client::connect(addr, &server_key, &e2e::KeyPair::from_secret(PHONE_SECRET))
            .expect("connect to fixture server");
        for (name, path) in [
            ("state", "/api/state"),
            ("chat_demo", "/api/chats/demo"),
            ("chat_approve", "/api/chats/approve"),
            ("chat_ask", "/api/chats/ask"),
            ("chat_options", "/api/chats/options"),
            ("about", "/api/about"),
            ("commands", "/api/commands?provider=claude"),
        ] {
            let resp = client.request("GET", path, None);
            assert_eq!(resp.status, 200, "{path}: {}", resp.text());
            std::fs::write(out.join(format!("{name}.json")), &resp.body).expect("write fixture");
        }
    });
    serve_fixture(&srv, &mut fixture, &rx, || !worker.is_finished());
    let result = worker.join();
    srv.stop();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}
