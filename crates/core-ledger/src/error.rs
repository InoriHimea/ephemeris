//! Strongly typed error definitions for `core-ledger`.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum LedgerError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("entity not found: {0}")]
    NotFound(String),
    #[error("cross-account isolation violation: {0}")]
    AccountIsolationViolation(String),
    #[error("quota exhausted for token {0}")]
    QuotaExhausted(String),
    #[error("quota token expired: {0}")]
    TokenExpired(String),
    #[error("quota token revoked or inactive: {0}")]
    TokenInactive(String),
    #[error("quota token asset/session mismatch: {0}")]
    AssetOrSessionMismatch(String),
    #[error("invalid state transition: {0}")]
    InvalidTransition(String),
}
