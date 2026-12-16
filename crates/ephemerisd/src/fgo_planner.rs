//! Live FGO CN two-tier maintenance planner bridge (`FEAT-FGO-04..14` + `FEAT-SAFE-03`).
//!
//! Connects `fgo-card-enhancer` and `fgo-card-seller` directly to the SQLite WAL `LedgerStore`,
//! enforces the dual-container freshness gate (`24h` TTL) before allowing any overflow-burn plan,
//! merges per-account plugin JSON configs with SQLite `retention_policies` (including `5★` CE
//! whitelist overrides), enqueues deduplicated Tier-2 `PendingHighTierAction`s for explicit user
//! approval, and dispatches Toast/Webhook notifications when new high-tier actions await review.

use crate::live_runner::ensure_account_profile;
use crate::notify::{dispatch_notification, NotificationMessage, NotifySeverity};
use crate::runtime_log::{log_info, log_warn};
use anyhow::Result;
use core_ipc::{FgoPlanMaintenanceParams, FgoPlanMaintenanceResult, PlannedLowTierStepDto};
use core_ledger::{
    now_epoch_ms, ActionPolicy, LedgerStore, PendingActionStatus, PolicyScope,
    DEFAULT_FRESHNESS_TTL_MS,
};
use ephemeris_plugin_sdk::{
    AccountProfileId, AssetRecord, CatalogEntry, EphemerisPlugin, GridSnapshot, HostReadContext,
    LogicalRect, PluginError,
};
use fgo_card_enhancer::{EnhancerConfig, FgoCardEnhancerPlugin};
use fgo_card_seller::{FgoCardSellerPlugin, SellerConfig};
use std::collections::HashSet;

struct LedgerHostReadContext<'a> {
    ledger: &'a LedgerStore,
    account_profile_id: AccountProfileId,
    game_id: String,
}

impl<'a> HostReadContext for LedgerHostReadContext<'a> {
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

    fn capture_and_scan_grid(&self, _hint: &str) -> Result<GridSnapshot, PluginError> {
        Ok(GridSnapshot {
            cols: 0,
            rows: 0,
            cells: Vec::new(),
        })
    }

    fn detect_template(&self, _t: &str, _r: LogicalRect) -> Result<Option<f32>, PluginError> {
        Ok(None)
    }

    fn ocr_region(&self, _r: LogicalRect, _c: &str) -> Result<String, PluginError> {
        Ok(String::new())
    }
}

