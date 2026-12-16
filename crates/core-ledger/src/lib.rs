//! Game-agnostic multi-account SQLite WAL asset ledger (`core-ledger`).

pub mod error;
pub mod models;
pub mod store;

pub use error::LedgerError;
pub use models::{
    AccountProfile, ActionPolicy, AssetDuplicateStat, AuditEventType, AuditLogEntry, CronSchedule,
    DuplicateStatsConfig, DuplicateStatsReport, FreshnessReport, OperationKind,
    PendingActionStatus, PolicyScope, QuotaToken, QuotaTokenStatus, RetentionPolicy,
    SnapshotStatus, StoredPendingAction, WarehouseSnapshot,
};
pub use store::{
    now_epoch_ms, LedgerStore, DEFAULT_FRESHNESS_TTL_MS, DEFAULT_QUOTA_TOKEN_TTL_MS,
    MAX_ROLLING_AUDIT_ENTRIES,
};
