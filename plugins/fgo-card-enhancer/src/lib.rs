//! FGO CN Card Enhancer plugin (`T4-01`..`T4-05`).
//!
//! - Tier-1 Automatic (`LowTierPlan`): anti-overflow EXP ember feeding, normal-material
//!   ascension, `1★~3★` regular servant NP5 upgrade (skips FP-rare), `1★~2★` CE bomb crafting,
//!   and `3★` regular CE MLB.
//! - Tier-2 Explicit Confirm (`PendingHighTierAction`): `4★/5★` duplicate servant NP upgrade,
//!   `4★/5★` CE MLB, and Holy Grail / Crystallized Lore / 4★ Fou usage.

pub mod ce_bomb;
pub mod exp_calc;

use ce_bomb::{
    has_clairvoyance_protection, plan_next_ce_bomb_stage, CeBombStage, ThreeStarCeRoute,
};
use ephemeris_plugin_sdk::{
    ApprovedStep, AssetRecord, CatalogEntry, EphemerisPlugin, ExecutionPlan, ExpectedItem,
    HighTierActionType, HostGuardedContext, HostReadContext, LowTierPlan, PendingHighTierAction,
    PlannedStep, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

pub const PLUGIN_ID: &str = "fgo-card-enhancer";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnhancerConfig {
    #[serde(default = "default_true")]
    pub enable_low_star_np5: bool,
    #[serde(default = "default_true")]
    pub enable_ce_bomb: bool,
    #[serde(default)]
    pub three_star_ce_route: ThreeStarCeRoute,
    #[serde(default = "default_true")]
    pub propose_high_star_np_upgrade: bool,
    #[serde(default = "default_true")]
    pub propose_high_star_ce_mlb: bool,
}

fn default_true() -> bool {
    true
}

impl Default for EnhancerConfig {
    fn default() -> Self {
        Self {
            enable_low_star_np5: true,
            enable_ce_bomb: true,
            three_star_ce_route: ThreeStarCeRoute::FeedCeBomb,
            propose_high_star_np_upgrade: true,
            propose_high_star_ce_mlb: true,
        }
    }
}

pub struct FgoCardEnhancerPlugin {
    manifest: PluginManifest,
    config: EnhancerConfig,
}

impl Default for FgoCardEnhancerPlugin {
    fn default() -> Self {
        Self::new(EnhancerConfig::default())
    }
}

impl FgoCardEnhancerPlugin {
    pub fn new(config: EnhancerConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.into(),
                name: "FGO 强化与搓小丸子".into(),
                version: "1.0.0".into(),
                kind: PluginKind::Feature,
                game_id: "game-fgo-cn".into(),
                min_core_version: "0.5.0".into(),
                requires: vec![
                    "game-fgo-cn >= 1.0.0".into(),
                    "fgo-inventory-scanner >= 1.0.0".into(),
                ],
                author: "Ephemeris Official".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
                    memory_limit_mb: 64,
                    fuel_per_tick: 5_000_000,
                },
                permissions: PluginPermissions {
                    vision_read: true,
                    ledger_read: true,
                    ledger_submit_pending: true,
                    hal_guarded_input: true,
                },
            },
            config,
        }
    }
}

