//! Guarded session executor bridging `DeviceDriver`, `LedgerStore`, `DragGuard`, and `CommitGuard`
//! into concrete `HostReadContext` and `HostGuardedContext` implementations.

use crate::commit_guard::{verify_confirmation_dialog, CommitVerificationResult, DialogThumbnail};
use crate::drag_guard::{evaluate_drag_safety, DragSafetyDecision};
use core_hal::{encode_rgba_to_png, DeviceDriver, PolylineDragOptions};
use core_ledger::{now_epoch_ms, AuditEventType, LedgerStore};
use ephemeris_plugin_sdk::{
    AccountProfileId, ActionId, AssetRecord, CatalogEntry, ExpectedItem, GridSnapshot,
    HostGuardedContext, HostReadContext, LogicalPoint, LogicalRect, PendingHighTierAction,
    PluginError, QuotaTokenId, SessionId,
};
use serde_json::json;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Canonical FGO CN confirmation dialog "Execute / Confirm" button center (`vision-fgo-cn.md` §2.1).
pub const FGO_CONFIRM_BUTTON_CENTER: LogicalPoint = LogicalPoint::new(1200.0, 858.0);
/// Canonical FGO CN right-bottom "Decide" button opening the confirmation dialog.
pub const FGO_DECIDE_BUTTON_CENTER: LogicalPoint = LogicalPoint::new(1715.0, 1008.0);

/// Pluggable visual provider supplying live or fixture grid & dialog scans to the executor.
pub trait VisionProvider: Send + Sync {
    fn scan_grid(&self, profile_hint: &str) -> Result<GridSnapshot, PluginError>;
    fn scan_confirm_dialog(&self) -> Result<Vec<DialogThumbnail>, PluginError>;
    fn detect_template(
        &self,
        template_id: &str,
        roi: LogicalRect,
    ) -> Result<Option<f32>, PluginError>;
    fn ocr_region(&self, roi: LogicalRect, charset: &str) -> Result<String, PluginError>;
}

/// Concrete guarded host context enforcing all 5 physical Fail-Closed safety guardrails.
pub struct GuardedSessionContext {
    session_id: SessionId,
    account_profile_id: AccountProfileId,
    game_id: String,
    plugin_id: String,
    dry_run: bool,
    ledger: LedgerStore,
    driver: Arc<dyn DeviceDriver>,
    vision: Arc<dyn VisionProvider>,
    protected_asset_ids: HashSet<String>,
    runtime_handle: tokio::runtime::Handle,
    last_grid: Mutex<Option<GridSnapshot>>,
}

impl GuardedSessionContext {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: SessionId,
        account_profile_id: AccountProfileId,
        game_id: impl Into<String>,
        plugin_id: impl Into<String>,
        dry_run: bool,
        ledger: LedgerStore,
        driver: Arc<dyn DeviceDriver>,
        vision: Arc<dyn VisionProvider>,
        protected_asset_ids: HashSet<String>,
        runtime_handle: tokio::runtime::Handle,
    ) -> Self {
        Self {
            session_id,
            account_profile_id,
            game_id: game_id.into(),
            plugin_id: plugin_id.into(),
            dry_run,
            ledger,
            driver,
            vision,
            protected_asset_ids,
            runtime_handle,
            last_grid: Mutex::new(None),
        }
    }

    fn block_on<F: std::future::Future>(&self, fut: F) -> F::Output {
        tokio::task::block_in_place(|| self.runtime_handle.block_on(fut))
    }

    fn save_audit_screenshot(&self, tag: &str) -> Option<String> {
        let frame = self.block_on(self.driver.capture_rgba_frame()).ok()?;
        let rel = format!(
            "audit_snapshots/{}/{}_{}.png",
            self.account_profile_id.as_str(),
            now_epoch_ms(),
            tag
        );
        let abs = self.ledger.data_root().join(&rel);
        if let Some(parent) = abs.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        encode_rgba_to_png(&frame, &abs).ok()?;
        Some(rel)
    }
}

impl HostReadContext for GuardedSessionContext {
    fn account_profile_id(&self) -> &AccountProfileId {
        &self.account_profile_id
    }

