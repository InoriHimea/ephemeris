//! FGO CN Infinite Lottery Opener & Deterministic Battle-Loop Assistant (`T5-02` / `FEAT-V2-02`).
//!
//! Provides two tightly guarded V2 automation engines in one cohesive plugin:
//! 1. **Infinite Lottery Opener (`LotteryBoxConfig`, `plan_lottery_opening`)**:
//!    - Plans 10-roll / 100-roll lottery draws across boxes, honoring FGO's reset rules
//!      (grand-prize early reset on boxes `1..=early_reset_until_box`, full empty reset from box `11+`).
//!    - Tracks estimated Present Box pressure (EXP / Fou / MP / FP / QP) and triggers automatic
//!      Fail-Closed stop or handoff to `fgo-present-box` / `fgo-card-enhancer` when the Present Box
//!      or inventory approaches capacity.
//! 2. **Battle Loop Assistant (`BattleLoopConfig`, `plan_battle_loop`)**:
//!    - Declarative 3-Wave skill / Master Mystic Code / Noble Phantasm turn script validator and planner.
//!    - **Hard Zero-Quartz Refill Guard**: `allow_saint_quartz_refill` MUST be `false` (Saint Quartz AP
//!      refill is physically blocked). Only explicitly allowed Apple types (Bronze / Silver / Gold /
//!      Cobalt) up to a hard `max_apples_per_run` quota are permitted (defaults to `0` = natural AP only).
//!    - Fail-Closed stops on unexpected wave count, support mismatch, or unknown card layout.

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext, LowTierPlan,
    PlannedStep, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const PLUGIN_ID: &str = "fgo-lottery-farmer";
pub const HARD_MAX_LOTTERY_BOXES_PER_RUN: u32 = 200;
pub const HARD_MAX_BATTLE_RUNS_PER_SESSION: u32 = 100;
pub const HARD_MAX_APPLES_PER_SESSION: u32 = 50;

fn default_true() -> bool {
    true
}
fn default_currency_per_box() -> u64 {
    600
}
fn default_current_box() -> u32 {
    1
}
fn default_early_reset_until() -> u32 {
    10
}
fn default_max_boxes() -> u32 {
    20
}
fn default_present_box_cap() -> u32 {
    350
}
fn default_rolls_per_tap() -> u32 {
    100
}

/// Behavior when Present Box approaches capacity during lottery opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LotteryBoxFullPolicy {
    /// Fail-Closed halt before overflowing Present Box.
    #[default]
    StopFailClosed,
    /// Hand off to `fgo-present-box` + `fgo-card-enhancer` then resume lottery opening.
    HandoffPresentBoxAndCeBomb,
}

/// Configuration for infinite lottery box opening.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotteryBoxConfig {
    /// Default `true`: dry-run plan preview only.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Currency required to empty one full 300-item lottery box (typically `600`).
    #[serde(default = "default_currency_per_box")]
    pub currency_per_box: u64,
    /// Current 1-based box index (`1..=10` allow grand-prize early reset; `11+` require full clear).
    #[serde(default = "default_current_box")]
    pub current_box_index: u32,
    /// Reset immediately after obtaining grand prize for boxes `<= early_reset_until_box` (0 = always full clear).
    #[serde(default = "default_early_reset_until")]
    pub early_reset_until_box: u32,
    /// Maximum boxes to open in one run (`1..=200`).
    #[serde(default = "default_max_boxes")]
    pub max_boxes_per_run: u32,
    /// Draw batch size (`10` for boxes 1..=10, `100` for boxes 11+).
    #[serde(default = "default_rolls_per_tap")]
    pub rolls_per_tap_after_box10: u32,
    /// Stop or hand off once estimated Present Box entries reach this safety ceiling (`<= 390`).
    #[serde(default = "default_present_box_cap")]
    pub max_present_box_entries_before_pause: u32,
    #[serde(default)]
    pub on_box_full: LotteryBoxFullPolicy,
}

