//! Domain models mapping directly to SQLite Schema v1 (`docs/specs/ledger-schema.md`).

use ephemeris_plugin_sdk::{
    AccountProfileId, ActionId, HighTierActionType, QuotaTokenId, SessionId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfile {
    pub account_profile_id: AccountProfileId,
    pub display_name: String,
    pub game_id: String,
    pub device_driver: String,
    pub device_uri: String,
    pub plugin_configs_json: Value,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SnapshotStatus {
    InProgress,
    Completed,
    Aborted,
}

impl SnapshotStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProgress => "IN_PROGRESS",
            Self::Completed => "COMPLETED",
            Self::Aborted => "ABORTED",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "COMPLETED" => Self::Completed,
            "ABORTED" => Self::Aborted,
            _ => Self::InProgress,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseSnapshot {
    pub snapshot_id: String,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub container_id: String,
    pub asset_category: String,
    pub status: SnapshotStatus,
    pub scanned_count: u32,
    pub unknown_count: u32,
    pub started_at: i64,
    pub completed_at: Option<i64>,
}

/// Result of checking the dual-container freshness gate (`T2-06`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreshnessReport {
    pub is_fresh: bool,
    pub missing_or_stale_containers: Vec<String>,
    pub snapshot_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PolicyScope {
    CategoryDefault,
    AssetOverride,
}

impl PolicyScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CategoryDefault => "CATEGORY_DEFAULT",
            Self::AssetOverride => "ASSET_OVERRIDE",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "ASSET_OVERRIDE" => Self::AssetOverride,
            _ => Self::CategoryDefault,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActionPolicy {
    ProtectAlways,
    AllowEnhance,
    AllowBurnOverflow,
    FeedCeBomb,
}

impl ActionPolicy {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProtectAlways => "PROTECT_ALWAYS",
            Self::AllowEnhance => "ALLOW_ENHANCE",
            Self::AllowBurnOverflow => "ALLOW_BURN_OVERFLOW",
            Self::FeedCeBomb => "FEED_CE_BOMB",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "ALLOW_ENHANCE" => Self::AllowEnhance,
            "ALLOW_BURN_OVERFLOW" => Self::AllowBurnOverflow,
            "FEED_CE_BOMB" => Self::FeedCeBomb,
            _ => Self::ProtectAlways,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetentionPolicy {
    pub policy_id: String,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub scope: PolicyScope,
    pub target_key: String,
    pub action_policy: ActionPolicy,
    pub keep_maxed_copies: u32,
    pub keep_extra_copies: u32,
    pub require_confirm: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PendingActionStatus {
    PendingUserReview,
    Approved,
    Executing,
    Completed,
    Rejected,
    Expired,
}

impl PendingActionStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PendingUserReview => "PENDING_USER_REVIEW",
            Self::Approved => "APPROVED",
            Self::Executing => "EXECUTING",
            Self::Completed => "COMPLETED",
            Self::Rejected => "REJECTED",
            Self::Expired => "EXPIRED",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "APPROVED" => Self::Approved,
            "EXECUTING" => Self::Executing,
            "COMPLETED" => Self::Completed,
            "REJECTED" => Self::Rejected,
            "EXPIRED" => Self::Expired,
            _ => Self::PendingUserReview,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredPendingAction {
    pub action_id: ActionId,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub plugin_id: String,
    pub action_type: HighTierActionType,
    pub asset_id: String,
    pub planned_qty: u32,
    pub evidence_json: Value,
    pub status: PendingActionStatus,
    pub snapshot_guard_ids: Vec<String>,
    pub created_at: i64,
    pub reviewed_at: Option<i64>,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OperationKind {
    Burn,
    FeedExp,
    FeedCeBomb,
    NpUpgrade,
    CeMlb,
    RareMat,
}

impl OperationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Burn => "BURN",
            Self::FeedExp => "FEED_EXP",
            Self::FeedCeBomb => "FEED_CE_BOMB",
            Self::NpUpgrade => "NP_UPGRADE",
            Self::CeMlb => "CE_MLB",
            Self::RareMat => "RARE_MAT",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "FEED_EXP" => Self::FeedExp,
            "FEED_CE_BOMB" => Self::FeedCeBomb,
            "NP_UPGRADE" => Self::NpUpgrade,
            "CE_MLB" => Self::CeMlb,
            "RARE_MAT" => Self::RareMat,
            _ => Self::Burn,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuotaTokenStatus {
    Issued,
    Exhausted,
    Revoked,
    Expired,
}

impl QuotaTokenStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Issued => "ISSUED",
            Self::Exhausted => "EXHAUSTED",
            Self::Revoked => "REVOKED",
            Self::Expired => "EXPIRED",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "EXHAUSTED" => Self::Exhausted,
            "REVOKED" => Self::Revoked,
            "EXPIRED" => Self::Expired,
            _ => Self::Issued,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaToken {
    pub token_id: QuotaTokenId,
    pub account_profile_id: AccountProfileId,
    pub session_id: SessionId,
    pub action_id: Option<ActionId>,
    pub operation_kind: OperationKind,
    pub asset_id: String,
    pub authorized_qty: u32,
    pub consumed_qty: u32,
    pub status: QuotaTokenStatus,
    pub issued_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronSchedule {
    pub schedule_id: String,
    pub account_profile_id: AccountProfileId,
    pub cron_expr: String,
    pub timezone: String,
    pub plugin_pipeline: Vec<String>,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub last_status: Option<String>,
    pub next_run_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AuditEventType {
    ScanCompleted,
    LowTierCommit,
    HighTierApproved,
    HighTierCommit,
    DragFallbackToTap,
    PanicStopMismatch,
    PanicStopManual,
}

impl AuditEventType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ScanCompleted => "SCAN_COMPLETED",
            Self::LowTierCommit => "LOW_TIER_COMMIT",
            Self::HighTierApproved => "HIGH_TIER_APPROVED",
            Self::HighTierCommit => "HIGH_TIER_COMMIT",
            Self::DragFallbackToTap => "DRAG_FALLBACK_TO_TAP",
            Self::PanicStopMismatch => "PANIC_STOP_MISMATCH",
            Self::PanicStopManual => "PANIC_STOP_MANUAL",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "SCAN_COMPLETED" => Self::ScanCompleted,
            "LOW_TIER_COMMIT" => Self::LowTierCommit,
            "HIGH_TIER_APPROVED" => Self::HighTierApproved,
            "HIGH_TIER_COMMIT" => Self::HighTierCommit,
            "DRAG_FALLBACK_TO_TAP" => Self::DragFallbackToTap,
            "PANIC_STOP_MISMATCH" => Self::PanicStopMismatch,
            _ => Self::PanicStopManual,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditLogEntry {
    pub audit_id: i64,
    pub account_profile_id: AccountProfileId,
    pub session_id: SessionId,
    pub plugin_id: String,
    pub event_type: AuditEventType,
    pub summary_text: String,
    pub expected_items_json: Value,
    pub verified_items_json: Value,
    pub screenshot_relpath: Option<String>,
    pub created_at: i64,
}

pub fn high_tier_action_type_to_db(t: HighTierActionType) -> &'static str {
    match t {
        HighTierActionType::HighStarNpUpgrade => "HIGH_STAR_NP_UPGRADE",
        HighTierActionType::HighStarCeMlb => "HIGH_STAR_CE_MLB",
        HighTierActionType::HighStarBurnOverflow => "HIGH_STAR_BURN_OVERFLOW",
        HighTierActionType::RareMaterialUse => "RARE_MATERIAL_USE",
    }
}

pub fn high_tier_action_type_from_db(s: &str) -> HighTierActionType {
    match s {
        "HIGH_STAR_NP_UPGRADE" => HighTierActionType::HighStarNpUpgrade,
        "HIGH_STAR_CE_MLB" => HighTierActionType::HighStarCeMlb,
        "RARE_MATERIAL_USE" => HighTierActionType::RareMaterialUse,
        _ => HighTierActionType::HighStarBurnOverflow,
    }
}

/// Configuration for `FEAT-FGO-15` dual-warehouse duplicate & retention reconciliation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateStatsConfig {
    /// Target keep copies for Servants (default `5` = 1 base + 4 NP upgrade copies).
    #[serde(default = "default_servant_keep_target")]
    pub servant_keep_target: u32,
    /// Target keep copies for Craft Essences (default `5` = 1 MLB set).
    #[serde(default = "default_ce_keep_target")]
    pub ce_keep_target: u32,
    /// Target keep copies for Command Codes (default `1`).
    #[serde(default = "default_cc_keep_target")]
    pub cc_keep_target: u32,
    /// Optional category filter (`["servant", "craft_essence"]` when empty defaults to servant + CE).
    #[serde(default)]
    pub categories: Vec<String>,
}

fn default_servant_keep_target() -> u32 {
    5
}
fn default_ce_keep_target() -> u32 {
    5
}
fn default_cc_keep_target() -> u32 {
    1
}

impl Default for DuplicateStatsConfig {
    fn default() -> Self {
        Self {
            servant_keep_target: default_servant_keep_target(),
            ce_keep_target: default_ce_keep_target(),
            cc_keep_target: default_cc_keep_target(),
            categories: vec!["servant".to_owned(), "craft_essence".to_owned()],
        }
    }
}

/// Per-`asset_id` duplicate, lock-coverage, and retention reconciliation entry (`FEAT-FGO-15`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetDuplicateStat {
    pub asset_id: String,
    pub display_name: String,
    pub asset_category: String,
    pub rarity: u8,
    pub inventory_count: u32,
    pub second_archive_count: u32,
    pub total_count: u32,
    pub locked_count: u32,
    pub unlocked_count: u32,
    pub inventory_unlocked_count: u32,
    pub second_archive_unlocked_count: u32,
    pub locked_mlb_count: u32,
    /// Configured copies to retain (`需保留数`, e.g. 5 for Servant NP5 / CE MLB).
    pub retention_target: u32,
    /// Unlocked copies that should be locked to reach `retention_target` (`可加锁候选`).
    pub lock_candidates: u32,
    /// Unlocked copies exceeding `max(locked_count, retention_target)` (`可售出候选`, read-only estimate).
    pub sell_candidates: u32,
    /// `true` when `0 < total_count < retention_target && locked_count == 0` (`异常：持有<5 且无一张锁定`).
    pub anomaly_below_target_unprotected: bool,
    /// `true` when `total_count > 0 && locked_count == 0`.
    pub anomaly_all_unlocked: bool,
    pub hard_protected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_reason: Option<String>,
    /// Reconciliation invariant check: `locked + unlocked == total && lock_candidates + sell_candidates == unlocked`.
    pub reconciled: bool,
}

/// Dual-warehouse duplicate statistics summary report (`FEAT-FGO-15`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateStatsReport {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub servant_keep_target: u32,
    pub ce_keep_target: u32,
    pub cc_keep_target: u32,
    pub total_unique_assets: usize,
    pub total_cards_counted: u32,
    pub total_locked: u32,
    pub total_unlocked: u32,
    pub total_lock_candidates: u32,
    pub total_sell_candidates: u32,
    pub anomaly_below_target_count: usize,
    pub anomaly_all_unlocked_count: usize,
    pub unknown_skipped_count: u32,
    pub items: Vec<AssetDuplicateStat>,
}
