//! Notification engine: Windows Toast + Webhook client (Bark / Feishu / WeCom / Telegram) (`T3-08`).

use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Severity level for Ephemeris daemon notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotifySeverity {
    Info,
    PendingApproval,
    PanicStop,
}

/// Outbound notification payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationMessage {
    pub title: String,
    pub body: String,
    pub severity: NotifySeverity,
}

/// Supported Webhook provider formats (`FEAT-CORE-05`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum WebhookChannel {
    Bark { endpoint_url: String },
    Feishu { webhook_url: String },
    WeCom { webhook_url: String },
    Telegram { bot_token: String, chat_id: String },
    Generic { url: String },
}

/// Formats the exact JSON body and target URL for a given Webhook provider.
pub fn build_webhook_payload(
    channel: &WebhookChannel,
    msg: &NotificationMessage,
) -> (String, serde_json::Value) {
    let prefix = match msg.severity {
        NotifySeverity::Info => "[Ephemeris]",
        NotifySeverity::PendingApproval => "[Ephemeris · 待二次确认]",
        NotifySeverity::PanicStop => "[Ephemeris · 紧急熔断 PANIC STOP]",
    };
    let full_title = format!("{prefix} {}", msg.title);

    match channel {
        WebhookChannel::Bark { endpoint_url } => (
            endpoint_url.clone(),
            json!({
                "title": full_title,
                "body": msg.body,
                "group": "Ephemeris",
            }),
        ),
        WebhookChannel::Feishu { webhook_url } => (
            webhook_url.clone(),
            json!({
                "msg_type": "text",
                "content": { "text": format!("{full_title}\n{}", msg.body) }
            }),
        ),
        WebhookChannel::WeCom { webhook_url } => (
            webhook_url.clone(),
            json!({
                "msgtype": "markdown",
                "markdown": { "content": format!("**{full_title}**\n{}", msg.body) }
            }),
        ),
        WebhookChannel::Telegram { bot_token, chat_id } => (
            format!("https://api.telegram.org/bot{bot_token}/sendMessage"),
            json!({
                "chat_id": chat_id,
                "text": format!("{full_title}\n{}", msg.body),
            }),
        ),
        WebhookChannel::Generic { url } => (
            url.clone(),
            json!({
                "title": full_title,
                "body": msg.body,
                "severity": msg.severity,
            }),
        ),
    }
}

/// Dispatches a webhook with exponential retry (`max_retries = 3`).
pub async fn send_webhook_with_retry(
    client: &reqwest::Client,
    channel: &WebhookChannel,
    msg: &NotificationMessage,
    max_retries: u32,
) -> anyhow::Result<()> {
    let (url, body) = build_webhook_payload(channel, msg);
    let mut attempt = 0u32;
    loop {
        match client.post(&url).json(&body).send().await {
            Ok(resp) if resp.status().is_success() => return Ok(()),
            Ok(resp) => {
                attempt += 1;
                if attempt > max_retries {
                    anyhow::bail!("webhook failed with HTTP {}", resp.status());
                }
            }
            Err(err) => {
                attempt += 1;
                if attempt > max_retries {
                    return Err(err.into());
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500u64 << (attempt - 1))).await;
    }
}

/// Displays a native Windows Toast notification when running on Windows (no-op on Linux).
pub fn send_windows_toast(msg: &NotificationMessage) {
    #[cfg(target_os = "windows")]
    {
        let title = msg.title.replace('\'', "''");
        let body = msg.body.replace('\'', "''");
        let script = format!(
            "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
             $t = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02); \
             $t.GetElementsByTagName('text')[0].AppendChild($t.CreateTextNode('{title}')) > $null; \
             $t.GetElementsByTagName('text')[1].AppendChild($t.CreateTextNode('{body}')) > $null; \
             $n = [Windows.UI.Notifications.ToastNotification]::new($t); \
             [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Ephemeris').Show($n);"
        );
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        tracing::info!(
            title = %msg.title,
            severity = ?msg.severity,
            body = %msg.body,
            "desktop notification (non-Windows host)"
        );
    }
}

/// Persistent notification & webhook configuration stored at `~/.ephemeris/notify_config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyConfig {
    #[serde(default = "default_true_notify")]
    pub enable_toast: bool,
    #[serde(default)]
    pub enable_webhook: bool,
    /// `"bark"` | `"feishu"` | `"wecom"` | `"telegram"` | `"generic"`
    #[serde(default = "default_webhook_provider")]
    pub webhook_provider: String,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub telegram_bot_token: String,
    #[serde(default)]
    pub telegram_chat_id: String,
    #[serde(default = "default_true_notify")]
    pub notify_on_panic_stop: bool,
    #[serde(default = "default_true_notify")]
    pub notify_on_high_tier_pending: bool,
    #[serde(default = "default_true_notify")]
    pub notify_on_cron_completed: bool,
}