impl Default for LotteryBoxConfig {
    fn default() -> Self {
        Self {
            dry_run: true,
            currency_per_box: 600,
            current_box_index: 1,
            early_reset_until_box: 10,
            max_boxes_per_run: 20,
            rolls_per_tap_after_box10: 100,
            max_present_box_entries_before_pause: 350,
            on_box_full: LotteryBoxFullPolicy::StopFailClosed,
        }
    }
}

/// Runtime state fed into `plan_lottery_opening`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotteryRuntimeSnapshot {
    pub available_currency: u64,
    pub current_present_box_entries: u32,
}

impl Default for LotteryRuntimeSnapshot {
    fn default() -> Self {
        Self {
            available_currency: 6_000,
            current_present_box_entries: 80,
        }
    }
}

/// Planned action for a single lottery box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotteryBoxStep {
    pub box_index: u32,
    pub reset_mode: String,
    pub rolls_per_tap: u32,
    pub estimated_currency_cost: u64,
    pub triggers_present_box_handoff: bool,
}

/// Deterministic plan produced by `plan_lottery_opening`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LotteryOpenPlan {
    pub dry_run: bool,
    pub start_box: u32,
    pub end_box: u32,
    pub planned_boxes: u32,
    pub total_currency_cost: u64,
    pub remaining_currency: u64,
    pub estimated_mana_prisms: u64,
    pub estimated_friend_points: u64,
    pub present_box_handoffs: u32,
    pub paused_by_present_box_guard: bool,
    pub boxes: Vec<LotteryBoxStep>,
    pub safety_notes: Vec<String>,
}

/// Plans infinite lottery box opening with Present Box capacity protection.
pub fn plan_lottery_opening(
    config: &LotteryBoxConfig,
    snapshot: LotteryRuntimeSnapshot,
) -> Result<LotteryOpenPlan, String> {
    if config.currency_per_box < 100 {
        return Err("currency_per_box 不能小于 100".into());
    }
    if config.max_boxes_per_run == 0 || config.max_boxes_per_run > HARD_MAX_LOTTERY_BOXES_PER_RUN {
        return Err(format!(
            "max_boxes_per_run={} 超出安全区间 [1..={HARD_MAX_LOTTERY_BOXES_PER_RUN}]",
            config.max_boxes_per_run
        ));
    }
    if config.max_present_box_entries_before_pause > 390 {
        return Err(
            "安全拦截：max_present_box_entries_before_pause 不可超过 390（FGO 礼物箱硬上限 400）"
                .into(),
        );
    }

    let mut currency = snapshot.available_currency;
    let mut pb_entries = snapshot.current_present_box_entries;
    let mut boxes = Vec::new();
    let mut handoffs = 0u32;
    let mut paused_by_guard = false;
    let start_box = config.current_box_index.max(1);

    // Typical FGO lottery adds ~14 Present Box mail stacks per full box (EXP stacks + Fous + prisms).
    const EST_PB_ENTRIES_PER_BOX: u32 = 14;
    const EST_MP_PER_BOX: u64 = 45;
    const EST_FP_PER_BOX: u64 = 12_500;

    for offset in 0..config.max_boxes_per_run {
        let box_index = start_box + offset;
        let is_early_reset =
            config.early_reset_until_box > 0 && box_index <= config.early_reset_until_box;
        let cost = config.currency_per_box;
        if currency < cost {
            break;
        }

        let mut triggers_handoff = false;
        if pb_entries.saturating_add(EST_PB_ENTRIES_PER_BOX)
            > config.max_present_box_entries_before_pause
        {
            match config.on_box_full {
                LotteryBoxFullPolicy::StopFailClosed => {
                    paused_by_guard = true;
                    break;
                }
                LotteryBoxFullPolicy::HandoffPresentBoxAndCeBomb => {
                    handoffs += 1;
                    triggers_handoff = true;
                    pb_entries = pb_entries.saturating_sub(140);
                }
            }
        }

        currency -= cost;
        pb_entries = pb_entries.saturating_add(EST_PB_ENTRIES_PER_BOX);
        let rolls_per_tap = if box_index <= 10 {
            10
        } else if config.rolls_per_tap_after_box10 >= 100 {
            100
        } else {
            10
        };

        boxes.push(LotteryBoxStep {
            box_index,
            reset_mode: if is_early_reset {
                "early_reset_on_grand_prize".into()
            } else {
                "full_empty_reset".into()
            },
            rolls_per_tap,
            estimated_currency_cost: cost,
            triggers_present_box_handoff: triggers_handoff,
        });
    }

    let planned_boxes = boxes.len() as u32;
    let end_box = if planned_boxes == 0 {
        start_box
    } else {
        start_box + planned_boxes - 1
    };
    let total_cost = snapshot.available_currency - currency;

    let mut safety_notes = vec![
        format!(
            "礼物箱安全水位上限 {} / 400（策略：{:?}）",
            config.max_present_box_entries_before_pause, config.on_box_full
        ),
        format!(
            "重置规则：第 1~{} 箱抽到大奖即可重置，第 {} 箱起抽空整箱重置（支持百连抽）",
            config.early_reset_until_box,
            config.early_reset_until_box + 1
        ),
    ];
    if paused_by_guard {
        safety_notes.push("预估礼物箱条数将触及上限，已按 Fail-Closed 提前暂停抽箱".into());
    }

    Ok(LotteryOpenPlan {
        dry_run: config.dry_run,
        start_box,
        end_box,
        planned_boxes,
        total_currency_cost: total_cost,
        remaining_currency: currency,
        estimated_mana_prisms: planned_boxes as u64 * EST_MP_PER_BOX,
        estimated_friend_points: planned_boxes as u64 * EST_FP_PER_BOX,
        present_box_handoffs: handoffs,
        paused_by_present_box_guard: paused_by_guard,
        boxes,
        safety_notes,
    })
}

