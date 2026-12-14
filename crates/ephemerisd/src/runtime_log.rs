//! Structured in-memory + daily-rolling file runtime logger with real-time IPC broadcast.
//!
//! Captures daemon lifecycle, auto-navigation taps, filter operations, page-by-page inventory
//! scanning, vision recognition, device capture retries, and advisory AI diagnostics into both:
//! - an in-memory 2,000-entry ring buffer queried via `logs.recent` / `logs.export` / `logs.clear`
//! - daily UTF-8 log files under `<data_root>/logs/ephemerisd-YYYYMMDD.log` (14-day retention)
//! - live `event.log_entry` JSON-RPC notifications pushed to subscribed desktop clients.

use anyhow::Result;
use chrono::{Local, TimeZone};
use core_ipc::{
    LogsExportParams, LogsExportResult, LogsRecentParams, LogsRecentResult, RpcNotification,
    RuntimeLogEntry,
};
use core_ledger::now_epoch_ms;
use serde_json::Value;
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use tokio::sync::broadcast;

const MAX_BUFFERED_ENTRIES: usize = 2000;
const LOG_RETENTION_DAYS: i64 = 14;

static GLOBAL_LOG_HUB: OnceLock<RwLock<Option<Arc<RuntimeLogHub>>>> = OnceLock::new();

fn global_slot() -> &'static RwLock<Option<Arc<RuntimeLogHub>>> {
    GLOBAL_LOG_HUB.get_or_init(|| RwLock::new(None))
}

/// Shared structured runtime logging hub owned by `EphemerisDaemon`.
pub struct RuntimeLogHub {
    next_id: AtomicU64,
    buffer: Mutex<VecDeque<RuntimeLogEntry>>,
    log_dir: PathBuf,
    events_tx: broadcast::Sender<RpcNotification>,
}

impl RuntimeLogHub {
    /// Creates a new `RuntimeLogHub`, creates `<data_root>/logs/`, prunes old logs (>14 days),
    /// and registers it as the process-wide global logger for helper modules.
    pub fn init(data_root: &Path, events_tx: broadcast::Sender<RpcNotification>) -> Arc<Self> {
        let log_dir = data_root.join("logs");
        let _ = fs::create_dir_all(&log_dir);
        prune_old_log_files(&log_dir);

        let hub = Arc::new(Self {
            next_id: AtomicU64::new(1),
            buffer: Mutex::new(VecDeque::with_capacity(MAX_BUFFERED_ENTRIES)),
            log_dir,
            events_tx,
        });

        if let Ok(mut guard) = global_slot().write() {
            *guard = Some(Arc::clone(&hub));
        }
        hub
    }

    pub fn log_dir(&self) -> &Path {
        &self.log_dir
    }

    pub fn current_log_file(&self) -> PathBuf {
        let date = Local::now().format("%Y%m%d").to_string();
        self.log_dir.join(format!("ephemerisd-{date}.log"))
    }

    /// Appends one structured entry to memory, daily rolling disk log, and live IPC stream.
    pub fn record(&self, level: &str, category: &str, message: impl Into<String>) {
        let entry = RuntimeLogEntry {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            timestamp_ms: now_epoch_ms(),
            level: level.to_ascii_uppercase(),
            category: category.to_owned(),
            message: message.into(),
        };

        if let Ok(mut buf) = self.buffer.lock() {
            if buf.len() >= MAX_BUFFERED_ENTRIES {
                buf.pop_front();
            }
            buf.push_back(entry.clone());
        }

        self.append_line_to_disk(&entry);

        let val = serde_json::to_value(&entry).unwrap_or(Value::Null);
        let _ = self
            .events_tx
            .send(RpcNotification::new("event.log_entry", val));
    }

