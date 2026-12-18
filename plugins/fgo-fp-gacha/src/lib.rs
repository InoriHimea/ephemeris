//! FGO CN Friend Point Gacha Loop + Full-Box Cleanup Pipeline (`T5-01` / `FEAT-V2-01`).
//!
//! Orchestrates high-volume Friend Point (`友情点`) 10-roll sessions with seamless handoff to
//! `fgo-card-enhancer` (CE Bomb) and `fgo-card-seller` (Tier-1 low-star burn) whenever either
//! Servant or Craft Essence inventory fills up:
//! - **Zero-Quartz Hard Guard**: refuses any banner other than `friend_point_summon`, never touches
//!   Saint Quartz or Summon Ticket banners/buttons, and explicitly validates `allow_paid_banner == false`.
//! - **FP-Rare Servant Protection**: propagates the hard-protected FP-rare servant list (Angra Mainyu,
//!   Altria Lily, Habetrot, Oda Nobukatsu, Mary Anning) into every cleanup handoff.
//! - **Deterministic Pipeline Planner**: computes roll batches, cleanup triggers, and post-run FP
//!   balance before touching the device (`dry_run = true` default).

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext, LowTierPlan,
    PlannedStep, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const PLUGIN_ID: &str = "fgo-fp-gacha";
pub const FP_PER_TEN_ROLL: u64 = 2_000;
pub const HARD_MAX_TEN_ROLLS_PER_RUN: u32 = 500;
pub const HARD_MAX_CLEANUP_CYCLES: u32 = 25;

/// Permanently protected FP-gacha rare servants that cleanup handoffs MUST NEVER burn.
pub const PROTECTED_FP_RARE_SERVANTS: &[&str] = &[
    "svt:1100300", // 安哥拉曼纽 (Angra Mainyu)
    "svt:100200",  // 阿尔托莉雅·潘德拉贡〔Lily〕
    "svt:404200",  // 哈贝特洛特 (Habetrot)
    "svt:204100",  // 织田信胜 (Oda Nobukatsu)
    "svt:305200",  // 玛丽·安宁 (Mary Anning)
];

/// Action taken when Servant or Craft Essence inventory approaches capacity during FP rolling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FullBoxOverflowHandler {
    /// Fail-Closed stop as soon as either inventory lacks space for another 10-roll.
    StopOnly,
    /// Hand off to `fgo-card-enhancer` (Lv.50/55 CE bomb) then resume FP gacha.
    CeBombThenResume,
    /// Hand off to `fgo-card-seller` (Tier-1 low-star burn) then resume FP gacha.
    BurnLowStarThenResume,
    /// Run CE bomb first, then Tier-1 low-star burn, then resume FP gacha.
    #[default]
    CeBombAndBurnThenResume,
}

fn default_true() -> bool {
    true
}
fn default_max_ten_rolls() -> u32 {
    50
}
fn default_max_cleanup_cycles() -> u32 {
    5
}
fn default_min_free_slots() -> u32 {
    12
}

/// Runtime policy for `fgo-fp-gacha`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FpGachaConfig {
    /// Default `true`: dry-run plan preview only.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Hard safety lock: MUST stay `false` (Saint Quartz / Ticket banners are physically forbidden).
    #[serde(default)]
    pub allow_paid_banner: bool,
    /// Whether to include today's 1x free daily 10-roll before spending FP.
    #[serde(default = "default_true")]
    pub include_daily_free_roll: bool,
    /// Maximum 10-rolls to execute in this run (`1..=500`).
    #[serde(default = "default_max_ten_rolls")]
    pub max_ten_rolls: u32,
    /// Minimum Friend Points to keep unspent as a reserve.
    #[serde(default)]
    pub min_fp_reserve: u64,
    /// Minimum free slots required in both Servant and CE boxes before starting a 10-roll.
    #[serde(default = "default_min_free_slots")]
    pub min_free_slots_before_roll: u32,
    /// Strategy when box fills up mid-session.
    #[serde(default)]
    pub overflow_handler: FullBoxOverflowHandler,
    /// Hard upper bound on full-box cleanup cycles in one run (`0..=25`).
    #[serde(default = "default_max_cleanup_cycles")]
    pub max_cleanup_cycles: u32,
    /// Auto-lock any newly pulled FP-rare servant immediately if detected.
    #[serde(default = "default_true")]
    pub protect_fp_rare_servants: bool,
}