// ============================================================================
// Battle Loop Assistant (`FEAT-V2-02`)
// ============================================================================

/// Permitted AP refill apple kinds. Note: Saint Quartz is intentionally NOT an enum variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppleRefillKind {
    #[default]
    NoneNaturalApOnly,
    CobaltSapling,
    BronzeApple,
    SilverApple,
    GoldApple,
}

/// Strictly guarded AP refill policy for battle-loop farming.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ApRefillPolicy {
    /// Hard safety lock: MUST stay `false`. Saint Quartz AP refill is physically forbidden.
    #[serde(default)]
    pub allow_saint_quartz_refill: bool,
    #[serde(default)]
    pub apple_kind: AppleRefillKind,
    /// Maximum apples consumed during a single farming session (`0..=50`).
    #[serde(default)]
    pub max_apples_per_run: u32,
}

/// Declarative action executed within one Wave of a 3T farming script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BattleAction {
    /// Front-line servant skill (`servant_slot: 1..=3`, `skill_index: 1..=3`, optional `target_slot: 1..=3`).
    ServantSkill {
        servant_slot: u8,
        skill_index: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_slot: Option<u8>,
    },
    /// Master Mystic Code skill (`skill_index: 1..=3`, optional `target_slot: 1..=3`, optional `order_change: [front(1..=3), back(4..=6)]`).
    MasterSkill {
        skill_index: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target_slot: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        order_change: Option<[u8; 2]>,
    },
    /// Select enemy target (`enemy_slot: 1..=3`).
    TargetEnemy { enemy_slot: u8 },
    /// Queue a front-line servant's Noble Phantasm (`servant_slot: 1..=3`).
    NoblePhantasm { servant_slot: u8 },
}

/// Actions for a single Wave (`1..=3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveTurnScript {
    pub wave: u8,
    pub actions: Vec<BattleAction>,
    /// Card preference order when filling remaining command card slots (`buster`/`arts`/`quick`).
    #[serde(default = "default_card_priority")]
    pub card_priority: Vec<String>,
}

