//! Daemon bridge for V2 FGO extension plugins (`T5-01` / `T5-02` / `FEAT-V2-01` / `FEAT-V2-02`):
//! - `fgo-present-box`: conditional Present Box claim planner guarded by ledger inventory capacity
//! - `fgo-fp-gacha`: Friend Point 10-roll + full-box CE bomb / low-star burn pipeline planner
//! - `fgo-lottery-farmer`: infinite lottery box opener + deterministic 3T battle-loop assistant

use crate::live_runner::ensure_account_profile;
use crate::runtime_log::log_info;
use anyhow::{anyhow, Result};
use core_ipc::{
    FgoBattleLoopPlanParams, FgoBattleLoopPlanResult, FgoFpGachaPlanParams, FgoFpGachaPlanResult,
    FgoLotteryPlanParams, FgoLotteryPlanResult, FgoPresentBoxPlanParams, FgoPresentBoxPlanResult,
};
use core_ledger::LedgerStore;
use ephemeris_plugin_sdk::AccountProfileId;
use fgo_fp_gacha::{
    plan_fp_gacha_pipeline, FpGachaConfig, FpGachaRuntimeSnapshot, PLUGIN_ID as FP_GACHA_PLUGIN_ID,
};
use fgo_lottery_farmer::{
    plan_battle_loop, plan_lottery_opening, BattleLoopConfig, LotteryBoxConfig,
    LotteryFarmerConfig, LotteryRuntimeSnapshot, PLUGIN_ID as LOTTERY_PLUGIN_ID,
};
use fgo_present_box::{
    plan_present_box_claims, PresentBoxConfig, PresentBoxEntry, PresentItemCategory,
    WarehouseCapacityState, PLUGIN_ID as PRESENT_BOX_PLUGIN_ID,
};

fn read_inventory_capacity(
    ledger: &LedgerStore,
    account_profile_id: &AccountProfileId,
) -> Result<WarehouseCapacityState> {
    let inv = ledger.query_latest_assets(account_profile_id, "inventory", None)?;
    let svt_used = inv
        .iter()
        .filter(|a| a.asset_category == "servant" || a.asset_category == "exp")
        .count() as u32;
    let ce_used = inv
        .iter()
        .filter(|a| a.asset_category == "craft_essence")
        .count() as u32;
    Ok(WarehouseCapacityState {
        servant_used: svt_used,
        servant_capacity: 1000,
        ce_used,
        ce_capacity: 1000,
    })
}

fn load_saved_plugin_json(
    ledger: &LedgerStore,
    account_profile_id: &AccountProfileId,
    plugin_id: &str,
) -> Result<Option<serde_json::Value>> {
    let Some(profile) = ledger.get_account_profile(account_profile_id)? else {
        return Ok(None);
    };
    Ok(profile.plugin_configs_json.get(plugin_id).cloned())
}

