//! Ephemeris headless background daemon (`ephemerisd`).

pub mod ai_assistant;
pub mod assets_updater;
pub mod auto_lock;
pub mod backup;
pub mod cron;
pub mod fgo_planner;
pub mod fgo_v2;
pub mod live_harvest;
pub mod live_runner;
pub mod lock_audit;
pub mod mm_runner;
pub mod mm_templates;
pub mod notify;
pub mod pcr_runner;
pub mod runtime_log;
pub mod script_elements;
pub mod script_runner;
pub mod server;
pub mod session;
pub mod toolkit;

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

use std::path::{Path, PathBuf};

/// Resolves the persistent user-scoped Ephemeris data & config directory:
/// 1. `EPHEMERIS_DATA_DIR` environment override (if set & non-empty)
/// 2. `<USER_HOME>/.ephemeris` (`%USERPROFILE%\.ephemeris` on Windows, `$HOME/.ephemeris` on Unix)
/// 3. Fallback `<exe_dir>/ephemeris_data` only if no home directory env var is available.
///
/// Storing configs (`ai_config.json`), SQLite ledger (`ephemeris.db`), logs, and exports in
/// `~/.ephemeris` guarantees seamless upgrades across new release ZIP versions without losing settings.
pub fn resolve_user_data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("EPHEMERIS_DATA_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(home) = resolve_user_home_dir() {
        return home.join(".ephemeris");
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("ephemeris_data");
        }
    }
    PathBuf::from(".ephemeris")
}

fn resolve_user_home_dir() -> Option<PathBuf> {
    if let Ok(val) = std::env::var("USERPROFILE") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Ok(val) = std::env::var("HOME") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let (Ok(drive), Ok(path)) = (std::env::var("HOMEDRIVE"), std::env::var("HOMEPATH")) {
        let combined = format!("{}{}", drive.trim(), path.trim());
        if !combined.is_empty() {
            return Some(PathBuf::from(combined));
        }
    }
    None
}

/// One-time non-destructive migration: if the new `~/.ephemeris` directory does not yet contain
/// `ai_config.json` or `ephemeris.db`, copies them from legacy `<exe_dir>/ephemeris_data` (if present)
/// so users upgrading from `<= v1.0.0-rc.16` keep all existing settings and scanned box history.
pub fn migrate_legacy_exe_data_if_needed(target_dir: &Path) -> Vec<String> {
    let mut migrated = Vec::new();
    let Ok(exe) = std::env::current_exe() else {
        return migrated;
    };
    let Some(exe_dir) = exe.parent() else {
        return migrated;
    };
    let legacy_dir = exe_dir.join("ephemeris_data");
    if !legacy_dir.is_dir() || legacy_dir == target_dir {
        return migrated;
    }
    let _ = std::fs::create_dir_all(target_dir);
    for file_name in ["ai_config.json", "ephemeris.db"] {
        let src = legacy_dir.join(file_name);
        let dst = target_dir.join(file_name);
        if src.is_file() && !dst.exists() && std::fs::copy(&src, &dst).is_ok() {
            migrated.push(file_name.to_owned());
        }
    }
    migrated
}
