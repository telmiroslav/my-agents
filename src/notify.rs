//! Unified notification dispatcher for Linux desktop (`notify-send`) and Apple APNs.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use crate::config::{NotifyConfig, RemoteConfig};
use crate::remote::apns::{ApnsClient, ApnsPayload};

const MAX_DESKTOP_BODY_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    Reply,
    Approval,
    Ask,
    Error,
    Test,
}

impl NotifyKind {
    fn as_str(self) -> &'static str {
        match self {
            NotifyKind::Reply => "reply",
            NotifyKind::Approval => "approval",
            NotifyKind::Ask => "ask",
            NotifyKind::Error => "error",
            NotifyKind::Test => "test",
        }
    }

    fn urgency(self) -> &'static str {
        match self {
            NotifyKind::Approval | NotifyKind::Error => "critical",
            NotifyKind::Reply | NotifyKind::Ask | NotifyKind::Test => "normal",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NotifyEvent {
    pub kind: NotifyKind,
    pub title: String,
    pub body: String,
    pub chat_id: Option<String>,
}

pub struct Notifier {
    apns: Arc<ApnsClient>,
    icon_path: Option<PathBuf>,
}

impl Default for Notifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Notifier {
    pub fn new() -> Self {
        Self {
            apns: Arc::new(ApnsClient::new()),
            icon_path: ensure_icon_file(),
        }
    }

    /// Dispatches a notification event to desktop and/or APNs according to config and focus state.
    pub fn send(
        &self,
        notify_cfg: &NotifyConfig,
        remote_cfg: &RemoteConfig,
        window_focused: bool,
        ev: NotifyEvent,
    ) {
        if !should_notify(notify_cfg, ev.kind) {
            return;
        }

        let show_desktop = should_show_desktop(notify_cfg, window_focused, ev.kind);

        if show_desktop {
            let icon_path = self.icon_path.clone();
            let title = ev.title.clone();
            let body = truncate_body(&ev.body, MAX_DESKTOP_BODY_CHARS);
            let urgency = ev.kind.urgency();
            spawn_desktop_notify(icon_path, urgency, title, body);
        }

        let has_apns_device = remote_cfg.devices.iter().any(|d| {
            d.apns_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
        });

        if remote_cfg.apns.enabled && has_apns_device {
            let apns = Arc::clone(&self.apns);
            let apns_cfg = remote_cfg.apns.clone();
            let devices = remote_cfg.devices.clone();
            let payload = private_push(ev.kind, ev.chat_id);
            std::thread::spawn(move || {
                let _ = apns.send_all(&apns_cfg, &devices, &payload);
            });
        }
    }

    /// Sends a test APNs push synchronously to all paired devices that have an APNs token.
    pub fn test_apns(&self, remote_cfg: &RemoteConfig) -> Result<usize, String> {
        if !remote_cfg.apns.enabled {
            return Err("APNs push notifications are disabled".into());
        }
        let has_token = remote_cfg.devices.iter().any(|d| {
            d.apns_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty())
        });
        if !has_token {
            return Err("No paired devices with an APNs token".into());
        }

        let payload = ApnsPayload {
            title: "My Agents".into(),
            subtitle: None,
            body: crate::i18n::t("Тестовое push-уведомление", "Test push notification").into(),
            chat_id: None,
            folder: None,
            kind: NotifyKind::Test.as_str().into(),
        };

        let results = self.apns.send_all(&remote_cfg.apns, &remote_cfg.devices, &payload);
        let mut ok_count = 0usize;
        let mut errors = Vec::new();
        for (dev_id, res) in results {
            match res {
                Ok(()) => ok_count += 1,
                Err(err) => errors.push(format!("{dev_id}: {err}")),
            }
        }

        if errors.is_empty() {
            Ok(ok_count)
        } else if ok_count == 0 {
            Err(errors.join("; "))
        } else {
            Err(format!("sent to {ok_count} device(s), failed: {}", errors.join("; ")))
        }
    }

    /// Sends a test Linux desktop notification immediately in a background thread.
    pub fn send_desktop_test(&self) {
        spawn_desktop_notify(
            self.icon_path.clone(),
            NotifyKind::Test.urgency(),
            "My Agents".into(),
            crate::i18n::t("Тестовое уведомление на рабочем столе", "Test desktop notification").into(),
        );
    }
}