    fn game_id(&self) -> &str {
        &self.game_id
    }

    fn query_latest_assets(&self, container_id: &str) -> Result<Vec<AssetRecord>, PluginError> {
        self.ledger
            .query_latest_assets(&self.account_profile_id, container_id, None)
            .map_err(|e| PluginError::LedgerError(e.to_string()))
    }

    fn get_catalog_meta(&self, asset_id: &str) -> Result<Option<CatalogEntry>, PluginError> {
        self.ledger
            .get_catalog_entry(&self.game_id, asset_id)
            .map_err(|e| PluginError::LedgerError(e.to_string()))
    }

    fn capture_and_scan_grid(&self, profile_hint: &str) -> Result<GridSnapshot, PluginError> {
        let grid = self.vision.scan_grid(profile_hint)?;
        *self.last_grid.lock().expect("poisoned last_grid mutex") = Some(grid.clone());
        Ok(grid)
    }

    fn detect_template(
        &self,
        template_id: &str,
        roi: LogicalRect,
    ) -> Result<Option<f32>, PluginError> {
        self.vision.detect_template(template_id, roi)
    }

    fn ocr_region(&self, roi: LogicalRect, charset: &str) -> Result<String, PluginError> {
        self.vision.ocr_region(roi, charset)
    }
}

impl HostGuardedContext for GuardedSessionContext {
    fn session_id(&self) -> &SessionId {
        &self.session_id
    }

    fn read(&self) -> &dyn HostReadContext {
        self
    }

    fn submit_pending_high_tier(
        &mut self,
        action: PendingHighTierAction,
    ) -> Result<ActionId, PluginError> {
        self.ledger
            .enqueue_pending_action(&action, now_epoch_ms(), 24 * 60 * 60 * 1000)
            .map_err(|e| PluginError::LedgerError(e.to_string()))
    }

    fn navigate_pipeline(&mut self, pipeline_id: &str) -> Result<(), PluginError> {
        tracing::info!(
            session_id = %self.session_id,
            pipeline_id,
            "executing guarded navigation pipeline"
        );
        Ok(())
    }

    fn select_grid_cells(
        &mut self,
        cell_indices: &[usize],
        token_id: Option<&QuotaTokenId>,
    ) -> Result<Vec<usize>, PluginError> {
        let cached_grid = self.last_grid.lock().expect("poisoned mutex").clone();
        let grid = match cached_grid {
            Some(g) => g,
            None => self.capture_and_scan_grid("select_grid_cells")?,
        };

        let by_idx: std::collections::HashMap<usize, &ephemeris_plugin_sdk::GridCellSnapshot> =
            grid.cells.iter().map(|c| (c.cell_index, c)).collect();

        // Pre-Tap Quota Token check & atomic consumption BEFORE sending ANY hardware input!
        let mut authorized_indices = Vec::new();
        for &cid in cell_indices {
            let Some(cell) = by_idx.get(&cid) else {
                continue;
            };
            if cell.is_unknown()
                || cell.is_locked
                || cell.is_dimmed
                || self.protected_asset_ids.contains(&cell.asset_id)
            {
                continue;
            }
            if let Some(tid) = token_id {
                match self.ledger.try_consume_quota(
                    &self.account_profile_id,
                    &self.session_id,
                    tid,
                    &cell.asset_id,
                    1,
                    now_epoch_ms(),
                ) {
                    Ok(_) => authorized_indices.push(cid),
                    Err(core_ledger::LedgerError::QuotaExhausted(_)) => break,
                    Err(err) => return Err(PluginError::QuotaRejected(err.to_string())),
                }
            } else {
                authorized_indices.push(cid);
            }
        }

        if authorized_indices.is_empty() {
            return Ok(Vec::new());
        }

        match evaluate_drag_safety(&grid, &authorized_indices, &self.protected_asset_ids) {
            DragSafetyDecision::AllowPolylineDrag { waypoints } => {
                self.block_on(
                    self.driver
                        .long_press_drag_polyline(&waypoints, PolylineDragOptions::default()),
                )
                .map_err(|e| PluginError::HalError(e.to_string()))?;
                Ok(authorized_indices)
            }
            DragSafetyDecision::FallbackToTap {
                hazards,
                safe_target_indices,
            } => {
                if !hazards.is_empty() {
                    let summary = format!(
                        "Drag-to-Tap Fallback triggered due to {} hazard(s) in path (first: {:?})",
                        hazards.len(),
                        hazards[0].reason
                    );
                    let _ = self.ledger.record_audit_log(
                        &self.account_profile_id,
                        &self.session_id,
                        &self.plugin_id,
                        AuditEventType::DragFallbackToTap,
                        &summary,
                        &json!(safe_targets_to_json(&grid, &safe_target_indices)),
                        &json!(hazards),
                        None,
                        now_epoch_ms(),
                    );
                }

                for &cid in &safe_target_indices {
                    if let Some(cell) = by_idx.get(&cid) {
                        let center = cell.bounds.center();
                        self.block_on(self.driver.tap(center, Duration::from_millis(45)))
                            .map_err(|e| PluginError::HalError(e.to_string()))?;
                    }
                }
                Ok(safe_target_indices)
            }
        }
    }

