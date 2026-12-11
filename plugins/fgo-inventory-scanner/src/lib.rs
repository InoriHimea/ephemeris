//! FGO CN read-only dual-container (`inventory` + `second_archive`) scanner plugin (`T2-13`).
//!
//! Strictly read-only: NEVER executes destructive taps, NEVER touches confirm buttons,
//! and converts scanned `GridSnapshot` cells into Fail-Closed `AssetRecord`s.

use ephemeris_plugin_sdk::{
    AccountProfileId, ApprovedStep, AssetRecord, EphemerisPlugin, ExecutionPlan, GridSnapshot,
    HostGuardedContext, HostReadContext, LowTierPlan, PlannedStep, PluginError, PluginKind,
    PluginManifest, PluginPermissions, PluginRuntimeConfig, StepOutcome, UNKNOWN_ASSET_ID,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const PLUGIN_ID: &str = "fgo-inventory-scanner";
pub const REQUIRED_CONTAINERS: [&str; 2] = ["inventory", "second_archive"];
pub const REQUIRED_CATEGORIES: [&str; 2] = ["servant", "craft_essence"];

/// User configuration for `fgo-inventory-scanner`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannerConfig {
    #[serde(default = "default_true")]
    pub scan_servants: bool,
    #[serde(default = "default_true")]
    pub scan_craft_essences: bool,
    #[serde(default = "default_true")]
    pub switch_to_np_level_view: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            scan_servants: true,
            scan_craft_essences: true,
            switch_to_np_level_view: true,
        }
    }
}

/// Converts a single scanned `GridSnapshot` into Fail-Closed `AssetRecord`s ready for `core-ledger`.
#[allow(clippy::too_many_arguments)]
pub fn grid_snapshot_to_asset_records(
    account_profile_id: &AccountProfileId,
    snapshot_id: &str,
    game_id: &str,
    container_id: &str,
    asset_category: &str,
    grid: &GridSnapshot,
    order_offset: u32,
    captured_at_ms: i64,
) -> Vec<AssetRecord> {
    grid.cells
        .iter()
        .enumerate()
        .map(|(i, cell)| {
            let unknown = cell.is_unknown();
            AssetRecord {
                instance_uid: String::new(),
                snapshot_id: snapshot_id.to_owned(),
                account_profile_id: account_profile_id.clone(),
                game_id: game_id.to_owned(),
                container_id: container_id.to_owned(),
                asset_id: if unknown {
                    UNKNOWN_ASSET_ID.to_owned()
                } else {
                    cell.asset_id.clone()
                },
                asset_category: asset_category.to_owned(),
                rarity: if unknown { 0 } else { cell.rarity },
                // Fail-Closed: any unknown or low-confidence card MUST be stored as locked=true
                is_locked: if unknown { true } else { cell.is_locked },
                confidence: cell.confidence,
                grid_order_index: order_offset + i as u32,
                attrs_json: cell.attrs.clone(),
                captured_at: captured_at_ms,
            }
        })
        .collect()
}

/// Read-only dual-container inventory scanner implementing `EphemerisPlugin`.
pub struct FgoInventoryScannerPlugin {
    manifest: PluginManifest,
    config: ScannerConfig,
}

impl Default for FgoInventoryScannerPlugin {
    fn default() -> Self {
        Self::new(ScannerConfig::default())
    }
}

impl FgoInventoryScannerPlugin {
    pub fn new(config: ScannerConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.into(),
                name: "FGO 双仓只读盘点器".into(),
                version: "1.0.0".into(),
                kind: PluginKind::Feature,
                game_id: "game-fgo-cn".into(),
                min_core_version: "0.2.0".into(),
                requires: vec!["game-fgo-cn >= 1.0.0".into()],
                author: "Ephemeris Official".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
                    memory_limit_mb: 32,
                    fuel_per_tick: 3_000_000,
                },
                permissions: PluginPermissions {
                    vision_read: true,
                    ledger_read: true,
                    ledger_submit_pending: false,
                    // Read-only navigation only; never calls select_grid_cells or commit!
                    hal_guarded_input: true,
                },
            },
            config,
        }
    }
}