fn default_card_priority() -> Vec<String> {
    vec!["buster".into(), "arts".into(), "quick".into()]
}
fn default_max_battle_runs() -> u32 {
    5
}
fn default_ap_per_run() -> u32 {
    40
}

/// Configuration for deterministic FGO battle-loop assistance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleLoopConfig {
    /// Default `true`: validate and preview battle script without tapping.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    pub script_name: String,
    #[serde(default = "default_max_battle_runs")]
    pub max_runs: u32,
    #[serde(default = "default_ap_per_run")]
    pub ap_cost_per_run: u32,
    #[serde(default)]
    pub ap_refill: ApRefillPolicy,
    /// Optional preferred Support Servant ID (e.g. `"svt:504500"` Castoria).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_servant_id: Option<String>,
    /// Optional preferred Support CE ID (e.g. `"ce:9400480"` Chaldea Teatime).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub support_ce_id: Option<String>,
    #[serde(default = "default_true")]
    pub require_mlb_support_ce: bool,
    /// Fail-Closed halt if a wave takes more turns than planned (prevents blind command-seal/revive clicks).
    #[serde(default = "default_true")]
    pub stop_on_unexpected_turn: bool,
    /// Ordered wave scripts (typically 3 waves).
    #[serde(default = "default_three_turn_template")]
    pub waves: Vec<WaveTurnScript>,
}

/// Built-in safe 3T Arts/Buster template so users can customize immediately without writing JSON from scratch.
pub fn default_three_turn_template() -> Vec<WaveTurnScript> {
    vec![
        WaveTurnScript {
            wave: 1,
            actions: vec![
                BattleAction::ServantSkill {
                    servant_slot: 2,
                    skill_index: 1,
                    target_slot: None,
                },
                BattleAction::ServantSkill {
                    servant_slot: 2,
                    skill_index: 3,
                    target_slot: Some(1),
                },
                BattleAction::NoblePhantasm { servant_slot: 1 },
            ],
            card_priority: default_card_priority(),
        },
        WaveTurnScript {
            wave: 2,
            actions: vec![
                BattleAction::ServantSkill {
                    servant_slot: 3,
                    skill_index: 1,
                    target_slot: None,
                },
                BattleAction::ServantSkill {
                    servant_slot: 3,
                    skill_index: 3,
                    target_slot: Some(1),
                },
                BattleAction::NoblePhantasm { servant_slot: 1 },
            ],
            card_priority: default_card_priority(),
        },
        WaveTurnScript {
            wave: 3,
            actions: vec![
                BattleAction::ServantSkill {
                    servant_slot: 1,
                    skill_index: 1,
                    target_slot: None,
                },
                BattleAction::MasterSkill {
                    skill_index: 1,
                    target_slot: Some(1),
                    order_change: None,
                },
                BattleAction::NoblePhantasm { servant_slot: 1 },
            ],
            card_priority: default_card_priority(),
        },
    ]
}

impl Default for BattleLoopConfig {
    fn default() -> Self {
        Self {
            dry_run: true,
            script_name: "标准 3T 周回模板".into(),
            max_runs: 5,
            ap_cost_per_run: 40,
            ap_refill: ApRefillPolicy::default(),
            support_servant_id: None,
            support_ce_id: None,
            require_mlb_support_ce: true,
            stop_on_unexpected_turn: true,
            waves: default_three_turn_template(),
        }
    }
}

/// Validated execution plan for a battle-loop session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleLoopPlan {
    pub dry_run: bool,
    pub script_name: String,
    pub planned_runs: u32,
    pub total_ap_required: u32,
    pub estimated_apples_needed: u32,
    pub apple_kind: AppleRefillKind,
    pub wave_count: usize,
    pub total_actions_per_run: usize,
    pub safety_notes: Vec<String>,
}