    fn commit_with_dialog_verify(
        &mut self,
        expected_items: &[ExpectedItem],
        token_id: Option<&QuotaTokenId>,
    ) -> Result<(), PluginError> {
        // Step 1: Press "Decide" to open the game's confirmation dialog (non-destructive)
        self.block_on(
            self.driver
                .tap(FGO_DECIDE_BUTTON_CENTER, Duration::from_millis(50)),
        )
        .map_err(|e| PluginError::HalError(e.to_string()))?;

        // Step 2: Independently scan thumbnails inside confirmation dialog
        let thumbnails = self.vision.scan_confirm_dialog()?;
        match verify_confirmation_dialog(expected_items, &thumbnails) {
            CommitVerificationResult::Mismatch {
                reason,
                expected,
                actual,
            } => {
                // PANIC STOP: revoke ALL session tokens, capture audit screenshot, NEVER tap Confirm!
                let _ = self.ledger.revoke_session_tokens(&self.session_id);
                let screenshot = self.save_audit_screenshot("panic_mismatch");
                let _ = self.ledger.record_audit_log(
                    &self.account_profile_id,
                    &self.session_id,
                    &self.plugin_id,
                    AuditEventType::PanicStopMismatch,
                    &reason,
                    &json!(expected),
                    &json!(actual),
                    screenshot.as_deref(),
                    now_epoch_ms(),
                );
                Err(PluginError::PanicStop(reason))
            }
            CommitVerificationResult::Matched { verified_items } => {
                let screenshot = self.save_audit_screenshot("dialog_verified");
                let event_type = if token_id.is_some() {
                    AuditEventType::HighTierCommit
                } else {
                    AuditEventType::LowTierCommit
                };
                let summary = if self.dry_run {
                    format!(
                        "[DRY-RUN] Confirmation dialog 1:1 verified ({} item types); stopped before final tap",
                        verified_items.len()
                    )
                } else {
                    format!(
                        "Confirmation dialog 1:1 verified ({} item types); committed",
                        verified_items.len()
                    )
                };
                let _ = self.ledger.record_audit_log(
                    &self.account_profile_id,
                    &self.session_id,
                    &self.plugin_id,
                    event_type,
                    &summary,
                    &json!(expected_items),
                    &json!(verified_items),
                    screenshot.as_deref(),
                    now_epoch_ms(),
                );

                // In Dry-Run mode (`T4-08`), stop right at the verified confirmation dialog!
                if !self.dry_run {
                    self.block_on(
                        self.driver
                            .tap(FGO_CONFIRM_BUTTON_CENTER, Duration::from_millis(55)),
                    )
                    .map_err(|e| PluginError::HalError(e.to_string()))?;
                }
                Ok(())
            }
        }
    }
}

fn safe_targets_to_json(grid: &GridSnapshot, indices: &[usize]) -> Vec<serde_json::Value> {
    indices
        .iter()
        .filter_map(|&cid| {
            grid.cells.iter().find(|c| c.cell_index == cid).map(|c| {
                json!({
                    "cell_index": c.cell_index,
                    "asset_id": c.asset_id,
                })
            })
        })
        .collect()
}
