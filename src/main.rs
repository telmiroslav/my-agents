mod app;
mod config;
mod dictation;
mod i18n;
mod import;
mod mcp;
mod notify;
mod proto;
mod pty;
mod remote;
mod store;
mod ui;

/// Если оболочку запустили изнутри Claude Desktop или Claude Code, их служебные
/// переменные утекли бы в дочерние CLI и сломали бы их вход. Убираем их,
/// пока не запущено ни одного потока.
fn scrub_host_env() {
    let vars: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    let hosted = vars.iter().any(|k| k == "CLAUDECODE" || k == "CLAUDE_CODE_HOST_SESSION_ID" || k == "CLAUDE_CODE_ENTRYPOINT");
    for k in vars {
        let host_var = k == "CLAUDECODE"
            || k == "CLAUDE_PID"
            || k == "CLAUDE_EFFORT"
            || k == "ANTHROPIC_BASE_URL"
            || ["CLAUDE_CODE_", "CLAUDE_AGENT_SDK_", "CLAUDE_DESKTOP_", "CLAUDE_PREVIEW_"].iter().any(|p| k.starts_with(p));
        if k.starts_with("ELECTRON_") || (hosted && host_var) {
            // SAFETY: вызывается в начале main, до создания потоков.
            unsafe { std::env::remove_var(&k) };
        }
    }
}

fn load_window_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory_with_format(ui::theme::APP_LOGO_PNG, image::ImageFormat::Png).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData { rgba: img.into_raw(), width, height })
}

fn main() -> eframe::Result {
    scrub_host_env();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--import-claude") && args.len() >= 6 {
        let jsonl = std::path::PathBuf::from(&args[2]);
        let folder = std::path::PathBuf::from(&args[3]);
        let account = &args[4];
        let title = args[5..].join(" ");
        let id = jsonl.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let meta = std::fs::metadata(&jsonl).expect("jsonl metadata");
        let modified = meta.modified().ok().map(chrono::DateTime::<chrono::Utc>::from).unwrap_or_else(chrono::Utc::now);
        let src = import::ClaudeSession { id, path: jsonl, title, modified, size: meta.len(), account: account.to_string() };
        let s = import::import_claude(&folder, &src, account).expect("import failed");
        println!("imported id={} title={:?} msgs={} dir={}", s.id, s.title, s.messages.len(), s.dir().display());
        return Ok(());
    }
    // Заголовок окна можно сменить (удобно, когда открыты две копии).
    let title = std::env::var("MY_AGENTS_TITLE").unwrap_or_else(|_| "My Agents".into());
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(title)
        .with_app_id("my-agents")
        .with_inner_size([1440.0, 920.0])
        .with_min_inner_size([980.0, 560.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("My Agents", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