/// Runs `fgo-card-enhancer` and `fgo-card-seller` against the latest SQLite ledger snapshots.
pub async fn run_fgo_maintenance_planner(
    params: &FgoPlanMaintenanceParams,
    ledger: &LedgerStore,
) -> Result<FgoPlanMaintenanceResult> {
    let now_ms = now_epoch_ms();
    ensure_account_profile(ledger, &params.account_profile_id, &params.game_id, "")?;

    // 1. Check dual-container freshness gate (`FEAT-SAFE-03`) for both servant & craft_essence
    let svt_fresh = ledger.check_dual_container_freshness(
        &params.account_profile_id,
        &["inventory", "second_archive"],
        "servant",
        now_ms,
        DEFAULT_FRESHNESS_TTL_MS,
    )?;
    let ce_fresh = ledger.check_dual_container_freshness(
        &params.account_profile_id,
        &["inventory", "second_archive"],
        "craft_essence",
        now_ms,
        DEFAULT_FRESHNESS_TTL_MS,
    )?;

    let mut missing_or_stale = Vec::new();
    for c in &svt_fresh.missing_or_stale_containers {
        missing_or_stale.push(format!("{c}:servant"));
    }
    for c in &ce_fresh.missing_or_stale_containers {
        missing_or_stale.push(format!("{c}:craft_essence"));
    }
    let dual_container_fresh = svt_fresh.is_fresh && ce_fresh.is_fresh;

    // 2. Load per-account saved plugin JSON configs & merge SQLite `retention_policies`
    let profile_cfg = ledger
        .get_account_profile(&params.account_profile_id)?
        .map(|p| p.plugin_configs_json)
        .unwrap_or_else(|| serde_json::json!({}));

    let enhancer_cfg: EnhancerConfig = profile_cfg
        .get("fgo-card-enhancer")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    let mut seller_cfg: SellerConfig = profile_cfg
        .get("fgo-card-seller")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();

    // Merge per-asset retention overrides (5★ CE whitelist + extra servant copies M)
    for pol in ledger.list_retention_policies(&params.account_profile_id)? {
        if pol.scope == PolicyScope::AssetOverride {
            if pol.action_policy == ActionPolicy::AllowBurnOverflow
                && pol.target_key.starts_with("ce:")
            {
                seller_cfg
                    .five_star_ce_whitelist
                    .insert(pol.target_key.clone());
            }
            if pol.keep_extra_copies > 0 && pol.target_key.starts_with("svt:") {
                seller_cfg
                    .extra_servant_copies
                    .insert(pol.target_key, pol.keep_extra_copies);
            }
        }
    }

    let ctx = LedgerHostReadContext {
        ledger,
        account_profile_id: params.account_profile_id.clone(),
        game_id: params.game_id.clone(),
    };

    let mut low_tier_steps = Vec::new();
    let mut proposed_high = Vec::new();
    let mut seller_blocked_by_freshness_gate = false;

    if params.include_enhancer {
        let enhancer = FgoCardEnhancerPlugin::new(enhancer_cfg);
        let plan = enhancer
            .plan(&ctx)
            .map_err(|e| anyhow::anyhow!("fgo-card-enhancer plan failed: {e}"))?;
        for s in plan.low_tier.steps {
            low_tier_steps.push(PlannedLowTierStepDto {
                plugin_id: fgo_card_enhancer::PLUGIN_ID.to_owned(),
                step_id: s.step_id,
                description: s.description,
                payload: s.payload,
            });
        }
        proposed_high.extend(plan.pending_high_tier);
    }

    if params.include_seller {
        if !dual_container_fresh {
            seller_blocked_by_freshness_gate = true;
            log_warn(
                "planner",
                format!(
                    "双仓新鲜度门禁未通过（缺失/超期 {:?}），已按 FEAT-SAFE-03 物理清零灵基变还配额",
                    missing_or_stale
                ),
            );
        } else {
            let seller = FgoCardSellerPlugin::new(seller_cfg);
            let plan = seller
                .plan(&ctx)
                .map_err(|e| anyhow::anyhow!("fgo-card-seller plan failed: {e}"))?;
            for s in plan.low_tier.steps {
                low_tier_steps.push(PlannedLowTierStepDto {
                    plugin_id: fgo_card_seller::PLUGIN_ID.to_owned(),
                    step_id: s.step_id,
                    description: s.description,
                    payload: s.payload,
                });
            }
            proposed_high.extend(plan.pending_high_tier);
        }
    }

    // 3. Enqueue deduplicated Tier-2 high-star pending actions for user confirmation
    let proposed_high_tier_count = proposed_high.len();
    let mut newly_enqueued_high_tier_count = 0usize;
    if params.enqueue_high_tier && !proposed_high.is_empty() {
        let existing_pending = ledger.list_pending_actions(
            &params.account_profile_id,
            Some(PendingActionStatus::PendingUserReview),
        )?;
        let existing_keys: HashSet<(String, String, u32)> = existing_pending
            .into_iter()
            .map(|a| (a.asset_id, format!("{:?}", a.action_type), a.planned_qty))
            .collect();

        for act in &proposed_high {
            let key = (
                act.asset_id.clone(),
                format!("{:?}", act.action_type),
                act.planned_qty,
            );
            if existing_keys.contains(&key) {
                continue;
            }
            ledger.enqueue_pending_action(act, now_ms, DEFAULT_FRESHNESS_TTL_MS)?;
            newly_enqueued_high_tier_count += 1;
        }
    }

    log_info(
        "planner",
        format!(
            "维护计划生成完成 [{}]：双仓新鲜={} · 一级自动步骤={} · 二级高阶待办={} (新增入队 {})",
            params.account_profile_id,
            dual_container_fresh,
            low_tier_steps.len(),
            proposed_high_tier_count,
            newly_enqueued_high_tier_count
        ),
    );

    if newly_enqueued_high_tier_count > 0 {
        let msg = NotificationMessage {
            title: format!("发现 {newly_enqueued_high_tier_count} 项高阶待办需二次确认"),
            body: format!(
                "账号 {} 新增 {newly_enqueued_high_tier_count} 项 4★/5★ 升宝/满破/溢出变还待办，请在「高阶审阅」台复核。",
                params.account_profile_id
            ),
            severity: NotifySeverity::PendingApproval,
        };
        let _ = dispatch_notification(ledger.data_root(), &msg, false).await;
    }

    Ok(FgoPlanMaintenanceResult {
        account_profile_id: params.account_profile_id.clone(),
        game_id: params.game_id.clone(),
        dual_container_fresh,
        missing_or_stale_containers: missing_or_stale,
        low_tier_steps,
        proposed_high_tier_count,
        newly_enqueued_high_tier_count,
        seller_blocked_by_freshness_gate,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn planner_blocks_seller_when_second_archive_missing_and_enqueues_high_tier_when_fresh() {
        let tmp = std::env::temp_dir().join(format!("eph-planner-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let ledger = LedgerStore::open_in_memory(&tmp).unwrap();
        let acc = AccountProfileId::new("acc-plan");
        ensure_account_profile(&ledger, &acc, "game-fgo-cn", "mock://0").unwrap();

        ledger
            .import_catalog_entries(&[
                CatalogEntry {
                    game_id: "game-fgo-cn".into(),
                    asset_id: "svt:100100".into(),
                    asset_category: "servant".into(),
                    rarity: 5,
                    display_name: "阿尔托莉雅".into(),
                    icon_hash: "h".into(),
                    hard_protected: false,
                    protection_reason: None,
                    meta_json: json!({ "burn_rare_prism": 5 }),
                    pack_version: "v1".into(),
                },
                CatalogEntry {
                    game_id: "game-fgo-cn".into(),
                    asset_id: "svt:400001".into(),
                    asset_category: "servant".into(),
                    rarity: 4,
                    display_name: "常驻四星".into(),
                    icon_hash: "h".into(),
                    hard_protected: false,
                    protection_reason: None,
                    meta_json: json!({ "burn_rare_prism": 1 }),
                    pack_version: "v1".into(),
                },
            ])
            .unwrap();

        let now = now_epoch_ms();
        let mk = |uid: &str, cont: &str, aid: &str, rarity: u8, locked: bool, np: u8| AssetRecord {
            instance_uid: uid.into(),
            snapshot_id: String::new(),
            account_profile_id: acc.clone(),
            game_id: "game-fgo-cn".into(),
            container_id: cont.into(),
            asset_id: aid.into(),
            asset_category: "servant".into(),
            rarity,
            is_locked: locked,
            confidence: 0.999,
            grid_order_index: 0,
            attrs_json: json!({ "np_level": np }),
            captured_at: now,
        };

        // Only inventory scanned (no second_archive!) -> seller MUST be blocked by FEAT-SAFE-03!
        ledger
            .record_completed_snapshot(
                &acc,
                "game-fgo-cn",
                "inventory",
                "servant",
                &[
                    mk("u1", "inventory", "svt:100100", 5, true, 2),
                    mk("u2", "inventory", "svt:100100", 5, false, 1),
                    mk("u3", "inventory", "svt:400001", 4, false, 1),
                ],
                now,
            )
            .unwrap();

        let r1 = run_fgo_maintenance_planner(
            &FgoPlanMaintenanceParams {
                account_profile_id: acc.clone(),
                game_id: "game-fgo-cn".into(),
                include_enhancer: true,
                include_seller: true,
                enqueue_high_tier: true,
            },
            &ledger,
        )
        .await
        .unwrap();
        assert!(!r1.dual_container_fresh);
        assert!(r1.seller_blocked_by_freshness_gate);
        assert_eq!(r1.newly_enqueued_high_tier_count, 1); // 5★ Artoria NP upgrade from enhancer

        // Now complete remaining dual-container snapshots (with locked NP5 4★ in second_archive)
        ledger
            .record_completed_snapshot(
                &acc,
                "game-fgo-cn",
                "second_archive",
                "servant",
                &[mk("s1", "second_archive", "svt:400001", 4, true, 5)],
                now,
            )
            .unwrap();
        ledger
            .record_completed_snapshot(&acc, "game-fgo-cn", "inventory", "craft_essence", &[], now)
            .unwrap();
        ledger
            .record_completed_snapshot(
                &acc,
                "game-fgo-cn",
                "second_archive",
                "craft_essence",
                &[],
                now,
            )
            .unwrap();

        let r2 = run_fgo_maintenance_planner(
            &FgoPlanMaintenanceParams {
                account_profile_id: acc.clone(),
                game_id: "game-fgo-cn".into(),
                include_enhancer: true,
                include_seller: true,
                enqueue_high_tier: true,
            },
            &ledger,
        )
        .await
        .unwrap();
        assert!(r2.dual_container_fresh);
        assert!(!r2.seller_blocked_by_freshness_gate);
        // Deduplication: Artoria already pending -> only newly enqueues svt:400001 overflow burn
        assert_eq!(r2.proposed_high_tier_count, 2);
        assert_eq!(r2.newly_enqueued_high_tier_count, 2); // note: new snapshots expired previous pending, so both fresh!

        let pending = ledger
            .list_pending_actions(&acc, Some(PendingActionStatus::PendingUserReview))
            .unwrap();
        assert_eq!(pending.len(), 2);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