/// All notification types (replies, approvals, questions, errors, test) are always enabled.
pub(crate) fn should_notify(_cfg: &NotifyConfig, _kind: NotifyKind) -> bool {
    true
}

/// Desktop popups are suppressed whenever the window is focused (except explicit Test).
pub(crate) fn should_show_desktop(cfg: &NotifyConfig, window_focused: bool, kind: NotifyKind) -> bool {
    cfg.desktop_enabled && (kind == NotifyKind::Test || !window_focused)
}

pub(crate) fn truncate_body(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = trimmed.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        let mut out: String = prefix.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        prefix
    }
}

fn ensure_icon_file() -> Option<PathBuf> {
    let dir = crate::config::data_dir();
    let path = dir.join("icon.png");
    if path.exists() {
        return Some(path);
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return None;
    }
    if std::fs::write(&path, crate::ui::theme::APP_LOGO_PNG).is_ok() {
        Some(path)
    } else {
        None
    }
}

fn spawn_desktop_notify(
    icon_path: Option<PathBuf>,
    urgency: &'static str,
    title: String,
    body: String,
) {
    std::thread::spawn(move || {
        let mut cmd = Command::new("notify-send");
        cmd.arg("--app-name=My Agents")
            .arg(format!("--urgency={urgency}"));
        if let Some(icon) = icon_path {
            cmd.arg(format!("--icon={}", icon.display()));
        }
        cmd.arg("--")
            .arg(&title)
            .arg(&body)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = cmd.status();
    });
}

/// Пуш идёт через серверы Apple, поэтому в нём нет ни текста переписки, ни названий чатов,
/// ни путей: только вид события и id чата, чтобы по нажатию открыть нужный чат. Всё остальное
/// телефон получает уже по зашифрованному соединению.
fn private_push(kind: NotifyKind, chat_id: Option<String>) -> ApnsPayload {
    let body = match kind {
        NotifyKind::Reply => crate::i18n::t("Агент ответил", "The agent replied"),
        NotifyKind::Approval => crate::i18n::t("Агент просит разрешение", "The agent asks for permission"),
        NotifyKind::Ask => crate::i18n::t("Агент задал вопрос", "The agent asked a question"),
        NotifyKind::Error => crate::i18n::t("Ошибка в чате", "An error in a chat"),
        NotifyKind::Test => crate::i18n::t("Тестовое push-уведомление", "Test push notification"),
    };
    ApnsPayload {
        title: "My Agents".into(),
        subtitle: None,
        body: body.into(),
        chat_id,
        folder: None,
        kind: kind.as_str().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notifies_all_kinds_and_suppresses_desktop_when_focused() {
        let mut cfg = NotifyConfig::default();
        assert!(should_notify(&cfg, NotifyKind::Reply));
        assert!(should_notify(&cfg, NotifyKind::Approval));
        assert!(should_notify(&cfg, NotifyKind::Ask));
        assert!(should_notify(&cfg, NotifyKind::Error));
        assert!(should_notify(&cfg, NotifyKind::Test));

        // When window is focused, never send regular desktop popups (only Test).
        assert!(!should_show_desktop(&cfg, true, NotifyKind::Reply));
        assert!(!should_show_desktop(&cfg, true, NotifyKind::Approval));
        assert!(!should_show_desktop(&cfg, true, NotifyKind::Ask));
        assert!(!should_show_desktop(&cfg, true, NotifyKind::Error));
        assert!(should_show_desktop(&cfg, true, NotifyKind::Test));

        // When window is unfocused and desktop notifications are enabled, show them.
        assert!(should_show_desktop(&cfg, false, NotifyKind::Reply));
        assert!(should_show_desktop(&cfg, false, NotifyKind::Approval));

        cfg.desktop_enabled = false;
        assert!(!should_show_desktop(&cfg, false, NotifyKind::Reply));
    }

    #[test]
    fn body_truncation_handles_ascii_and_utf8() {
        assert_eq!(truncate_body("  short message  ", 50), "short message");
        assert_eq!(truncate_body("exact", 5), "exact");
        assert_eq!(truncate_body("abcdef", 5), "abcd…");
        // Multi-byte UTF-8 characters (Cyrillic + emoji) must not panic or split codepoints
        let utf8 = "Привет 🌍 мир!";
        let truncated = truncate_body(utf8, 8);
        assert_eq!(truncated.chars().count(), 8);
        assert_eq!(truncated, "Привет …");
    }
}