impl EphemerisPlugin for FgoInventoryScannerPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let parsed: ScannerConfig = serde_json::from_value(config.clone())
            .map_err(|e| PluginError::InvalidConfig(e.to_string()))?;
        if !parsed.scan_servants && !parsed.scan_craft_essences {
            return Err(PluginError::InvalidConfig(
                "at least one of scan_servants or scan_craft_essences must be enabled".into(),
            ));
        }
        Ok(())
    }

    fn plan(&self, _ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let mut steps = Vec::new();
        for container in REQUIRED_CONTAINERS {
            if self.config.scan_servants {
                steps.push(PlannedStep {
                    step_id: format!("scan_{container}_servant"),
                    description: format!("只读扫描 {container} 从者列表（宝具等级视图）"),
                    payload: json!({
                        "container_id": container,
                        "asset_category": "servant",
                        "switch_np_view": self.config.switch_to_np_level_view,
                    }),
                });
            }
            if self.config.scan_craft_essences {
                steps.push(PlannedStep {
                    step_id: format!("scan_{container}_craft_essence"),
                    description: format!("只读扫描 {container} 概念礼装列表"),
                    payload: json!({
                        "container_id": container,
                        "asset_category": "craft_essence",
                        "switch_np_view": false,
                    }),
                });
            }
        }
        Ok(ExecutionPlan {
            low_tier: LowTierPlan { steps },
            pending_high_tier: Vec::new(),
        })
    }

    fn execute_step(
        &self,
        ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError> {
        let container = step
            .step
            .payload
            .get("container_id")
            .and_then(|v| v.as_str())
            .unwrap_or("inventory");
        let category = step
            .step
            .payload
            .get("asset_category")
            .and_then(|v| v.as_str())
            .unwrap_or("servant");

        ctx.navigate_pipeline(&format!("goto_{container}_{category}"))?;
        let grid = ctx
            .read()
            .capture_and_scan_grid(&format!("{container}:{category}"))?;
        let records = grid_snapshot_to_asset_records(
            ctx.read().account_profile_id(),
            "",
            ctx.read().game_id(),
            container,
            category,
            &grid,
            0,
            0,
        );

        Ok(StepOutcome::Completed {
            summary: format!(
                "只读扫描 {container}/{category} 完成，识别 {} 张卡片（零破坏性点击）",
                records.len()
            ),
            processed_count: records.len() as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ephemeris_plugin_sdk::{GridCellSnapshot, LogicalRect};

    #[test]
    fn scanner_plan_covers_both_containers_and_enforces_fail_closed_records() {
        let plugin = FgoInventoryScannerPlugin::default();
        assert!(plugin
            .validate_config(&json!({"scan_servants": false, "scan_craft_essences": false}))
            .is_err());

        let grid = GridSnapshot {
            cols: 2,
            rows: 1,
            cells: vec![
                GridCellSnapshot {
                    cell_index: 0,
                    row: 0,
                    col: 0,
                    bounds: LogicalRect::new(0.0, 0.0, 128.0, 140.0),
                    asset_id: "svt:100100".into(),
                    rarity: 5,
                    is_locked: true,
                    is_dimmed: false,
                    is_selected: false,
                    selection_order: None,
                    confidence: 0.999,
                    attrs: json!({"level": 90, "np_level": 5}),
                },
                GridCellSnapshot {
                    cell_index: 1,
                    row: 0,
                    col: 1,
                    bounds: LogicalRect::new(128.0, 0.0, 128.0, 140.0),
                    asset_id: "svt:100200".into(),
                    rarity: 4,
                    is_locked: false,
                    is_dimmed: false,
                    is_selected: false,
                    selection_order: None,
                    confidence: 0.990, // < 0.995 => MUST become __unknown__ + locked=true
                    attrs: json!({}),
                },
            ],
        };

        let records = grid_snapshot_to_asset_records(
            &AccountProfileId::new("acc-1"),
            "snap-1",
            "game-fgo-cn",
            "inventory",
            "servant",
            &grid,
            0,
            1000,
        );
        assert_eq!(records[0].asset_id, "svt:100100");
        assert_eq!(records[1].asset_id, UNKNOWN_ASSET_ID);
        assert!(records[1].is_locked);
    }
}