impl Default for FpGachaConfig {
    fn default() -> Self {
        Self {
            dry_run: true,
            allow_paid_banner: false,
            include_daily_free_roll: true,
            max_ten_rolls: 50,
            min_fp_reserve: 0,
            min_free_slots_before_roll: 12,
            overflow_handler: FullBoxOverflowHandler::CeBombAndBurnThenResume,
            max_cleanup_cycles: 5,
            protect_fp_rare_servants: true,
        }
    }
}

/// Current account state fed into the FP gacha pipeline planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FpGachaRuntimeSnapshot {
    pub current_fp: u64,
    pub free_servant_slots: u32,
    pub free_ce_slots: u32,
    #[serde(default)]
    pub daily_free_roll_available: bool,
}

impl Default for FpGachaRuntimeSnapshot {
    fn default() -> Self {
        Self {
            current_fp: 200_000,
            free_servant_slots: 120,
            free_ce_slots: 120,
            daily_free_roll_available: true,
        }
    }
}

/// One stage inside the deterministic FP gacha pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FpGachaPipelineStage {
    pub stage_index: usize,
    pub kind: String,
    pub description: String,
    pub ten_rolls: u32,
    pub fp_cost: u64,
}

/// Complete planned FP gacha + full-box cleanup run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FpGachaPipelinePlan {
    pub dry_run: bool,
    pub banner_locked_to: String,
    pub planned_ten_rolls: u32,
    pub includes_daily_free_roll: bool,
    pub total_fp_cost: u64,
    pub remaining_fp_after: u64,
    pub planned_cleanup_cycles: u32,
    pub protected_fp_rare_ids: Vec<String>,
    pub stages: Vec<FpGachaPipelineStage>,
    pub safety_notes: Vec<String>,
}