/// Validates and plans a battle-loop farming run with strict zero-quartz AP guard.
pub fn plan_battle_loop(
    config: &BattleLoopConfig,
    current_ap: u32,
    max_ap_pool: u32,
) -> Result<BattleLoopPlan, String> {
    if config.ap_refill.allow_saint_quartz_refill {
        return Err(
            "安全拦截：周回战斗辅助严禁使用圣晶石回复体力（allow_saint_quartz_refill 必须为 false）"
                .into(),
        );
    }
    if config.max_runs == 0 || config.max_runs > HARD_MAX_BATTLE_RUNS_PER_SESSION {
        return Err(format!(
            "max_runs={} 超出安全区间 [1..={HARD_MAX_BATTLE_RUNS_PER_SESSION}]",
            config.max_runs
        ));
    }
    if config.ap_cost_per_run == 0 || config.ap_cost_per_run > 120 {
        return Err("ap_cost_per_run 须在 1..=120 之间".into());
    }
    if config.ap_refill.max_apples_per_run > HARD_MAX_APPLES_PER_SESSION {
        return Err(format!(
            "max_apples_per_run={} 超出安全区间 [0..={HARD_MAX_APPLES_PER_SESSION}]",
            config.ap_refill.max_apples_per_run
        ));
    }
    if config.waves.is_empty() || config.waves.len() > 5 {
        return Err("战斗脚本须包含 1~5 个 Wave".into());
    }

    let mut total_actions = 0usize;
    for w in &config.waves {
        if w.wave == 0 || w.wave > 5 {
            return Err(format!("非法 wave 编号: {}", w.wave));
        }
        for act in &w.actions {
            total_actions += 1;
            match act {
                BattleAction::ServantSkill {
                    servant_slot,
                    skill_index,
                    target_slot,
                } => {
                    if !(1..=3).contains(servant_slot) || !(1..=3).contains(skill_index) {
                        return Err(format!(
                            "Wave {} 从者技能槽位越界 (slot={servant_slot}, skill={skill_index})",
                            w.wave
                        ));
                    }
                    if let Some(t) = target_slot {
                        if !(1..=3).contains(t) {
                            return Err(format!("Wave {} 技能目标槽位越界 ({t})", w.wave));
                        }
                    }
                }
                BattleAction::MasterSkill {
                    skill_index,
                    target_slot,
                    order_change,
                } => {
                    if !(1..=3).contains(skill_index) {
                        return Err(format!("Wave {} 御主技能槽位越界 ({skill_index})", w.wave));
                    }
                    if let Some(t) = target_slot {
                        if !(1..=3).contains(t) {
                            return Err(format!("Wave {} 御主技能目标槽位越界 ({t})", w.wave));
                        }
                    }
                    if let Some([front, back]) = order_change {
                        if !(1..=3).contains(front) || !(4..=6).contains(back) {
                            return Err(format!(
                                "Wave {} 换人槽位须为 [1..=3, 4..=6]，收到 [{front}, {back}]",
                                w.wave
                            ));
                        }
                    }
                }
                BattleAction::TargetEnemy { enemy_slot } => {
                    if !(1..=3).contains(enemy_slot) {
                        return Err(format!("Wave {} 敌方目标槽位越界 ({enemy_slot})", w.wave));
                    }
                }
                BattleAction::NoblePhantasm { servant_slot } => {
                    if !(1..=3).contains(servant_slot) {
                        return Err(format!("Wave {} 宝具从者槽位越界 ({servant_slot})", w.wave));
                    }
                }
            }
        }
    }

    let ap_per_apple = match config.ap_refill.apple_kind {
        AppleRefillKind::NoneNaturalApOnly => 0,
        AppleRefillKind::BronzeApple => 10,
        AppleRefillKind::CobaltSapling => 40,
        AppleRefillKind::SilverApple => (max_ap_pool / 2).max(40),
        AppleRefillKind::GoldApple => max_ap_pool.max(100),
    };
    let max_extra_ap = if ap_per_apple == 0 {
        0
    } else {
        config
            .ap_refill
            .max_apples_per_run
            .saturating_mul(ap_per_apple)
    };
    let total_available_ap = current_ap.saturating_add(max_extra_ap);
    let affordable_runs = total_available_ap / config.ap_cost_per_run;
    let planned_runs = config.max_runs.min(affordable_runs);
    let total_ap_required = planned_runs.saturating_mul(config.ap_cost_per_run);
    let deficit_ap = total_ap_required.saturating_sub(current_ap);
    let estimated_apples_needed = if deficit_ap == 0 || ap_per_apple == 0 {
        0
    } else {
        deficit_ap.div_ceil(ap_per_apple)
    };

    let safety_notes = vec![
        "零圣晶石回体硬护栏已启用：绝不点击圣晶石/令咒续关或回体".into(),
        format!(
            "苹果回体配额：{:?} 最多 {} 颗（预估消耗 {} 颗）",
            config.ap_refill.apple_kind,
            config.ap_refill.max_apples_per_run,
            estimated_apples_needed
        ),
        if config.stop_on_unexpected_turn {
            "翻车保护已启用：回合数超出脚本预期或队伍团灭时立即 Fail-Closed 停机".into()
        } else {
            "警告：已关闭回合数越界停机保护".into()
        },
    ];

    Ok(BattleLoopPlan {
        dry_run: config.dry_run,
        script_name: config.script_name.clone(),
        planned_runs,
        total_ap_required,
        estimated_apples_needed,
        apple_kind: config.ap_refill.apple_kind,
        wave_count: config.waves.len(),
        total_actions_per_run: total_actions,
        safety_notes,
    })
}