fn default_true_notify() -> bool {
    true
}

fn default_webhook_provider() -> String {
    "bark".to_owned()
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            enable_toast: true,
            enable_webhook: false,
            webhook_provider: default_webhook_provider(),
            webhook_url: String::new(),
            telegram_bot_token: String::new(),
            telegram_chat_id: String::new(),
            notify_on_panic_stop: true,
            notify_on_high_tier_pending: true,
            notify_on_cron_completed: true,
        }
    }
}

impl NotifyConfig {
    pub fn build_channel(&self) -> Option<WebhookChannel> {
        if !self.enable_webhook {
            return None;
        }
        match self.webhook_provider.as_str() {
            "bark" if !self.webhook_url.trim().is_empty() => Some(WebhookChannel::Bark {
                endpoint_url: self.webhook_url.trim().to_owned(),
            }),
            "feishu" if !self.webhook_url.trim().is_empty() => Some(WebhookChannel::Feishu {
                webhook_url: self.webhook_url.trim().to_owned(),
            }),
            "wecom" if !self.webhook_url.trim().is_empty() => Some(WebhookChannel::WeCom {
                webhook_url: self.webhook_url.trim().to_owned(),
            }),
            "telegram"
                if !self.telegram_bot_token.trim().is_empty()
                    && !self.telegram_chat_id.trim().is_empty() =>
            {
                Some(WebhookChannel::Telegram {
                    bot_token: self.telegram_bot_token.trim().to_owned(),
                    chat_id: self.telegram_chat_id.trim().to_owned(),
                })
            }
            "generic" if !self.webhook_url.trim().is_empty() => Some(WebhookChannel::Generic {
                url: self.webhook_url.trim().to_owned(),
            }),
            _ => None,
        }
    }
}

pub fn notify_config_path(data_root: &Path) -> PathBuf {
    data_root.join("notify_config.json")
}

pub fn load_notify_config(data_root: &Path) -> NotifyConfig {
    let p = notify_config_path(data_root);
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<NotifyConfig>(&s).ok())
        .unwrap_or_default()
}

pub fn save_notify_config(data_root: &Path, cfg: &NotifyConfig) -> anyhow::Result<PathBuf> {
    std::fs::create_dir_all(data_root)?;
    let p = notify_config_path(data_root);
    let body = serde_json::to_string_pretty(cfg)?;
    std::fs::write(&p, body)?;
    Ok(p)
}

/// Dispatches both Windows Toast (if enabled) and Webhook (if configured) according to severity.
pub async fn dispatch_notification(
    data_root: &Path,
    msg: &NotificationMessage,
    force_send: bool,
) -> (bool, Option<String>) {
    let cfg = load_notify_config(data_root);
    let allowed = force_send
        || match msg.severity {
            NotifySeverity::PanicStop => cfg.notify_on_panic_stop,
            NotifySeverity::PendingApproval => cfg.notify_on_high_tier_pending,
            NotifySeverity::Info => cfg.notify_on_cron_completed,
        };
    if !allowed {
        return (false, None);
    }

    let mut toast_sent = false;
    if cfg.enable_toast {
        send_windows_toast(msg);
        toast_sent = true;
    }

    let webhook_status = if let Some(channel) = cfg.build_channel() {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        match send_webhook_with_retry(&client, &channel, msg, 2).await {
            Ok(()) => Some("webhook_ok".to_owned()),
            Err(err) => Some(format!("webhook_error: {err}")),
        }
    } else {
        None
    };

    (toast_sent, webhook_status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_bark_feishu_wecom_and_telegram_payloads() {
        let msg = NotificationMessage {
            title: "发现 2 项高阶待办".into(),
            body: "请在资产看板审阅并二次确认".into(),
            severity: NotifySeverity::PendingApproval,
        };

        let (_, bark) = build_webhook_payload(
            &WebhookChannel::Bark {
                endpoint_url: "https://api.day.app/key".into(),
            },
            &msg,
        );
        assert!(bark["title"].as_str().unwrap().contains("待二次确认"));

        let (_, feishu) = build_webhook_payload(
            &WebhookChannel::Feishu {
                webhook_url: "https://open.feishu.cn/open-apis/bot/v2/hook/test".into(),
            },
            &msg,
        );
        assert_eq!(feishu["msg_type"], "text");

        let (_, wecom) = build_webhook_payload(
            &WebhookChannel::WeCom {
                webhook_url: "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=x".into(),
            },
            &msg,
        );
        assert_eq!(wecom["msgtype"], "markdown");

        let (tg_url, tg) = build_webhook_payload(
            &WebhookChannel::Telegram {
                bot_token: "123:ABC".into(),
                chat_id: "999".into(),
            },
            &msg,
        );
        assert!(tg_url.contains("123:ABC/sendMessage"));
        assert_eq!(tg["chat_id"], "999");
    }
}