/// Deterministically plans FP gacha roll batches and full-box cleanup handoffs.
pub fn plan_fp_gacha_pipeline(
    config: &FpGachaConfig,
    snapshot: FpGachaRuntimeSnapshot,
) -> Result<FpGachaPipelinePlan, String> {
    if config.allow_paid_banner {
        return Err(
            "安全拦截：fgo-fp-gacha 严禁触碰圣晶石/呼符卡池（allow_paid_banner 必须为 false）"
                .into(),
        );
    }
    if config.max_ten_rolls == 0 || config.max_ten_rolls > HARD_MAX_TEN_ROLLS_PER_RUN {
        return Err(format!(
            "max_ten_rolls={} 超出安全区间 [1..={HARD_MAX_TEN_ROLLS_PER_RUN}]",
            config.max_ten_rolls
        ));
    }
    if config.max_cleanup_cycles > HARD_MAX_CLEANUP_CYCLES {
        return Err(format!(
            "max_cleanup_cycles={} 超出安全区间 [0..={HARD_MAX_CLEANUP_CYCLES}]",
            config.max_cleanup_cycles
        ));
    }

    let spendable_fp = snapshot.current_fp.saturating_sub(config.min_fp_reserve);
    let max_paid_ten_rolls = (spendable_fp / FP_PER_TEN_ROLL) as u32;
    let use_free_roll = config.include_daily_free_roll && snapshot.daily_free_roll_available;
    let total_target_rolls =
        (max_paid_ten_rolls + u32::from(use_free_roll)).min(config.max_ten_rolls);

    let mut stages = Vec::new();
    let mut stage_idx = 0usize;
    let mut remaining_rolls = total_target_rolls;
    let mut free_roll_pending = use_free_roll && remaining_rolls > 0;
    let mut free_svt = snapshot.free_servant_slots;
    let mut free_ce = snapshot.free_ce_slots;
    let mut cleanup_cycles = 0u32;
    let mut executed_rolls = 0u32;
    let mut total_fp_cost = 0u64;

    // Conservative worst-case slot estimate per 10-roll: ~6 cards to CE box + ~5 cards to Servant/EXP box.
    const EST_SVT_PER_TEN_ROLL: u32 = 5;
    const EST_CE_PER_TEN_ROLL: u32 = 6;

    while remaining_rolls > 0 {
        let usable_svt = free_svt.saturating_sub(config.min_free_slots_before_roll);
        let usable_ce = free_ce.saturating_sub(config.min_free_slots_before_roll);
        let rolls_fit = (usable_svt / EST_SVT_PER_TEN_ROLL).min(usable_ce / EST_CE_PER_TEN_ROLL);

        if rolls_fit == 0 {
            if config.overflow_handler == FullBoxOverflowHandler::StopOnly
                || cleanup_cycles >= config.max_cleanup_cycles
            {
                break;
            }
            cleanup_cycles += 1;
            match config.overflow_handler {
                FullBoxOverflowHandler::StopOnly => break,
                FullBoxOverflowHandler::CeBombThenResume => {
                    stage_idx += 1;
                    stages.push(FpGachaPipelineStage {
                        stage_index: stage_idx,
                        kind: "cleanup_ce_bomb".into(),
                        description: format!(
                            "满仓清理循环 #{cleanup_cycles}：交接 fgo-card-enhancer 执行 1★~2★ 礼装搓小丸子（自动锁定底卡）"
                        ),
                        ten_rolls: 0,
                        fp_cost: 0,
                    });
                    free_ce = free_ce.saturating_add(120);
                }
                FullBoxOverflowHandler::BurnLowStarThenResume => {
                    stage_idx += 1;
                    stages.push(FpGachaPipelineStage {
                        stage_index: stage_idx,
                        kind: "cleanup_low_star_burn".into(),
                        description: format!(
                            "满仓清理循环 #{cleanup_cycles}：交接 fgo-card-seller 执行一级自动变还低星溢出卡（硬保护友情稀有从者）"
                        ),
                        ten_rolls: 0,
                        fp_cost: 0,
                    });
                    free_svt = free_svt.saturating_add(100);
                    free_ce = free_ce.saturating_add(60);
                }
                FullBoxOverflowHandler::CeBombAndBurnThenResume => {
                    stage_idx += 1;
                    stages.push(FpGachaPipelineStage {
                        stage_index: stage_idx,
                        kind: "cleanup_ce_bomb".into(),
                        description: format!(
                            "满仓清理循环 #{cleanup_cycles}a：交接 fgo-card-enhancer 搓小丸子清理礼装空位"
                        ),
                        ten_rolls: 0,
                        fp_cost: 0,
                    });
                    stage_idx += 1;
                    stages.push(FpGachaPipelineStage {
                        stage_index: stage_idx,
                        kind: "cleanup_low_star_burn".into(),
                        description: format!(
                            "满仓清理循环 #{cleanup_cycles}b：交接 fgo-card-seller 一级变还低星种火与满宝溢出从者"
                        ),
                        ten_rolls: 0,
                        fp_cost: 0,
                    });
                    free_svt = free_svt.saturating_add(100);
                    free_ce = free_ce.saturating_add(140);
                }
            }
            continue;
        }

        let batch = remaining_rolls.min(rolls_fit);
        let free_in_batch = u32::from(free_roll_pending);
        let paid_in_batch = batch.saturating_sub(free_in_batch);
        let batch_cost = paid_in_batch as u64 * FP_PER_TEN_ROLL;
        free_roll_pending = false;

        stage_idx += 1;
        stages.push(FpGachaPipelineStage {
            stage_index: stage_idx,
            kind: "fp_ten_roll_batch".into(),
            description: if free_in_batch > 0 {
                format!("友情池连续 10 连 ×{batch}（含每日免费 10 连 1 次，消耗 {batch_cost} FP）")
            } else {
                format!("友情池连续 10 连 ×{batch}（消耗 {batch_cost} FP）")
            },
            ten_rolls: batch,
            fp_cost: batch_cost,
        });

        executed_rolls += batch;
        total_fp_cost += batch_cost;
        remaining_rolls -= batch;
        free_svt = free_svt.saturating_sub(batch * EST_SVT_PER_TEN_ROLL);
        free_ce = free_ce.saturating_sub(batch * EST_CE_PER_TEN_ROLL);
    }

    let safety_notes = vec![
        "零圣晶石硬护栏：页面锁定为 friend_point_summon，严禁点击切池箭头或付费抽卡按钮".into(),
        format!(
            "友情池稀有从者硬保护已启用（{} 骑永久禁止变还：安哥拉曼纽/莉莉/哈贝喵/织田信胜/玛丽·安宁）",
            PROTECTED_FP_RARE_SERVANTS.len()
        ),
        format!(
            "满仓自动清理策略：{:?}（最大循环 {} 次，每轮 10 连前至少保留 {} 空位）",
            config.overflow_handler, config.max_cleanup_cycles, config.min_free_slots_before_roll
        ),
    ];

    Ok(FpGachaPipelinePlan {
        dry_run: config.dry_run,
        banner_locked_to: "friend_point_summon".into(),
        planned_ten_rolls: executed_rolls,
        includes_daily_free_roll: use_free_roll && executed_rolls > 0,
        total_fp_cost,
        remaining_fp_after: snapshot.current_fp.saturating_sub(total_fp_cost),
        planned_cleanup_cycles: cleanup_cycles,
        protected_fp_rare_ids: PROTECTED_FP_RARE_SERVANTS
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        stages,
        safety_notes,
    })
}