/// Plans conditional Present Box claims against the account's latest inventory capacity.
pub fn run_fgo_present_box_planner(
    params: &FgoPresentBoxPlanParams,
    ledger: &LedgerStore,
) -> Result<FgoPresentBoxPlanResult> {
    ensure_account_profile(ledger, &params.account_profile_id, &params.game_id, "")?;
    let mut cfg: PresentBoxConfig = if let Some(ov) = &params.config_override {
        serde_json::from_value(ov.clone())
            .map_err(|e| anyhow!("invalid fgo-present-box config: {e}"))?
    } else if let Some(saved) =
        load_saved_plugin_json(ledger, &params.account_profile_id, PRESENT_BOX_PLUGIN_ID)?
    {
        serde_json::from_value(saved).unwrap_or_default()
    } else {
        PresentBoxConfig::default()
    };
    cfg.dry_run = params.dry_run;

    let cap = read_inventory_capacity(ledger, &params.account_profile_id)?;
    let entries: Vec<PresentBoxEntry> = if params.sample_entries.is_empty() {
        // Default dry-run representative preview set when live screen entries were not passed.
        vec![
            PresentBoxEntry {
                entry_index: 0,
                category: PresentItemCategory::Exp,
                display_name: "睿智的业火 ALL (5★) ×3".into(),
                stack_size: 3,
                rarity: 5,
                days_remaining: Some(15),
            },
            PresentBoxEntry {
                entry_index: 1,
                category: PresentItemCategory::Exp,
                display_name: "无限池大包种火 ×25".into(),
                stack_size: 25,
                rarity: 4,
                days_remaining: Some(120),
            },
            PresentBoxEntry {
                entry_index: 2,
                category: PresentItemCategory::ManaPrism,
                display_name: "魔力棱镜 ×50".into(),
                stack_size: 50,
                rarity: 3,
                days_remaining: Some(180),
            },
            PresentBoxEntry {
                entry_index: 3,
                category: PresentItemCategory::SaintQuartz,
                display_name: "圣晶石 ×3（默认保护留存）".into(),
                stack_size: 3,
                rarity: 5,
                days_remaining: Some(300),
            },
        ]
    } else {
        params
            .sample_entries
            .iter()
            .map(|v| serde_json::from_value(v.clone()))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| anyhow!("invalid present box entry payload: {e}"))?
    };

    let plan = plan_present_box_claims(&cfg, cap, &entries).map_err(|e| anyhow!(e))?;
    log_info(
        "fgo_v2",
        format!(
            "礼物箱条件领取规划完成 [{}]：dry_run={} · 计划领取={}/{} · 剩余从者位={} · 剩余礼装位={}",
            params.account_profile_id,
            plan.dry_run,
            plan.planned_claim_count,
            plan.total_inspected,
            plan.remaining_servant_slots_after,
            plan.remaining_ce_slots_after
        ),
    );

    Ok(FgoPresentBoxPlanResult {
        account_profile_id: params.account_profile_id.clone(),
        dry_run: plan.dry_run,
        free_servant_slots: cap.free_servant_slots(),
        free_ce_slots: cap.free_ce_slots(),
        planned_claim_count: plan.planned_claim_count,
        skipped_count: plan.skipped_count,
        stopped_by_capacity_guard: plan.stopped_by_capacity_guard,
        safety_notes: plan.safety_notes.clone(),
        plan_json: serde_json::to_value(&plan)?,
    })
}

/// Plans Friend Point 10-roll batches and full-box CE bomb / low-star burn cleanup cycles.
pub fn run_fgo_fp_gacha_planner(
    params: &FgoFpGachaPlanParams,
    ledger: &LedgerStore,
) -> Result<FgoFpGachaPlanResult> {
    ensure_account_profile(ledger, &params.account_profile_id, &params.game_id, "")?;
    let mut cfg: FpGachaConfig = if let Some(ov) = &params.config_override {
        serde_json::from_value(ov.clone())
            .map_err(|e| anyhow!("invalid fgo-fp-gacha config: {e}"))?
    } else if let Some(saved) =
        load_saved_plugin_json(ledger, &params.account_profile_id, FP_GACHA_PLUGIN_ID)?
    {
        serde_json::from_value(saved).unwrap_or_default()
    } else {
        FpGachaConfig::default()
    };
    cfg.dry_run = params.dry_run;

    let cap = read_inventory_capacity(ledger, &params.account_profile_id)?;
    let snap = FpGachaRuntimeSnapshot {
        current_fp: params.current_fp.unwrap_or(200_000),
        free_servant_slots: cap.free_servant_slots(),
        free_ce_slots: cap.free_ce_slots(),
        daily_free_roll_available: params
            .daily_free_roll_available
            .unwrap_or(cfg.include_daily_free_roll),
    };
    let plan = plan_fp_gacha_pipeline(&cfg, snap).map_err(|e| anyhow!(e))?;
    log_info(
        "fgo_v2",
        format!(
            "友情池流水线规划完成 [{}]：dry_run={} · 计划10连={} · 消耗FP={} · 满仓清理循环={}",
            params.account_profile_id,
            plan.dry_run,
            plan.planned_ten_rolls,
            plan.total_fp_cost,
            plan.planned_cleanup_cycles
        ),
    );

    Ok(FgoFpGachaPlanResult {
        account_profile_id: params.account_profile_id.clone(),
        dry_run: plan.dry_run,
        banner_locked_to: plan.banner_locked_to.clone(),
        planned_ten_rolls: plan.planned_ten_rolls,
        total_fp_cost: plan.total_fp_cost,
        remaining_fp_after: plan.remaining_fp_after,
        planned_cleanup_cycles: plan.planned_cleanup_cycles,
        safety_notes: plan.safety_notes.clone(),
        plan_json: serde_json::to_value(&plan)?,
    })
}

