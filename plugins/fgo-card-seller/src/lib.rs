//! FGO CN Tiered Card Seller plugin (`T4-06`, `T4-07`).
//!
//! Strictly enforces the two-tier safety constitution:
//! - **Tier-1 Automatic (`LowTierPlan`)**:
//!   - Bronze / Silver EXP embers (hard-protects `ce_exp` and keeps Gold EXP by default)
//!   - `1★~3★` regular overflow servants confirmed `NP5` across dual containers (hard-protects FP-rare)
//!   - Non-clairvoyance `3★` regular CEs ONLY when `burn_three_star_ces = true`
//! - **Tier-2 Explicit Confirmation (`PendingHighTierAction`)**:
//!   - `4★/5★` gacha NP5 overflow servants (verifies dual-container locked `NP5`, deducts extra
//!     copies `M`, and auto-excludes `burn_rare_prism == 0` welfare / evocation 4★ servants)
//!   - `4★` overflow CEs (verifies dual-container locked MLB count `>= N`, excludes bond /
//!     valentine / commemorative / Clairvoyance EX future 12-month event bonus CEs)
//!   - `5★` CEs (globally read-only protected by default; ONLY allows explicitly whitelisted IDs
//!     satisfying locked MLB count `>= N`, still requiring explicit user Tier-2 confirmation)