impl EphemerisPlugin for FgoCardEnhancerPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let _: EnhancerConfig = serde_json::from_value(config.clone())
            .map_err(|e| PluginError::InvalidConfig(e.to_string()))?;
        Ok(())
    }

    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let inventory = ctx.query_latest_assets("inventory")?;
        let mut catalog: HashMap<String, CatalogEntry> = HashMap::new();
        for rec in &inventory {
            if !catalog.contains_key(&rec.asset_id) {
                if let Some(meta) = ctx.get_catalog_meta(&rec.asset_id)? {
                    catalog.insert(rec.asset_id.clone(), meta);
                }
            }
        }

        let mut low_steps = Vec::new();
        let mut pending_high = Vec::new();

        // 1. Group servants by asset_id for NP upgrade planning
        let mut svt_groups: HashMap<String, Vec<&AssetRecord>> = HashMap::new();
        for rec in &inventory {
            if rec.asset_category == "servant"
                && rec.asset_id != ephemeris_plugin_sdk::UNKNOWN_ASSET_ID
                && rec.confidence >= ephemeris_plugin_sdk::FAIL_CLOSED_MIN_CONFIDENCE
            {
                svt_groups
                    .entry(rec.asset_id.clone())
                    .or_default()
                    .push(rec);
            }
        }

        for (asset_id, group) in &svt_groups {
            let meta = catalog.get(asset_id);
            let is_fp_rare = meta.map(|m| m.hard_protected).unwrap_or(true);
            let locked_base = group.iter().find(|r| r.is_locked);
            let unlocked_dupes: Vec<_> = group
                .iter()
                .filter(|r| !r.is_fail_closed_protected())
                .collect();

            let Some(base) = locked_base else { continue };
            let cur_np = base
                .attrs_json
                .get("np_level")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u8;
            if cur_np >= 5 || unlocked_dupes.is_empty() {
                continue;
            }
            let needed = (5 - cur_np) as u32;
            let feed_qty = (unlocked_dupes.len() as u32).min(needed);

            if base.rarity <= 3 && self.config.enable_low_star_np5 && !is_fp_rare {
                // Tier-1 automatic: 1★~3★ regular servant NP5 upgrade
                low_steps.push(PlannedStep {
                    step_id: format!("low_np_upgrade_{asset_id}"),
                    description: format!(
                        "自动升宝 {asset_id}（当前 NP{cur_np} -> 消耗 {feed_qty} 张）"
                    ),
                    payload: json!({
                        "tier": "low",
                        "kind": "np_upgrade",
                        "asset_id": asset_id,
                        "qty": feed_qty,
                    }),
                });
            } else if base.rarity >= 4 && self.config.propose_high_star_np_upgrade {
                // Tier-2 explicit confirm ONLY: 4★/5★ servant NP upgrade
                pending_high.push(PendingHighTierAction {
                    action_id: None,
                    account_profile_id: ctx.account_profile_id().clone(),
                    game_id: ctx.game_id().to_owned(),
                    plugin_id: PLUGIN_ID.into(),
                    action_type: HighTierActionType::HighStarNpUpgrade,
                    asset_id: asset_id.clone(),
                    planned_qty: feed_qty,
                    evidence_json: json!({
                        "base_np_level": cur_np,
                        "unlocked_duplicates": unlocked_dupes.len(),
                        "rarity": base.rarity,
                    }),
                    snapshot_guard_ids: vec![base.snapshot_id.clone()],
                });
            }
        }

        // 2. Group CEs by asset_id for 3★ automatic MLB vs 4★/5★ Tier-2 MLB proposals
        let mut ce_groups: HashMap<String, Vec<&AssetRecord>> = HashMap::new();
        for rec in &inventory {
            if rec.asset_category == "craft_essence"
                && rec.asset_id != ephemeris_plugin_sdk::UNKNOWN_ASSET_ID
                && rec.confidence >= ephemeris_plugin_sdk::FAIL_CLOSED_MIN_CONFIDENCE
            {
                ce_groups.entry(rec.asset_id.clone()).or_default().push(rec);
            }
        }

        for (asset_id, group) in &ce_groups {
            let meta = catalog.get(asset_id);
            let unlocked: Vec<_> = group
                .iter()
                .filter(|r| !r.is_fail_closed_protected())
                .collect();
            let locked_non_mlb = group.iter().find(|r| {
                r.is_locked
                    && !r
                        .attrs_json
                        .get("is_mlb")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
            });

            if let Some(base) = locked_non_mlb {
                if unlocked.len() >= 4 {
                    if base.rarity == 3 && !has_clairvoyance_protection(meta) {
                        low_steps.push(PlannedStep {
                            step_id: format!("low_ce_mlb_{asset_id}"),
                            description: format!("3★ 普通礼装自动满破 {asset_id}"),
                            payload: json!({
                                "tier": "low",
                                "kind": "ce_mlb",
                                "asset_id": asset_id,
                                "qty": 4,
                            }),
                        });
                    } else if base.rarity >= 4 && self.config.propose_high_star_ce_mlb {
                        pending_high.push(PendingHighTierAction {
                            action_id: None,
                            account_profile_id: ctx.account_profile_id().clone(),
                            game_id: ctx.game_id().to_owned(),
                            plugin_id: PLUGIN_ID.into(),
                            action_type: HighTierActionType::HighStarCeMlb,
                            asset_id: asset_id.clone(),
                            planned_qty: 4,
                            evidence_json: json!({
                                "rarity": base.rarity,
                                "unlocked_copies": unlocked.len(),
                            }),
                            snapshot_guard_ids: vec![base.snapshot_id.clone()],
                        });
                    }
                }
            }
        }

        // 3. Low-star CE Bomb pipeline (`T4-03`)
        if self.config.enable_ce_bomb {
            let stage =
                plan_next_ce_bomb_stage(&inventory, &catalog, self.config.three_star_ce_route);
            if !matches!(stage, CeBombStage::NoEligibleBaseOrFodder) {
                low_steps.push(PlannedStep {
                    step_id: "ce_bomb_step".into(),
                    description: format!("低星礼装搓小丸子推进：{stage:?}"),
                    payload: json!({
                        "tier": "low",
                        "kind": "ce_bomb",
                        "stage": stage,
                    }),
                });
            }
        }

        Ok(ExecutionPlan {
            low_tier: LowTierPlan { steps: low_steps },
            pending_high_tier: pending_high,
        })
    }

    fn execute_step(
        &self,
        ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError> {
        let tier = step
            .step
            .payload
            .get("tier")
            .and_then(|v| v.as_str())
            .unwrap_or("high");
        if tier == "high" && step.quota_token_id.is_none() {
            return Err(PluginError::QuotaRejected(
                "Tier-2 enhancement requires an approved QuotaToken".into(),
            ));
        }

        ctx.navigate_pipeline("fgo_cn_enhance_entry")?;
        if let (Some(asset_id), Some(qty)) = (
            step.step.payload.get("asset_id").and_then(|v| v.as_str()),
            step.step.payload.get("qty").and_then(|v| v.as_u64()),
        ) {
            ctx.commit_with_dialog_verify(
                &[ExpectedItem {
                    asset_id: asset_id.to_owned(),
                    qty: qty as u32,
                }],
                step.quota_token_id.as_ref(),
            )?;
            return Ok(StepOutcome::Completed {
                summary: format!(
                    "强化步骤 {} 复核完成（dry_run={}）",
                    step.step.step_id, step.dry_run
                ),
                processed_count: qty as u32,
            });
        }

        Ok(StepOutcome::Completed {
            summary: format!("执行强化步骤 {}", step.step.step_id),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exp_calc::{
        check_servant_ascension, cumulative_exp_for_level, plan_ember_feed_batch, EmberInventory,
    };
    use ephemeris_plugin_sdk::{AccountProfileId, GridSnapshot, LogicalRect};

    struct MockReadCtx {
        assets: Vec<AssetRecord>,
        catalog: HashMap<String, CatalogEntry>,
    }

    impl HostReadContext for MockReadCtx {
        fn account_profile_id(&self) -> &AccountProfileId {
            static ACC: std::sync::OnceLock<AccountProfileId> = std::sync::OnceLock::new();
            ACC.get_or_init(|| AccountProfileId::new("acc-1"))
        }
        fn game_id(&self) -> &str {
            "game-fgo-cn"
        }
        fn query_latest_assets(
            &self,
            _container_id: &str,
        ) -> Result<Vec<AssetRecord>, PluginError> {
            Ok(self.assets.clone())
        }
        fn get_catalog_meta(&self, asset_id: &str) -> Result<Option<CatalogEntry>, PluginError> {
            Ok(self.catalog.get(asset_id).cloned())
        }
        fn capture_and_scan_grid(&self, _hint: &str) -> Result<GridSnapshot, PluginError> {
            Ok(GridSnapshot {
                cols: 0,
                rows: 0,
                cells: vec![],
            })
        }
        fn detect_template(&self, _t: &str, _r: LogicalRect) -> Result<Option<f32>, PluginError> {
            Ok(None)
        }
        fn ocr_region(&self, _r: LogicalRect, _c: &str) -> Result<String, PluginError> {
            Ok(String::new())
        }
    }

    #[test]
    fn ember_calculator_handles_same_class_bonus_and_great_success_split() {
        let stock = EmberInventory {
            blaze5_same: 20,
            gold4_same: 50,
            gold4_other: 20,
            silver3_same: 20,
            silver3_other: 20,
            bronze_other: 20,
        };
        let batch = plan_ember_feed_batch(1, 0, 50, &stock, true);
        assert!(batch.conservative_split_for_great_success);
        assert!(batch.total_cards <= 20);
        assert!(batch.estimated_exp_gain <= batch.remaining_exp_needed);

        // Final stretch close to cap with conservative=false finishes cleanly with minimal overflow
        let almost_90 = cumulative_exp_for_level(90) - 35_000;
        let finish = plan_ember_feed_batch(89, almost_90, 90, &stock, false);
        assert!(finish.estimated_exp_gain >= 35_000);
        assert!(finish.estimated_overflow_exp < 10_000);

        // Ascension check distinguishes normal ascension vs grail confirmation
        assert!(check_servant_ascension(5, 50, 0).can_auto_ascend);
        assert!(check_servant_ascension(5, 90, 4).requires_grail_confirm);
    }

    #[test]
    fn enhancer_splits_low_star_auto_np5_vs_high_star_pending_and_skips_fp_rare() {
        let acc = AccountProfileId::new("acc-1");
        let rec =
            |id: &str, cat: &str, rarity: u8, locked: bool, attrs: serde_json::Value| AssetRecord {
                instance_uid: "u".into(),
                snapshot_id: "s1".into(),
                account_profile_id: acc.clone(),
                game_id: "game-fgo-cn".into(),
                container_id: "inventory".into(),
                asset_id: id.into(),
                asset_category: cat.into(),
                rarity,
                is_locked: locked,
                confidence: 0.999,
                grid_order_index: 0,
                attrs_json: attrs,
                captured_at: 1000,
            };

        let mut catalog = HashMap::new();
        catalog.insert(
            "svt:300100".into(),
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "svt:300100".into(),
                asset_category: "servant".into(),
                rarity: 3,
                display_name: "库·丘林".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({}),
                pack_version: "v1".into(),
            },
        );
        catalog.insert(
            "svt:1100500".into(), // FP-rare Angra Mainyu -> MUST BE SKIPPED!
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "svt:1100500".into(),
                asset_category: "servant".into(),
                rarity: 1,
                display_name: "安哥拉曼纽".into(),
                icon_hash: "h".into(),
                hard_protected: true,
                protection_reason: Some("FP rare".into()),
                meta_json: json!({}),
                pack_version: "v1".into(),
            },
        );
        catalog.insert(
            "svt:100100".into(), // 5★ -> MUST go to pending_high_tier!
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "svt:100100".into(),
                asset_category: "servant".into(),
                rarity: 5,
                display_name: "阿尔托莉雅".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({}),
                pack_version: "v1".into(),
            },
        );

        let ctx = MockReadCtx {
            assets: vec![
                rec("svt:300100", "servant", 3, true, json!({"np_level": 3})),
                rec("svt:300100", "servant", 3, false, json!({"np_level": 1})),
                rec("svt:1100500", "servant", 1, true, json!({"np_level": 1})),
                rec("svt:1100500", "servant", 1, false, json!({"np_level": 1})),
                rec("svt:100100", "servant", 5, true, json!({"np_level": 2})),
                rec("svt:100100", "servant", 5, false, json!({"np_level": 1})),
            ],
            catalog,
        };

        let plugin = FgoCardEnhancerPlugin::default();
        let plan = plugin.plan(&ctx).unwrap();

        // Low-tier auto includes Cu Chulainn 3★, strictly excludes Angra Mainyu (FP rare) & Artoria 5★!
        assert!(plan
            .low_tier
            .steps
            .iter()
            .any(|s| s.step_id == "low_np_upgrade_svt:300100"));
        assert!(!plan
            .low_tier
            .steps
            .iter()
            .any(|s| s.step_id.contains("1100500") || s.step_id.contains("100100")));

        // High-tier pending includes Artoria 5★ NP upgrade awaiting explicit user approval!
        assert_eq!(plan.pending_high_tier.len(), 1);
        assert_eq!(plan.pending_high_tier[0].asset_id, "svt:100100");
        assert_eq!(
            plan.pending_high_tier[0].action_type,
            HighTierActionType::HighStarNpUpgrade
        );
    }
}