/// Plans infinite lottery box opening with Present Box pressure monitoring.
pub fn run_fgo_lottery_planner(
    params: &FgoLotteryPlanParams,
    ledger: &LedgerStore,
) -> Result<FgoLotteryPlanResult> {
    ensure_account_profile(ledger, &params.account_profile_id, &params.game_id, "")?;
    let mut cfg: LotteryBoxConfig = if let Some(ov) = &params.config_override {
        if let Ok(full) = serde_json::from_value::<LotteryFarmerConfig>(ov.clone()) {
            full.lottery
        } else {
            serde_json::from_value(ov.clone())
                .map_err(|e| anyhow!("invalid lottery config: {e}"))?
        }
    } else if let Some(saved) =
        load_saved_plugin_json(ledger, &params.account_profile_id, LOTTERY_PLUGIN_ID)?
    {
        if let Some(sub) = saved.get("lottery") {
            serde_json::from_value(sub.clone()).unwrap_or_default()
        } else {
            serde_json::from_value(saved).unwrap_or_default()
        }
    } else {
        LotteryBoxConfig::default()
    };
    cfg.dry_run = params.dry_run;

    let snap = LotteryRuntimeSnapshot {
        available_currency: params.available_currency.unwrap_or(12_000),
        current_present_box_entries: params.current_present_box_entries.unwrap_or(80),
    };
    let plan = plan_lottery_opening(&cfg, snap).map_err(|e| anyhow!(e))?;
    log_info(
        "fgo_v2",
        format!(
            "无限池抽箱规划完成 [{}]：第{}~{}箱（共{}箱 · 消耗{}代币 · 礼物箱交接={}）",
            params.account_profile_id,
            plan.start_box,
            plan.end_box,
            plan.planned_boxes,
            plan.total_currency_cost,
            plan.present_box_handoffs
        ),
    );

    Ok(FgoLotteryPlanResult {
        account_profile_id: params.account_profile_id.clone(),
        dry_run: plan.dry_run,
        start_box: plan.start_box,
        end_box: plan.end_box,
        planned_boxes: plan.planned_boxes,
        total_currency_cost: plan.total_currency_cost,
        remaining_currency: plan.remaining_currency,
        estimated_mana_prisms: plan.estimated_mana_prisms,
        estimated_friend_points: plan.estimated_friend_points,
        present_box_handoffs: plan.present_box_handoffs,
        paused_by_present_box_guard: plan.paused_by_present_box_guard,
        safety_notes: plan.safety_notes.clone(),
        plan_json: serde_json::to_value(&plan)?,
    })
}

