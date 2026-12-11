//! Ephemeris headless background daemon (`ephemerisd`).

pub mod assets_updater;
pub mod cron;
pub mod notify;
pub mod server;
pub mod session;

pub use assets_updater::{download_and_verify_pack, verify_file_sha256, AssetUpdateRequest};
pub use cron::CronSpec;
pub use notify::{
    build_webhook_payload, send_webhook_with_retry, send_windows_toast, NotificationMessage,
    NotifySeverity, WebhookChannel,
};
pub use server::{DaemonConfig, EphemerisDaemon};
pub use session::{SessionError, SessionManager};
