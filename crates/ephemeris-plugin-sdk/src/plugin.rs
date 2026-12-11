//! Unified plugin trait and capability-restricted Host ABI contracts.
//!
//! Security boundary (`ipc-and-plugin-abi.md` §4.2):
//! Neither `HostReadContext` nor `HostGuardedContext` exposes `unlock_asset`,
//! `raw_unverified_confirm_tap`, `fs_open`, or `net_connect`.

use crate::types::{
    AccountProfileId, ActionId, ApprovedStep, AssetRecord, CatalogEntry, ExecutionPlan,
    ExpectedItem, GridSnapshot, LogicalRect, PendingHighTierAction, PluginManifest, QuotaTokenId,
    SessionId, StepOutcome,
};
use thiserror::Error;

/// Errors returned across the plugin / host boundary.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PluginError {
    #[error("invalid plugin configuration: {0}")]
    InvalidConfig(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("quota rejected: {0}")]
    QuotaRejected(String),
    #[error("visual recognition failed: {0}")]
    VisionError(String),
    #[error("ledger query failed: {0}")]
    LedgerError(String),
    #[error("guarded HAL action failed: {0}")]
    HalError(String),
    #[error("panic stop triggered: {0}")]
    PanicStop(String),
    #[error("internal plugin error: {0}")]
    Internal(String),
}

/// Read-only host context supplied during planning (`EphemerisPlugin::plan`)
/// and accessible via `HostGuardedContext::read()`.
pub trait HostReadContext: Send + Sync {
    /// Active account profile partition ID. All ledger queries are strictly scoped to this ID.
    fn account_profile_id(&self) -> &AccountProfileId;

    /// Active game base identifier (e.g. `"game-fgo-cn"`).
    fn game_id(&self) -> &str;

    /// Queries the latest `COMPLETED` snapshot's assets for `container_id`
    /// under the current `account_profile_id`.
    fn query_latest_assets(&self, container_id: &str) -> Result<Vec<AssetRecord>, PluginError>;

    /// Looks up static catalog metadata for `asset_id` within the current `game_id`.
    fn get_catalog_meta(&self, asset_id: &str) -> Result<Option<CatalogEntry>, PluginError>;

    /// Captures the current screen and returns a Fail-Closed grid snapshot.
    /// Any cell with confidence `< 0.995` is forcibly marked `asset_id = "__unknown__"`
    /// and `is_locked = true` by the host.
    fn capture_and_scan_grid(&self, profile_hint: &str) -> Result<GridSnapshot, PluginError>;

    /// Matches a named template inside the given logical ROI, returning its confidence score.
    fn detect_template(
        &self,
        template_id: &str,
        roi: LogicalRect,
    ) -> Result<Option<f32>, PluginError>;

    /// Runs lightweight restricted-charset OCR over a logical ROI.
    fn ocr_region(&self, roi: LogicalRect, charset: &str) -> Result<String, PluginError>;
}

/// Guarded host context supplied during `EphemerisPlugin::execute_step`.
///
/// Physical safety guarantees enforced by the host implementation:
/// 1. `select_grid_cells` checks drag paths for any unlocked high-star, protected, or unknown card
///    and automatically executes Drag-to-Tap Fallback if needed;
/// 2. Each selected card atomically consumes 1 unit from `QuotaTokenId` when provided;
/// 3. `commit_with_dialog_verify` runs independent 1:1 thumbnail set equality (`Expected == Actual`)
///    on the final game confirmation dialog before committing, triggering Panic Stop on mismatch;
/// 4. **Permanently forbidden**: NO `unlock_asset`, NO `raw_unverified_confirm_tap`,
///    NO raw filesystem or network access.
pub trait HostGuardedContext: Send {
    /// Active execution session identifier.
    fn session_id(&self) -> &SessionId;

    /// Provides read-only visual and ledger access scoped to this session's account.
    fn read(&self) -> &dyn HostReadContext;

    /// Submits a high-tier action to `pending_high_tier_actions` for explicit user approval.
    /// Plugins cannot self-approve actions or mint `QuotaToken`s.
    fn submit_pending_high_tier(
        &mut self,
        action: PendingHighTierAction,
    ) -> Result<ActionId, PluginError>;

    /// Executes a declarative UI navigation pipeline defined in the plugin's `pipelines/`.
    fn navigate_pipeline(&mut self, pipeline_id: &str) -> Result<(), PluginError>;

    /// Selects target grid cells via the engine's Drag-to-Tap Fallback geometric guard
    /// and atomic Quota Token consumption. Returns the list of confirmed selected cell indices.
    fn select_grid_cells(
        &mut self,
        cell_indices: &[usize],
        token_id: Option<&QuotaTokenId>,
    ) -> Result<Vec<usize>, PluginError>;

    /// Performs Two-Stage Commit verification on the game's final confirmation dialog
    /// (`Expected == Actual` at confidence `>= 0.995`) before pressing confirm.
    fn commit_with_dialog_verify(
        &mut self,
        expected_items: &[ExpectedItem],
        token_id: Option<&QuotaTokenId>,
    ) -> Result<(), PluginError>;
}

/// Unified plugin contract implemented by both static Rust plugins (M1-M2)
/// and Wasmtime `.epkg` modules (M3+).
pub trait EphemerisPlugin: Send + Sync {
    /// Returns the plugin's static metadata and declared minimal capabilities.
    fn manifest(&self) -> &PluginManifest;

    /// Validates user-provided JSON configuration before session scheduling.
    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError>;

    /// Performs read-only planning against the account's dual-container ledger,
    /// producing automatic low-tier steps and high-tier actions awaiting user review.
    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError>;

    /// Executes a single approved step using the guarded host context.
    fn execute_step(
        &self,
        ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError>;
}