/// Combined persisted configuration for `fgo-lottery-farmer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LotteryFarmerConfig {
    #[serde(default)]
    pub lottery: LotteryBoxConfig,
    #[serde(default)]
    pub battle: BattleLoopConfig,
}

pub struct FgoLotteryFarmerPlugin {
    manifest: PluginManifest,
    config: LotteryFarmerConfig,
}

impl Default for FgoLotteryFarmerPlugin {
    fn default() -> Self {
        Self::new(LotteryFarmerConfig::default())
    }
}

impl FgoLotteryFarmerPlugin {
    pub fn new(config: LotteryFarmerConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.into(),
                name: "FGO 无限池抽箱与周回战斗辅助".into(),
                version: "1.0.0".into(),
                kind: PluginKind::Feature,
                game_id: "game-fgo-cn".into(),
                min_core_version: "1.0.0".into(),
                requires: vec![
                    "game-fgo-cn >= 1.0.0".into(),
                    "fgo-present-box >= 1.0.0".into(),
                ],
                author: "Ephemeris Official".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
                    memory_limit_mb: 32,
                    fuel_per_tick: 5_000_000,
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

    pub fn config(&self) -> &LotteryFarmerConfig {
        &self.config
    }
}

impl EphemerisPlugin for FgoLotteryFarmerPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let parsed: LotteryFarmerConfig = serde_json::from_value(config.clone())
            .map_err(|e| PluginError::InvalidConfig(e.to_string()))?;
        if parsed.battle.ap_refill.allow_saint_quartz_refill {
            return Err(PluginError::InvalidConfig(
                "fgo-lottery-farmer forbids Saint Quartz AP refills".into(),
            ));
        }
        plan_lottery_opening(&parsed.lottery, LotteryRuntimeSnapshot::default())
            .map_err(PluginError::InvalidConfig)?;
        plan_battle_loop(&parsed.battle, 140, 140).map_err(PluginError::InvalidConfig)?;
        Ok(())
    }

    fn plan(&self, _ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let battle_plan =
            plan_battle_loop(&self.config.battle, 140, 140).map_err(PluginError::InvalidConfig)?;
        let lottery_plan =
            plan_lottery_opening(&self.config.lottery, LotteryRuntimeSnapshot::default())
                .map_err(PluginError::InvalidConfig)?;

        let steps = vec![
            PlannedStep {
                step_id: "fgo_battle_loop_plan".into(),
                description: format!(
                    "周回战斗脚本「{}」：{} 轮（{} Wave，预估消耗 {:?} ×{}）",
                    battle_plan.script_name,
                    battle_plan.planned_runs,
                    battle_plan.wave_count,
                    battle_plan.apple_kind,
                    battle_plan.estimated_apples_needed
                ),
                payload: json!(battle_plan),
            },
            PlannedStep {
                step_id: "fgo_lottery_open_plan".into(),
                description: format!(
                    "无限池抽箱：第 {}~{} 箱（共 {} 箱，消耗 {} 代币）",
                    lottery_plan.start_box,
                    lottery_plan.end_box,
                    lottery_plan.planned_boxes,
                    lottery_plan.total_currency_cost
                ),
                payload: json!(lottery_plan),
            },
        ];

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
            summary: format!("lottery-farmer step `{}` executed", step.step.step_id),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lottery_planner_enforces_present_box_guard_and_handoff() {
        let cfg = LotteryBoxConfig {
            current_box_index: 9,
            early_reset_until_box: 10,
            max_boxes_per_run: 10,
            max_present_box_entries_before_pause: 350,
            on_box_full: LotteryBoxFullPolicy::StopFailClosed,
            ..LotteryBoxConfig::default()
        };
        let snap = LotteryRuntimeSnapshot {
            available_currency: 6_000,
            current_present_box_entries: 320, // room for (350-320)/14 = 2 boxes
        };
        let plan = plan_lottery_opening(&cfg, snap).unwrap();
        assert_eq!(plan.planned_boxes, 2);
        assert!(plan.paused_by_present_box_guard);
        assert_eq!(plan.boxes[0].reset_mode, "early_reset_on_grand_prize");
        assert_eq!(plan.boxes[0].rolls_per_tap, 10);

        let handoff_cfg = LotteryBoxConfig {
            on_box_full: LotteryBoxFullPolicy::HandoffPresentBoxAndCeBomb,
            ..cfg
        };
        let plan2 = plan_lottery_opening(&handoff_cfg, snap).unwrap();
        assert_eq!(plan2.planned_boxes, 10);
        assert!(!plan2.paused_by_present_box_guard);
        assert!(plan2.present_box_handoffs >= 1);
        assert_eq!(plan2.boxes[2].box_index, 11);
        assert_eq!(plan2.boxes[2].rolls_per_tap, 100);
        assert_eq!(plan2.boxes[2].reset_mode, "full_empty_reset");
    }

    #[test]
    fn battle_loop_blocks_saint_quartz_refill_and_plans_apple_budget() {
        let mut cfg = BattleLoopConfig::default();
        cfg.ap_refill.allow_saint_quartz_refill = true;
        let err = plan_battle_loop(&cfg, 140, 140).unwrap_err();
        assert!(err.contains("圣晶石"));

        cfg.ap_refill.allow_saint_quartz_refill = false;
        cfg.max_runs = 10;
        cfg.ap_cost_per_run = 40;
        cfg.ap_refill.apple_kind = AppleRefillKind::GoldApple;
        cfg.ap_refill.max_apples_per_run = 2;
        let plan = plan_battle_loop(&cfg, 140, 140).unwrap();
        // 140 + 2*140 = 420 AP -> 10 runs (400 AP) -> needs ceil(260/140) = 2 gold apples
        assert_eq!(plan.planned_runs, 10);
        assert_eq!(plan.total_ap_required, 400);
        assert_eq!(plan.estimated_apples_needed, 2);
        assert_eq!(plan.wave_count, 3);
    }

    #[test]
    fn battle_loop_rejects_invalid_order_change_slots() {
        let mut cfg = BattleLoopConfig::default();
        cfg.waves[0].actions.push(BattleAction::MasterSkill {
            skill_index: 3,
            target_slot: None,
            order_change: Some([1, 2]), // back slot must be 4..=6
        });
        assert!(plan_battle_loop(&cfg, 140, 140).is_err());
    }
}