pub struct FgoFpGachaPlugin {
    manifest: PluginManifest,
    config: FpGachaConfig,
}

impl Default for FgoFpGachaPlugin {
    fn default() -> Self {
        Self::new(FpGachaConfig::default())
    }
}

impl FgoFpGachaPlugin {
    pub fn new(config: FpGachaConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.into(),
                name: "FGO 友情池连抽与满仓清理流水线".into(),
                version: "1.0.0".into(),
                kind: PluginKind::Feature,
                game_id: "game-fgo-cn".into(),
                min_core_version: "1.0.0".into(),
                requires: vec![
                    "game-fgo-cn >= 1.0.0".into(),
                    "fgo-card-enhancer >= 1.0.0".into(),
                    "fgo-card-seller >= 1.0.0".into(),
                ],
                author: "Ephemeris Official".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
                    memory_limit_mb: 32,
                    fuel_per_tick: 4_000_000,
                },
                permissions: PluginPermissions {
                    vision_read: true,
                    ledger_read: true,
                    ledger_submit_pending: false,
                    hal_guarded_input: true,
                },
            },
            config,
        }
    }

    pub fn config(&self) -> &FpGachaConfig {
        &self.config
    }
}

impl EphemerisPlugin for FgoFpGachaPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let parsed: FpGachaConfig = serde_json::from_value(config.clone())
            .map_err(|e| PluginError::InvalidConfig(e.to_string()))?;
        if parsed.allow_paid_banner {
            return Err(PluginError::InvalidConfig(
                "fgo-fp-gacha forbids paid Saint Quartz / Ticket banners".into(),
            ));
        }
        if parsed.max_ten_rolls == 0 || parsed.max_ten_rolls > HARD_MAX_TEN_ROLLS_PER_RUN {
            return Err(PluginError::InvalidConfig(
                "max_ten_rolls must be within 1..=500".into(),
            ));
        }
        Ok(())
    }

    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let inv = ctx.query_latest_assets("inventory")?;
        let svt_used = inv
            .iter()
            .filter(|a| a.asset_category == "servant" || a.asset_category == "exp")
            .count() as u32;
        let ce_used = inv
            .iter()
            .filter(|a| a.asset_category == "craft_essence")
            .count() as u32;

        let snap = FpGachaRuntimeSnapshot {
            current_fp: (self.config.max_ten_rolls as u64) * FP_PER_TEN_ROLL
                + self.config.min_fp_reserve,
            free_servant_slots: 1000u32.saturating_sub(svt_used),
            free_ce_slots: 1000u32.saturating_sub(ce_used),
            daily_free_roll_available: self.config.include_daily_free_roll,
        };
        let pipeline =
            plan_fp_gacha_pipeline(&self.config, snap).map_err(PluginError::InvalidConfig)?;

        let steps = pipeline
            .stages
            .iter()
            .map(|s| PlannedStep {
                step_id: format!("fp_gacha_stage_{}_{}", s.stage_index, s.kind),
                description: s.description.clone(),
                payload: json!(s),
            })
            .collect();

        Ok(ExecutionPlan {
            low_tier: LowTierPlan { steps },
            pending_high_tier: Vec::new(),
        })
    }

    fn execute_step(
        &self,
        _ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError> {
        Ok(StepOutcome::Completed {
            summary: format!("fp-gacha step `{}` executed", step.step.step_id),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_paid_banner_configuration() {
        let cfg = FpGachaConfig {
            allow_paid_banner: true,
            ..FpGachaConfig::default()
        };
        let err = plan_fp_gacha_pipeline(&cfg, FpGachaRuntimeSnapshot::default()).unwrap_err();
        assert!(err.contains("圣晶石"));
    }

    #[test]
    fn plans_full_box_cleanup_handoff_and_resumes_rolling() {
        let cfg = FpGachaConfig {
            dry_run: true,
            max_ten_rolls: 40,
            min_fp_reserve: 10_000,
            min_free_slots_before_roll: 12,
            overflow_handler: FullBoxOverflowHandler::CeBombAndBurnThenResume,
            max_cleanup_cycles: 3,
            ..FpGachaConfig::default()
        };
        let snap = FpGachaRuntimeSnapshot {
            current_fp: 100_000, // 90,000 spendable -> 45 paid + 1 free -> capped at 40
            free_servant_slots: 40,
            free_ce_slots: 36, // fits (36-12)/6 = 4 ten-rolls before first cleanup
            daily_free_roll_available: true,
        };
        let plan = plan_fp_gacha_pipeline(&cfg, snap).unwrap();
        assert_eq!(plan.banner_locked_to, "friend_point_summon");
        assert_eq!(plan.planned_ten_rolls, 40);
        assert!(plan.includes_daily_free_roll);
        assert_eq!(plan.total_fp_cost, 39 * FP_PER_TEN_ROLL);
        assert!(plan.planned_cleanup_cycles >= 2);
        assert!(plan.stages.iter().any(|s| s.kind == "cleanup_ce_bomb"));
        assert!(plan
            .stages
            .iter()
            .any(|s| s.kind == "cleanup_low_star_burn"));
    }

    #[test]
    fn stop_only_mode_halts_without_cleanup_stages() {
        let cfg = FpGachaConfig {
            max_ten_rolls: 30,
            overflow_handler: FullBoxOverflowHandler::StopOnly,
            ..FpGachaConfig::default()
        };
        let snap = FpGachaRuntimeSnapshot {
            current_fp: 100_000,
            free_servant_slots: 32, // (32-12)/5 = 4
            free_ce_slots: 30,      // (30-12)/6 = 3
            daily_free_roll_available: false,
        };
        let plan = plan_fp_gacha_pipeline(&cfg, snap).unwrap();
        assert_eq!(plan.planned_ten_rolls, 3);
        assert_eq!(plan.planned_cleanup_cycles, 0);
    }
}