/// Validates and plans a deterministic 3T battle-loop run with strict zero-quartz AP guard.
pub fn run_fgo_battle_loop_planner(
    params: &FgoBattleLoopPlanParams,
    ledger: &LedgerStore,
) -> Result<FgoBattleLoopPlanResult> {
    ensure_account_profile(ledger, &params.account_profile_id, &params.game_id, "")?;
    let mut cfg: BattleLoopConfig = if let Some(ov) = &params.config_override {
        if let Ok(full) = serde_json::from_value::<LotteryFarmerConfig>(ov.clone()) {
            full.battle
        } else {
            serde_json::from_value(ov.clone())
                .map_err(|e| anyhow!("invalid battle-loop config: {e}"))?
        }
    } else if let Some(saved) =
        load_saved_plugin_json(ledger, &params.account_profile_id, LOTTERY_PLUGIN_ID)?
    {
        if let Some(sub) = saved.get("battle") {
            serde_json::from_value(sub.clone()).unwrap_or_default()
        } else {
            BattleLoopConfig::default()
        }
    } else {
        BattleLoopConfig::default()
    };
    cfg.dry_run = params.dry_run;

    let plan =
        plan_battle_loop(&cfg, params.current_ap, params.max_ap_pool).map_err(|e| anyhow!(e))?;
    log_info(
        "fgo_v2",
        format!(
            "周回战斗脚本规划完成 [{}]：「{}」{}轮 · {}Wave · 预估苹果={}",
            params.account_profile_id,
            plan.script_name,
            plan.planned_runs,
            plan.wave_count,
            plan.estimated_apples_needed
        ),
    );

    Ok(FgoBattleLoopPlanResult {
        account_profile_id: params.account_profile_id.clone(),
        dry_run: plan.dry_run,
        script_name: plan.script_name.clone(),
        planned_runs: plan.planned_runs,
        total_ap_required: plan.total_ap_required,
        estimated_apples_needed: plan.estimated_apples_needed,
        wave_count: plan.wave_count,
        total_actions_per_run: plan.total_actions_per_run,
        safety_notes: plan.safety_notes.clone(),
        plan_json: serde_json::to_value(&plan)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_v2_planners_succeed_against_in_memory_ledger() {
        let dir = std::env::temp_dir().join(format!("ephemeris_v2_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let ledger = LedgerStore::open_in_memory(&dir).unwrap();

        let pb = run_fgo_present_box_planner(
            &FgoPresentBoxPlanParams {
                account_profile_id: AccountProfileId::new("acc-v2"),
                game_id: "game-fgo-cn".into(),
                config_override: None,
                sample_entries: vec![],
                dry_run: true,
            },
            &ledger,
        )
        .unwrap();
        assert_eq!(pb.planned_claim_count, 2); // 3x exp + mana prism; skips 25x exp & quartz

        let fp = run_fgo_fp_gacha_planner(
            &FgoFpGachaPlanParams {
                account_profile_id: AccountProfileId::new("acc-v2"),
                game_id: "game-fgo-cn".into(),
                current_fp: Some(120_000),
                daily_free_roll_available: Some(true),
                config_override: None,
                dry_run: true,
            },
            &ledger,
        )
        .unwrap();
        assert_eq!(fp.banner_locked_to, "friend_point_summon");
        assert_eq!(fp.planned_ten_rolls, 50);

        let lot = run_fgo_lottery_planner(
            &FgoLotteryPlanParams {
                account_profile_id: AccountProfileId::new("acc-v2"),
                game_id: "game-fgo-cn".into(),
                available_currency: Some(6_000),
                current_present_box_entries: Some(50),
                config_override: None,
                dry_run: true,
            },
            &ledger,
        )
        .unwrap();
        assert_eq!(lot.planned_boxes, 10);

        let bat = run_fgo_battle_loop_planner(
            &FgoBattleLoopPlanParams {
                account_profile_id: AccountProfileId::new("acc-v2"),
                game_id: "game-fgo-cn".into(),
                current_ap: 140,
                max_ap_pool: 140,
                config_override: None,
                dry_run: true,
            },
            &ledger,
        )
        .unwrap();
        assert_eq!(bat.planned_runs, 3);
        assert_eq!(bat.estimated_apples_needed, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