use ephemeris_plugin_sdk::{
    ApprovedStep, AssetRecord, CatalogEntry, EphemerisPlugin, ExecutionPlan, ExpectedItem,
    HighTierActionType, HostGuardedContext, HostReadContext, LowTierPlan, PendingHighTierAction,
    PlannedStep, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub const PLUGIN_ID: &str = "fgo-card-seller";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SellerConfig {
    #[serde(default = "default_true")]
    pub burn_bronze_silver_exp: bool,
    #[serde(default = "default_true")]
    pub keep_gold_exp: bool,
    #[serde(default = "default_true")]
    pub burn_low_star_np5_overflow: bool,
    #[serde(default)]
    pub burn_three_star_ces: bool,
    /// Required locked MLB copies `N` to retain before proposing `4★`/`5★` CE overflow burn.
    #[serde(default = "default_two")]
    pub keep_mlb_ce_copies: u32,
    /// Per-servant extra Lv.1/support copies `M` to keep (e.g. `{"svt:500800": 1}`).
    #[serde(default)]
    pub extra_servant_copies: HashMap<String, u32>,
    /// Explicit per-card whitelist for `5★` Craft Essences (all other `5★` CEs are read-only protected!).
    #[serde(default)]
    pub five_star_ce_whitelist: HashSet<String>,
}

fn default_true() -> bool {
    true
}

fn default_two() -> u32 {
    2
}

impl Default for SellerConfig {
    fn default() -> Self {
        Self {
            burn_bronze_silver_exp: true,
            keep_gold_exp: true,
            burn_low_star_np5_overflow: true,
            burn_three_star_ces: false,
            keep_mlb_ce_copies: 2,
            extra_servant_copies: HashMap::new(),
            five_star_ce_whitelist: HashSet::new(),
        }
    }
}

pub struct FgoCardSellerPlugin {
    manifest: PluginManifest,
    config: SellerConfig,
}

impl Default for FgoCardSellerPlugin {
    fn default() -> Self {
        Self::new(SellerConfig::default())
    }
}

impl FgoCardSellerPlugin {
    pub fn new(config: SellerConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.into(),
                name: "FGO 灵基变还安全清仓".into(),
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

    fn has_clairvoyance_bonus(meta: &CatalogEntry) -> bool {
        meta.meta_json
            .get("clairvoyance_events")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false)
    }

    fn burn_rare_prism(meta: &CatalogEntry) -> u64 {
        meta.meta_json
            .get("burn_rare_prism")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
    }
}

impl EphemerisPlugin for FgoCardSellerPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let _: SellerConfig = serde_json::from_value(config.clone())
            .map_err(|e| PluginError::InvalidConfig(e.to_string()))?;
        Ok(())
    }

    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let inv = ctx.query_latest_assets("inventory")?;
        let sec = ctx.query_latest_assets("second_archive")?;

        let mut all_assets: Vec<&AssetRecord> = Vec::with_capacity(inv.len() + sec.len());
        all_assets.extend(inv.iter());
        all_assets.extend(sec.iter());

        let mut catalog: HashMap<String, CatalogEntry> = HashMap::new();
        for rec in &all_assets {
            if !catalog.contains_key(&rec.asset_id) {
                if let Some(meta) = ctx.get_catalog_meta(&rec.asset_id)? {
                    catalog.insert(rec.asset_id.clone(), meta);
                }
            }
        }

        let mut low_steps = Vec::new();
        let mut pending_high = Vec::new();

        // 1. Tier-1 Automatic EXP embers (bronze/silver only; NEVER ce_exp; keep gold EXP by default)
        if self.config.burn_bronze_silver_exp {
            let mut exp_counts: HashMap<String, u32> = HashMap::new();
            for rec in &inv {
                if rec.asset_category != "exp" || rec.is_fail_closed_protected() {
                    continue;
                }
                if rec.rarity >= 4 && self.config.keep_gold_exp {
                    continue;
                }
                if rec.rarity <= 3 {
                    *exp_counts.entry(rec.asset_id.clone()).or_insert(0) += 1;
                }
            }
            for (asset_id, qty) in exp_counts {
                low_steps.push(PlannedStep {
                    step_id: format!("burn_low_exp_{asset_id}"),
                    description: format!("自动变还铜/银种火 {asset_id} ×{qty}"),
                    payload: json!({ "tier": "low", "asset_id": asset_id, "qty": qty }),
                });
            }
        }

        // 2. Group Servants across BOTH containers (`inventory` + `second_archive`)
        let mut svt_all: HashMap<String, Vec<&AssetRecord>> = HashMap::new();
        for rec in &all_assets {
            if rec.asset_category == "servant"
                && rec.asset_id != ephemeris_plugin_sdk::UNKNOWN_ASSET_ID
                && rec.confidence >= ephemeris_plugin_sdk::FAIL_CLOSED_MIN_CONFIDENCE
            {
                svt_all.entry(rec.asset_id.clone()).or_default().push(rec);
            }
        }

        for (asset_id, group) in &svt_all {
            let Some(meta) = catalog.get(asset_id) else {
                // Fail-Closed: missing catalog metadata => never sell!
                continue;
            };
            if meta.hard_protected {
                // Excludes FP-rare servants AND welfare/evocation 4★ servants
                continue;
            }

            let has_locked_np5 = group.iter().any(|r| {
                r.is_locked
                    && r.attrs_json
                        .get("np_level")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        >= 5
            });
            if !has_locked_np5 {
                continue;
            }

            // Only unlocked copies sitting in `inventory` can be selected for burn
            let unlocked_in_inv = group
                .iter()
                .filter(|r| r.container_id == "inventory" && !r.is_fail_closed_protected())
                .count() as u32;
            let keep_extra_m = self
                .config
                .extra_servant_copies
                .get(asset_id)
                .copied()
                .unwrap_or(0);
            let burnable = unlocked_in_inv.saturating_sub(keep_extra_m);
            if burnable == 0 {
                continue;
            }

            if meta.rarity <= 3 && self.config.burn_low_star_np5_overflow {
                low_steps.push(PlannedStep {
                    step_id: format!("burn_low_svt_{asset_id}"),
                    description: format!(
                        "自动变还满宝溢出 {0}★ 从者 {asset_id} ×{burnable}",
                        meta.rarity
                    ),
                    payload: json!({ "tier": "low", "asset_id": asset_id, "qty": burnable }),
                });
            } else if meta.rarity >= 4 {
                // Constitutional rule (`T4-07`): exclude 0-rare-prism welfare/evocation 4★ servants!
                if Self::burn_rare_prism(meta) == 0 {
                    continue;
                }
                let snap_ids: Vec<String> = group
                    .iter()
                    .map(|r| r.snapshot_id.clone())
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                pending_high.push(PendingHighTierAction {
                    action_id: None,
                    account_profile_id: ctx.account_profile_id().clone(),
                    game_id: ctx.game_id().to_owned(),
                    plugin_id: PLUGIN_ID.into(),
                    action_type: HighTierActionType::HighStarBurnOverflow,
                    asset_id: asset_id.clone(),
                    planned_qty: burnable,
                    evidence_json: json!({
                        "dual_container_locked_np5": true,
                        "unlocked_in_inventory": unlocked_in_inv,
                        "keep_extra_copies_m": keep_extra_m,
                        "burn_rare_prism_each": Self::burn_rare_prism(meta),
                    }),
                    snapshot_guard_ids: snap_ids,
                });
            }
        }

        // 3. Group Craft Essences across BOTH containers (`inventory` + `second_archive`)
        let mut ce_all: HashMap<String, Vec<&AssetRecord>> = HashMap::new();
        for rec in &all_assets {
            if rec.asset_category == "craft_essence"
                && rec.asset_id != ephemeris_plugin_sdk::UNKNOWN_ASSET_ID
                && rec.confidence >= ephemeris_plugin_sdk::FAIL_CLOSED_MIN_CONFIDENCE
            {
                ce_all.entry(rec.asset_id.clone()).or_default().push(rec);
            }
        }

        for (asset_id, group) in &ce_all {
            let Some(meta) = catalog.get(asset_id) else {
                continue;
            };
            // Hard-protected (bond / valentine / commemorative) or Clairvoyance EX => NEVER sell!
            if meta.hard_protected || Self::has_clairvoyance_bonus(meta) {
                continue;
            }

            let unlocked_in_inv = group
                .iter()
                .filter(|r| r.container_id == "inventory" && !r.is_fail_closed_protected())
                .count() as u32;
            if unlocked_in_inv == 0 {
                continue;
            }

            if meta.rarity == 3 && self.config.burn_three_star_ces {
                low_steps.push(PlannedStep {
                    step_id: format!("burn_3star_ce_{asset_id}"),
                    description: format!("自动变还非千里眼 3★ 礼装 {asset_id} ×{unlocked_in_inv}"),
                    payload: json!({ "tier": "low", "asset_id": asset_id, "qty": unlocked_in_inv }),
                });
                continue;
            }

            if meta.rarity == 4 || meta.rarity == 5 {
                // 5★ CEs are globally read-only protected unless explicitly whitelisted!
                if meta.rarity == 5 && !self.config.five_star_ce_whitelist.contains(asset_id) {
                    continue;
                }

                let locked_mlb_count = group
                    .iter()
                    .filter(|r| {
                        r.is_locked
                            && r.attrs_json
                                .get("is_mlb")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false)
                    })
                    .count() as u32;
                if locked_mlb_count < self.config.keep_mlb_ce_copies {
                    continue;
                }

                let snap_ids: Vec<String> = group
                    .iter()
                    .map(|r| r.snapshot_id.clone())
                    .collect::<HashSet<_>>()
                    .into_iter()
                    .collect();
                pending_high.push(PendingHighTierAction {
                    action_id: None,
                    account_profile_id: ctx.account_profile_id().clone(),
                    game_id: ctx.game_id().to_owned(),
                    plugin_id: PLUGIN_ID.into(),
                    action_type: HighTierActionType::HighStarBurnOverflow,
                    asset_id: asset_id.clone(),
                    planned_qty: unlocked_in_inv,
                    evidence_json: json!({
                        "rarity": meta.rarity,
                        "dual_container_locked_mlb": locked_mlb_count,
                        "required_keep_mlb_n": self.config.keep_mlb_ce_copies,
                        "unlocked_in_inventory": unlocked_in_inv,
                        "clairvoyance_events": [],
                    }),
                    snapshot_guard_ids: snap_ids,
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
                "high-star burn requires an explicit user-approved QuotaToken".into(),
            ));
        }

        let asset_id = step
            .step
            .payload
            .get("asset_id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| PluginError::InvalidConfig("missing asset_id in step payload".into()))?;
        let qty = step
            .step
            .payload
            .get("qty")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;

        ctx.navigate_pipeline("fgo_cn_burn_shop")?;
        ctx.commit_with_dialog_verify(
            &[ExpectedItem {
                asset_id: asset_id.to_owned(),
                qty,
            }],
            step.quota_token_id.as_ref(),
        )?;

        Ok(StepOutcome::Completed {
            summary: format!("变还 {asset_id} ×{qty} 完成（dry_run={}）", step.dry_run),
            processed_count: qty,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ephemeris_plugin_sdk::{AccountProfileId, GridSnapshot, LogicalRect};

    struct DualContainerMock {
        inv: Vec<AssetRecord>,
        sec: Vec<AssetRecord>,
        catalog: HashMap<String, CatalogEntry>,
    }

    impl HostReadContext for DualContainerMock {
        fn account_profile_id(&self) -> &AccountProfileId {
            static ACC: std::sync::OnceLock<AccountProfileId> = std::sync::OnceLock::new();
            ACC.get_or_init(|| AccountProfileId::new("acc-seller"))
        }
        fn game_id(&self) -> &str {
            "game-fgo-cn"
        }
        fn query_latest_assets(&self, container_id: &str) -> Result<Vec<AssetRecord>, PluginError> {
            match container_id {
                "inventory" => Ok(self.inv.clone()),
                "second_archive" => Ok(self.sec.clone()),
                _ => Ok(vec![]),
            }
        }
        fn get_catalog_meta(&self, asset_id: &str) -> Result<Option<CatalogEntry>, PluginError> {
            Ok(self.catalog.get(asset_id).cloned())
        }
        fn capture_and_scan_grid(&self, _h: &str) -> Result<GridSnapshot, PluginError> {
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
    fn seller_enforces_welfare_exclusion_clairvoyance_and_5star_ce_whitelist() {
        let acc = AccountProfileId::new("acc-seller");
        let rec = |cont: &str,
                   id: &str,
                   cat: &str,
                   rarity: u8,
                   locked: bool,
                   attrs: serde_json::Value| AssetRecord {
            instance_uid: "u".into(),
            snapshot_id: format!("snap-{cont}"),
            account_profile_id: acc.clone(),
            game_id: "game-fgo-cn".into(),
            container_id: cont.into(),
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
        // 4★ gacha servant (1 rare prism) -> eligible for Tier-2 pending burn after M deduction!
        catalog.insert(
            "svt:400001".into(),
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "svt:400001".into(),
                asset_category: "servant".into(),
                rarity: 4,
                display_name: "常驻4星从者".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({ "burn_rare_prism": 1 }),
                pack_version: "v1".into(),
            },
        );
        // 4★ welfare servant (0 rare prism) -> MUST BE EXCLUDED!
        catalog.insert(
            "svt:400002".into(),
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "svt:400002".into(),
                asset_category: "servant".into(),
                rarity: 4,
                display_name: "活动赠送4星".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({ "burn_rare_prism": 0 }),
                pack_version: "v1".into(),
            },
        );
        // 4★ CE with Clairvoyance future event bonus -> MUST BE EXCLUDED!
        catalog.insert(
            "ce:400010".into(),
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "ce:400010".into(),
                asset_category: "craft_essence".into(),
                rarity: 4,
                display_name: "未来活动加成礼装".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({ "clairvoyance_events": [{ "jp_event_id": 1 }] }),
                pack_version: "v1".into(),
            },
        );
        // 5★ CE NOT on whitelist -> MUST BE EXCLUDED!
        catalog.insert(
            "ce:500001".into(),
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "ce:500001".into(),
                asset_category: "craft_essence".into(),
                rarity: 5,
                display_name: "黑之圣杯".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({ "clairvoyance_events": [] }),
                pack_version: "v1".into(),
            },
        );
        // 5★ CE ON whitelist -> eligible for Tier-2 pending confirmation ONLY!
        catalog.insert(
            "ce:500002".into(),
            CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "ce:500002".into(),
                asset_category: "craft_essence".into(),
                rarity: 5,
                display_name: "白名单常驻5星礼装".into(),
                icon_hash: "h".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({ "clairvoyance_events": [] }),
                pack_version: "v1".into(),
            },
        );

        let mock = DualContainerMock {
            inv: vec![
                // 3 unlocked copies of 4★ gacha servant in inventory (with M=1 -> burnable = 2)
                rec(
                    "inventory",
                    "svt:400001",
                    "servant",
                    4,
                    false,
                    json!({"np_level": 1}),
                ),
                rec(
                    "inventory",
                    "svt:400001",
                    "servant",
                    4,
                    false,
                    json!({"np_level": 1}),
                ),
                rec(
                    "inventory",
                    "svt:400001",
                    "servant",
                    4,
                    false,
                    json!({"np_level": 1}),
                ),
                // Welfare 4★ unlocked copy
                rec(
                    "inventory",
                    "svt:400002",
                    "servant",
                    4,
                    false,
                    json!({"np_level": 1}),
                ),
                // Clairvoyance 4★ CE unlocked
                rec(
                    "inventory",
                    "ce:400010",
                    "craft_essence",
                    4,
                    false,
                    json!({"is_mlb": false}),
                ),
                // Non-whitelisted 5★ CE unlocked
                rec(
                    "inventory",
                    "ce:500001",
                    "craft_essence",
                    5,
                    false,
                    json!({"is_mlb": false}),
                ),
                // Whitelisted 5★ CE unlocked
                rec(
                    "inventory",
                    "ce:500002",
                    "craft_essence",
                    5,
                    false,
                    json!({"is_mlb": false}),
                ),
                // CE EXP card -> NEVER auto-burned!
                rec("inventory", "ce_exp:1", "ce_exp", 3, false, json!({})),
                // Silver EXP ember -> Tier-1 auto-burned!
                rec("inventory", "exp:9700300", "exp", 3, false, json!({})),
            ],
            sec: vec![
                // Locked NP5 anchors safely residing in second_archive!
                rec(
                    "second_archive",
                    "svt:400001",
                    "servant",
                    4,
                    true,
                    json!({"np_level": 5}),
                ),
                rec(
                    "second_archive",
                    "svt:400002",
                    "servant",
                    4,
                    true,
                    json!({"np_level": 5}),
                ),
                // 2 locked MLB copies for each CE in second_archive
                rec(
                    "second_archive",
                    "ce:400010",
                    "craft_essence",
                    4,
                    true,
                    json!({"is_mlb": true}),
                ),
                rec(
                    "second_archive",
                    "ce:400010",
                    "craft_essence",
                    4,
                    true,
                    json!({"is_mlb": true}),
                ),
                rec(
                    "second_archive",
                    "ce:500001",
                    "craft_essence",
                    5,
                    true,
                    json!({"is_mlb": true}),
                ),
                rec(
                    "second_archive",
                    "ce:500001",
                    "craft_essence",
                    5,
                    true,
                    json!({"is_mlb": true}),
                ),
                rec(
                    "second_archive",
                    "ce:500002",
                    "craft_essence",
                    5,
                    true,
                    json!({"is_mlb": true}),
                ),
                rec(
                    "second_archive",
                    "ce:500002",
                    "craft_essence",
                    5,
                    true,
                    json!({"is_mlb": true}),
                ),
            ],
            catalog,
        };

        let mut cfg = SellerConfig::default();
        cfg.extra_servant_copies.insert("svt:400001".into(), 1);
        cfg.five_star_ce_whitelist.insert("ce:500002".into());

        let plugin = FgoCardSellerPlugin::new(cfg);
        let plan = plugin.plan(&mock).unwrap();

        // Low-tier: ONLY silver EXP (never ce_exp, never any 4★/5★!)
        assert_eq!(plan.low_tier.steps.len(), 1);
        assert_eq!(plan.low_tier.steps[0].step_id, "burn_low_exp_exp:9700300");

        // High-tier pending: ONLY svt:400001 (qty = 3 - 1 = 2) and whitelisted ce:500002 (qty = 1)
        assert_eq!(plan.pending_high_tier.len(), 2);
        let svt_act = plan
            .pending_high_tier
            .iter()
            .find(|a| a.asset_id == "svt:400001")
            .unwrap();
        assert_eq!(svt_act.planned_qty, 2);
        assert!(plan
            .pending_high_tier
            .iter()
            .any(|a| a.asset_id == "ce:500002"));
        // Welfare 4★, Clairvoyance 4★ CE, and non-whitelisted 5★ CE MUST NOT appear!
        assert!(!plan
            .pending_high_tier
            .iter()
            .any(|a| a.asset_id == "svt:400002"
                || a.asset_id == "ce:400010"
                || a.asset_id == "ce:500001"));
    }
}
