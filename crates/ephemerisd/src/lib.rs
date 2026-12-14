//! Ephemeris headless background daemon (`ephemerisd`).

pub mod ai_assistant;
pub mod assets_updater;
pub mod cron;
pub mod live_runner;
pub mod notify;
pub mod runtime_log;
pub mod server;
pub mod session;

pub use assets_updater::{download_and_verify_pack, verify_file_sha256, AssetUpdateRequest};
pub use cron::CronSpec;
pub use live_runner::{
    auto_discover_default_ephpack, capture_device_to_png, inspect_frame_or_device,
    scroll_device_to_top, scroll_list_to_top, seed_offline_catalog_from_default_pack,
    LoadedFeaturePack,
};
pub use notify::{
    build_webhook_payload, send_webhook_with_retry, send_windows_toast, NotificationMessage,
    NotifySeverity, WebhookChannel,
};
pub use server::{DaemonConfig, EphemerisDaemon};
pub use session::{SessionError, SessionManager};