    fn append_line_to_disk(&self, entry: &RuntimeLogEntry) {
        let path = self.current_log_file();
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let line = format_log_line(entry);
            let _ = writeln!(file, "{line}");
        }
    }

    /// Queries buffered runtime logs with optional incremental cursor, level, category & keyword.
    pub fn query_recent(&self, params: &LogsRecentParams) -> LogsRecentResult {
        let limit = params.limit.unwrap_or(300).clamp(1, MAX_BUFFERED_ENTRIES);
        let min_rank = params.level.as_deref().map(level_rank).unwrap_or(0);
        let cat_filter = params
            .category
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all");
        let kw_lower = params
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);

        let (matched, total_buffered) = if let Ok(buf) = self.buffer.lock() {
            let total = buf.len();
            let mut filtered: Vec<RuntimeLogEntry> = buf
                .iter()
                .filter(|e| {
                    if let Some(since) = params.since_id {
                        if e.id <= since {
                            return false;
                        }
                    }
                    if level_rank(&e.level) < min_rank {
                        return false;
                    }
                    if let Some(cat) = cat_filter {
                        if !e.category.eq_ignore_ascii_case(cat) {
                            return false;
                        }
                    }
                    if let Some(ref kw) = kw_lower {
                        if !e.message.to_lowercase().contains(kw)
                            && !e.category.to_lowercase().contains(kw)
                            && !e.level.to_lowercase().contains(kw)
                        {
                            return false;
                        }
                    }
                    true
                })
                .cloned()
                .collect();
            if filtered.len() > limit {
                filtered = filtered.split_off(filtered.len() - limit);
            }
            (filtered, total)
        } else {
            (Vec::new(), 0)
        };

        LogsRecentResult {
            entries: matched,
            total_buffered,
            log_dir: self.log_dir.to_string_lossy().into_owned(),
            current_log_file: self.current_log_file().to_string_lossy().into_owned(),
        }
    }

    /// Clears the in-memory ring buffer (persisted daily `.log` files remain untouched).
    pub fn clear_buffer(&self) {
        if let Ok(mut buf) = self.buffer.lock() {
            buf.clear();
        }
        self.record("INFO", "daemon", "已清空内存日志视图（磁盘日志文件仍保留）");
    }

    /// Exports filtered buffered logs to a UTF-8 `.log` file under `<data_root>/logs/`.
    pub fn export_logs(&self, params: &LogsExportParams) -> Result<LogsExportResult> {
        let query = LogsRecentParams {
            since_id: None,
            level: params.level.clone(),
            category: params.category.clone(),
            keyword: None,
            limit: Some(MAX_BUFFERED_ENTRIES),
        };
        let res = self.query_recent(&query);
        let out_path = match &params.output_path {
            Some(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
            _ => {
                let ts = Local::now().format("%Y%m%d_%H%M%S");
                self.log_dir.join(format!("ephemeris-export-{ts}.log"))
            }
        };
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut out = String::new();
        for entry in &res.entries {
            out.push_str(&format_log_line(entry));
            out.push('\n');
        }
        fs::write(&out_path, out.as_bytes())?;
        Ok(LogsExportResult {
            output_path: out_path.to_string_lossy().into_owned(),
            entry_count: res.entries.len(),
        })
    }
}

pub fn log_debug(category: &str, message: impl Into<String>) {
    emit("DEBUG", category, message.into());
}

pub fn log_info(category: &str, message: impl Into<String>) {
    emit("INFO", category, message.into());
}

pub fn log_warn(category: &str, message: impl Into<String>) {
    emit("WARN", category, message.into());
}

pub fn log_error(category: &str, message: impl Into<String>) {
    emit("ERROR", category, message.into());
}

fn emit(level: &str, category: &str, message: String) {
    if let Ok(guard) = global_slot().read() {
        if let Some(ref hub) = *guard {
            hub.record(level, category, message);
        }
    }
}

fn level_rank(level: &str) -> u8 {
    match level.trim().to_ascii_uppercase().as_str() {
        "DEBUG" => 1,
        "INFO" => 2,
        "WARN" | "WARNING" => 3,
        "ERROR" => 4,
        _ => 0,
    }
}

fn format_log_line(entry: &RuntimeLogEntry) -> String {
    let ts_str = Local
        .timestamp_millis_opt(entry.timestamp_ms)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S%.3f").to_string())
        .unwrap_or_else(|| entry.timestamp_ms.to_string());
    format!(
        "{ts_str} [{}] [{}] {}",
        entry.level, entry.category, entry.message
    )
}

fn prune_old_log_files(log_dir: &Path) {
    let cutoff = now_epoch_ms().saturating_sub(LOG_RETENTION_DAYS * 86_400_000);
    let Ok(entries) = fs::read_dir(log_dir) else {
        return;
    };
    for ent in entries.flatten() {
        let path = ent.path();
        if path.extension().and_then(|e| e.to_str()) != Some("log") {
            continue;
        }
        if let Ok(meta) = ent.metadata() {
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                    if (dur.as_millis() as i64) < cutoff {
                        let _ = fs::remove_file(path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_log_buffers_filters_persists_and_exports() {
        let dir = std::env::temp_dir().join(format!("ephemeris_log_test_{}", now_epoch_ms()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (tx, mut rx) = broadcast::channel(32);
        let hub = RuntimeLogHub::init(&dir, tx);

        hub.record("INFO", "nav", "点击灵基一览 (1400, 709)");
        hub.record("WARN", "filter", "筛选滚动条未到达目标位置，重试下滑");
        hub.record("ERROR", "device", "截图超时，切换 ADB 降级");

        let notif = rx.try_recv().unwrap();
        assert_eq!(notif.method, "event.log_entry");

        let all = hub.query_recent(&LogsRecentParams::default());
        assert_eq!(all.entries.len(), 3);
        assert!(Path::new(&all.current_log_file).is_file());

        let warns = hub.query_recent(&LogsRecentParams {
            level: Some("WARN".into()),
            ..Default::default()
        });
        assert_eq!(warns.entries.len(), 2);

        let nav_only = hub.query_recent(&LogsRecentParams {
            category: Some("nav".into()),
            ..Default::default()
        });
        assert_eq!(nav_only.entries.len(), 1);
        assert!(nav_only.entries[0].message.contains("1400, 709"));

        let exp = hub.export_logs(&LogsExportParams::default()).unwrap();
        assert_eq!(exp.entry_count, 3);
        assert!(Path::new(&exp.output_path).is_file());

        let _ = fs::remove_dir_all(&dir);
    }
}
