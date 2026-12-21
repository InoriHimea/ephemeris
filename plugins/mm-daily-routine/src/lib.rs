//! MementoMori Tier-1 daily harvest planner (`mm-daily-routine`, `FEAT-V2-03`).
//!
//! Covers the core daily zero-diamond-spend harvest loop for MementoMori Global (`zh-TW`):
//! 1. `AutoBattleClaim`       — 冒險・領取自動戰鬥離線收益
//! 2. `FreeFastBattle`        — 冒險・每日免費高速戰鬥（掛載鑽石圖標阻斷護欄）
//! 3. `GiftBoxClaim`          — 禮物箱一鍵領取
//! 4. `FriendPoints`          — 好友點數一鍵送禮/領取
//! 5. `GuildCheckinAndRaid`   — 公會簽到 & 公會討伐免費掃蕩
//! 6. `FountainOfPrayers`     — 試煉・祈願之泉一鍵領取與派遣
//! 7. `TowerOfInfinitySweep`  — 試煉・無窮之塔免費掃蕩
//! 8. `BattleLeagueFree`      — 試煉・競技場免費挑戰（選擇底層對手並跳過動畫）
//! 9. `DailyMissionsClaim`    — 每日/每週任務一鍵領取（最後執行以一次結算全日進度）

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext,
    LogicalPoint, LowTierPlan, PlannedStep, PluginError, PluginKind, PluginManifest,
    PluginPermissions, PluginRuntimeConfig, StepOutcome, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};
use game_mementomori::{MmAnchorProfile, GAME_ID};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PLUGIN_ID: &str = "mm-daily-routine";

/// Ordered Tier-1 daily harvest modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MmDailyTaskId {
    AutoBattleClaim,
    FreeFastBattle,
    GiftBoxClaim,
    FriendPoints,
    GuildCheckinAndRaid,
    FountainOfPrayers,
    TowerOfInfinitySweep,
    BattleLeagueFree,
    DailyMissionsClaim,
}

impl MmDailyTaskId {
    /// Canonical safe execution order (claims daily missions last after all activities complete).
    pub const ALL_ORDERED: &'static [Self] = &[
        Self::AutoBattleClaim,
        Self::FreeFastBattle,
        Self::GiftBoxClaim,
        Self::FriendPoints,
        Self::GuildCheckinAndRaid,
        Self::FountainOfPrayers,
        Self::TowerOfInfinitySweep,
        Self::BattleLeagueFree,
        Self::DailyMissionsClaim,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AutoBattleClaim => "auto_battle_claim",
            Self::FreeFastBattle => "free_fast_battle",
            Self::GiftBoxClaim => "gift_box_claim",
            Self::FriendPoints => "friend_points",
            Self::GuildCheckinAndRaid => "guild_checkin_and_raid",
            Self::FountainOfPrayers => "fountain_of_prayers",
            Self::TowerOfInfinitySweep => "tower_of_infinity_sweep",
            Self::BattleLeagueFree => "battle_league_free",
            Self::DailyMissionsClaim => "daily_missions_claim",
        }
    }

    pub fn title_zh_tw(&self) -> &'static str {
        match self {
            Self::AutoBattleClaim => "冒險・自動戰鬥領獎",
            Self::FreeFastBattle => "冒險・免費高速戰鬥",
            Self::GiftBoxClaim => "禮物箱・一鍵領取",
            Self::FriendPoints => "好友點數・一鍵收發",
            Self::GuildCheckinAndRaid => "公會・簽到與討伐掃蕩",
            Self::FountainOfPrayers => "試煉・祈願之泉收派",
            Self::TowerOfInfinitySweep => "試煉・無窮之塔掃蕩",
            Self::BattleLeagueFree => "試煉・競技場免費挑戰",
            Self::DailyMissionsClaim => "任務・每日獎勵一鍵領取",
        }
    }

    pub fn parse_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto_battle_claim" | "idle" => Some(Self::AutoBattleClaim),
            "free_fast_battle" | "fast_battle" => Some(Self::FreeFastBattle),
            "gift_box_claim" | "gift" | "mail" => Some(Self::GiftBoxClaim),
            "friend_points" | "friends" => Some(Self::FriendPoints),
            "guild_checkin_and_raid" | "guild" => Some(Self::GuildCheckinAndRaid),
            "fountain_of_prayers" | "fountain" => Some(Self::FountainOfPrayers),
            "tower_of_infinity_sweep" | "tower" => Some(Self::TowerOfInfinitySweep),
            "battle_league_free" | "arena" | "battle_league" => Some(Self::BattleLeagueFree),
            "daily_missions_claim" | "missions" => Some(Self::DailyMissionsClaim),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_one() -> u32 {
    1
}
fn default_three() -> u32 {
    3
}
fn default_five() -> u32 {
    5
}
fn default_jitter() -> f32 {
    6.0
}
fn default_delay_ms() -> u64 {
    950
}

/// Runtime configuration for `mm-daily-routine` (strictly fail-closed defaults).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmDailyConfig {
    /// Selected harvest tasks; empty means all `MmDailyTaskId::ALL_ORDERED`.
    #[serde(default)]
    pub tasks: Vec<MmDailyTaskId>,
    /// Default `true`: trial-run preview only, zero clicks sent to MuMu 12.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Hard safety lock: NEVER allow paid diamond clicks in daily harvest by default.
    #[serde(default)]
    pub allow_diamond_spend: bool,
    /// Require `MmAnchorProfile::calibrated == true` before allowing live taps.
    #[serde(default = "default_true")]
    pub require_calibrated_anchors: bool,
    /// When true, skips stages whose entry red-dot anchor shows no notification badge.
    #[serde(default)]
    pub only_when_red_dot_present: bool,
    /// Maximum free fast-battle executions (capped at 1 when `allow_diamond_spend == false`).
    #[serde(default = "default_one")]
    pub max_fast_battle_runs: u32,
    /// Maximum Tower of Infinity daily sweeps (capped at 3).
    #[serde(default = "default_three")]
    pub max_tower_sweeps: u32,
    /// Maximum Battle League daily free attempts (capped at 5).
    #[serde(default = "default_five")]
    pub max_arena_battles: u32,
    /// Bounded human-like tap coordinate jitter radius in canonical 1080p pixels (0..=12).
    #[serde(default = "default_jitter")]
    pub jitter_radius_px: f32,
    /// Minimum post-tap settle delay in milliseconds (human-paced throttle).
    #[serde(default = "default_delay_ms")]
    pub step_delay_ms: u64,
}

impl Default for MmDailyConfig {
    fn default() -> Self {
        Self {
            tasks: MmDailyTaskId::ALL_ORDERED.to_vec(),
            dry_run: true,
            allow_diamond_spend: false,
            require_calibrated_anchors: true,
            only_when_red_dot_present: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            jitter_radius_px: 6.0,
            step_delay_ms: 950,
        }
    }
}

/// One guarded tap action within a daily harvest stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmTapAction {
    pub label_zh_tw: String,
    pub anchor_key: String,
    pub target: LogicalPoint,
    pub settle_ms: u64,
    /// If set and `allow_diamond_spend == false`, runner checks this ROI for diamond icon BEFORE tapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diamond_guard_roi_key: Option<String>,
    /// If true, skips this tap gracefully when button appears greyed-out/disabled.
    #[serde(default)]
    pub skip_if_button_disabled: bool,
    /// If true, a tap that leaves the screen unchanged is normal (closing a popup that is not open,
    /// "confirming" the tab the game is already on) and must not count as a failed step.
    #[serde(default)]
    pub tolerate_no_change: bool,
}

/// Anchors whose tap is legitimately a no-op when the screen is already in the target state.
fn anchor_tolerates_no_change(anchor_key: &str) -> bool {
    matches!(
        anchor_key,
        "reward_dismiss_tap" | "modal_close" | "back_button"
    ) || anchor_key.starts_with("nav_")
}

/// Complete execution plan for one Tier-1 harvest task stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmHarvestStagePlan {
    pub task_id: MmDailyTaskId,
    pub title_zh_tw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_dot_anchor_key: Option<String>,
    pub actions: Vec<MmTapAction>,
    pub safety_notes: Vec<String>,
}

fn push_action(
    actions: &mut Vec<MmTapAction>,
    profile: &MmAnchorProfile,
    anchor_key: &str,
    label_zh_tw: &str,
    settle_ms: u64,
    diamond_guard_roi_key: Option<&str>,
    skip_if_button_disabled: bool,
) -> Result<(), String> {
    let target = profile
        .anchor_center(anchor_key)
        .ok_or_else(|| format!("缺少必要錨點 `{anchor_key}`（請重置或補齊 mm_anchors.json）"))?;

    if target.x < 0.0 || target.y < 0.0 || target.x > LOGICAL_WIDTH || target.y > LOGICAL_HEIGHT {
        return Err(format!(
            "錨點 `{anchor_key}` 座標 ({:.1}, {:.1}) 超出 1920x1080 邊界",
            target.x, target.y
        ));
    }

    if let Some(zone) = profile.point_in_forbidden_zone(target) {
        return Err(format!(
            "安全攔截：錨點 `{anchor_key}` ({:.1}, {:.1}) 落入禁止區 `{}`（{}），已阻斷規劃",
            target.x, target.y, zone.id, zone.label
        ));
    }

    actions.push(MmTapAction {
        label_zh_tw: label_zh_tw.to_owned(),
        anchor_key: anchor_key.to_owned(),
        target,
        settle_ms,
        diamond_guard_roi_key: diamond_guard_roi_key.map(str::to_owned),
        skip_if_button_disabled,
        tolerate_no_change: anchor_tolerates_no_change(anchor_key),
    });
    Ok(())
}

/// Deterministically plans and safety-validates the MementoMori daily harvest stages.
///
/// Guarantees:
/// - Rejects any tap falling inside `profile.forbidden_zones` (e.g. Gacha / Diamond Top-up).
/// - Rejects `allow_diamond_spend == true` unless explicitly allowed (and caps free runs safely).
/// - Attaches `diamond_guard_roi_key` on every button that could turn into a paid diamond action.
pub fn plan_daily_harvest(
    config: &MmDailyConfig,
    profile: &MmAnchorProfile,
) -> Result<Vec<MmHarvestStagePlan>, String> {
    if config.allow_diamond_spend {
        return Err(
            "收菜試運行插件嚴禁自動消耗鑽石（allow_diamond_spend 必須為 false）；涉及花鑽操作請走 Tier-2 人工審閱。".into(),
        );
    }

    let delay = config.step_delay_ms.clamp(450, 5_000);
    let selected: Vec<MmDailyTaskId> = if config.tasks.is_empty() {
        MmDailyTaskId::ALL_ORDERED.to_vec()
    } else {
        let wanted: HashSet<MmDailyTaskId> = config.tasks.iter().copied().collect();
        MmDailyTaskId::ALL_ORDERED
            .iter()
            .copied()
            .filter(|id| wanted.contains(id))
            .collect()
    };

    let mut stages = Vec::with_capacity(selected.len());

    for task_id in selected {
        let mut actions = Vec::new();
        let mut safety_notes = Vec::new();
        let red_dot_anchor_key: Option<String>;

        match task_id {
            MmDailyTaskId::AutoBattleClaim => {
                red_dot_anchor_key = Some("adventure_idle_chest".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_adventure",
                    "切換至冒險頁面",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "adventure_idle_chest",
                    "打開自動戰鬥寶箱",
                    delay + 200,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "adventure_claim_idle",
                    "領取自動戰鬥收益",
                    delay + 300,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉獎勵彈窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("純無損離線收益領取，絕不觸碰鑽石按鈕".into());
            }
            MmDailyTaskId::FreeFastBattle => {
                red_dot_anchor_key = Some("adventure_fast_battle_open".into());
                let runs = config.max_fast_battle_runs.clamp(1, 1);
                push_action(
                    &mut actions,
                    profile,
                    "nav_adventure",
                    "確認位於冒險頁面",
                    delay + 250,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "adventure_fast_battle_open",
                    "打開高速戰鬥彈窗",
                    delay + 250,
                    None,
                    false,
                )?;
                for idx in 1..=runs {
                    push_action(
                        &mut actions,
                        profile,
                        "adventure_fast_battle_execute",
                        &format!("執行免費高速戰鬥（第 {idx}/{runs} 次）"),
                        delay + 450,
                        Some("adventure_fast_battle_price_roi"),
                        true,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        "關閉高速戰鬥結算彈窗",
                        delay,
                        None,
                        false,
                    )?;
                }
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉高速戰鬥彈窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "已掛載鑽石圖標 Fail-Closed 守衛：檢測到鑽石費用立即安全跳過，絕不花鑽".into(),
                );
            }
            MmDailyTaskId::GiftBoxClaim => {
                red_dot_anchor_key = Some("lobby_gift_box".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_lobby",
                    "返回主頁大廳",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "lobby_gift_box",
                    "打開禮物箱",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "gift_claim_all",
                    "一鍵領取禮物箱物品",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉獎勵彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉禮物箱",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("按鈕置灰時自動安全跳過".into());
            }
            MmDailyTaskId::FriendPoints => {
                red_dot_anchor_key = Some("lobby_friends".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_lobby",
                    "確認位於主頁大廳",
                    delay + 250,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "lobby_friends",
                    "打開好友列表",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "friends_send_receive_all",
                    "一鍵送禮與領取好友點數",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉提示彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉好友彈窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("只執行一鍵送禮/領取，不修改好友名單".into());
            }
            MmDailyTaskId::GuildCheckinAndRaid => {
                red_dot_anchor_key = Some("nav_guild".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_guild",
                    "進入公會大廳",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "guild_checkin",
                    "執行公會每日簽到",
                    delay + 300,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉簽到獎勵彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "guild_raid_entry",
                    "進入公會討伐",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "guild_raid_sweep",
                    "執行公會討伐免費掃蕩",
                    delay + 450,
                    Some("guild_raid_price_roi"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉討伐獎勵彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回公會大廳",
                    delay + 250,
                    None,
                    false,
                )?;
                safety_notes.push("公會討伐掃蕩掛載鑽石守衛；未開通掃蕩或置灰時自動跳過".into());
            }
            MmDailyTaskId::FountainOfPrayers => {
                red_dot_anchor_key = Some("trials_fountain".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_trials",
                    "切換至試煉總覽",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "trials_fountain",
                    "進入祈願之泉",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "fountain_claim_all",
                    "一鍵領取已完成遠征",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉領取獎勵彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "fountain_dispatch_all",
                    "一鍵派遣待開始遠征",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認一鍵派遣",
                    delay + 250,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回試煉總覽",
                    delay + 250,
                    None,
                    false,
                )?;
                safety_notes.push("不自動消耗鑽石刷新任務清單，僅收菜並派遣現有遠征".into());
            }
            MmDailyTaskId::TowerOfInfinitySweep => {
                red_dot_anchor_key = Some("trials_tower".into());
                let sweeps = config.max_tower_sweeps.clamp(1, 3);
                push_action(
                    &mut actions,
                    profile,
                    "nav_trials",
                    "確認位於試煉總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "trials_tower",
                    "進入無窮之塔",
                    delay + 400,
                    None,
                    false,
                )?;
                for idx in 1..=sweeps {
                    push_action(
                        &mut actions,
                        profile,
                        "tower_sweep",
                        &format!("無窮之塔掃蕩（第 {idx}/{sweeps} 次）"),
                        delay + 450,
                        Some("tower_price_roi"),
                        true,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        "關閉掃蕩結算彈窗",
                        delay,
                        None,
                        false,
                    )?;
                }
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回試煉總覽",
                    delay + 250,
                    None,
                    false,
                )?;
                safety_notes.push("掃蕩按鈕掛載鑽石守衛與次數上限（≤3）".into());
            }
            MmDailyTaskId::BattleLeagueFree => {
                red_dot_anchor_key = Some("trials_battle_league".into());
                let battles = config.max_arena_battles.clamp(1, 5);
                push_action(
                    &mut actions,
                    profile,
                    "nav_trials",
                    "確認位於試煉總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "trials_battle_league",
                    "進入競技場",
                    delay + 450,
                    None,
                    false,
                )?;
                for idx in 1..=battles {
                    push_action(
                        &mut actions,
                        profile,
                        "arena_challenge_open",
                        &format!("競技場挑選對手（第 {idx}/{battles} 場）"),
                        delay + 350,
                        None,
                        true,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "arena_opponent_bottom",
                        "挑戰底層對手（免費次數檢查）",
                        delay + 900,
                        Some("arena_price_roi"),
                        true,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "arena_battle_skip",
                        "跳過競技場戰鬥動畫",
                        delay + 600,
                        None,
                        false,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        "關閉競技場結算彈窗",
                        delay + 250,
                        None,
                        false,
                    )?;
                }
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回試煉總覽",
                    delay + 250,
                    None,
                    false,
                )?;
                safety_notes.push("每日免費次數上限 ≤5，掛載鑽石費用守衛絕不花鑽買票".into());
            }
            MmDailyTaskId::DailyMissionsClaim => {
                red_dot_anchor_key = Some("lobby_missions".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_lobby",
                    "返回主頁大廳",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "lobby_missions",
                    "打開每日/每週任務",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "missions_claim_all",
                    "一鍵領取任務獎勵",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉獎勵彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉任務視窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("置於日常流程末段，統一領取本次收菜完成的每日活躍獎勵".into());
            }
        }

        stages.push(MmHarvestStagePlan {
            task_id,
            title_zh_tw: task_id.title_zh_tw().to_owned(),
            red_dot_anchor_key,
            actions,
            safety_notes,
        });
    }

    Ok(stages)
}

/// Official `mm-daily-routine` feature plugin implementation.
pub struct MmDailyRoutinePlugin {
    manifest: PluginManifest,
    config: MmDailyConfig,
}

impl Default for MmDailyRoutinePlugin {
    fn default() -> Self {
        Self::new(MmDailyConfig::default())
    }
}

impl MmDailyRoutinePlugin {
    pub fn new(config: MmDailyConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.to_owned(),
                name: "MementoMori 每日收菜試運行（零花鑽護欄）".to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                kind: PluginKind::Feature,
                game_id: GAME_ID.to_owned(),
                min_core_version: "0.1.0".to_owned(),
                requires: vec![format!("{GAME_ID} >= 0.1.0")],
                author: "Ephemeris Official".to_owned(),
                license: "MIT OR Apache-2.0".to_owned(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".to_owned(),
                    memory_limit_mb: 32,
                    fuel_per_tick: 3_000_000,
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
}

impl EphemerisPlugin for MmDailyRoutinePlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let parsed: MmDailyConfig = serde_json::from_value(config.clone()).map_err(|e| {
            PluginError::InvalidConfig(format!("invalid mm-daily-routine config: {e}"))
        })?;
        let profile = MmAnchorProfile::default_global_zh_tw();
        plan_daily_harvest(&parsed, &profile)
            .map(|_| ())
            .map_err(PluginError::InvalidConfig)
    }

    fn plan(&self, _ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages =
            plan_daily_harvest(&self.config, &profile).map_err(PluginError::InvalidConfig)?;

        let steps = stages
            .into_iter()
            .enumerate()
            .map(|(idx, st)| PlannedStep {
                step_id: format!("mm-stage-{}-{}", idx + 1, st.task_id.as_str()),
                description: format!("{}（{} 步點擊）", st.title_zh_tw, st.actions.len()),
                payload: serde_json::to_value(&st).unwrap_or_default(),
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
            summary: format!(
                "mm-daily-routine planned step `{}` ready for ephemerisd::mm_runner",
                step.step.step_id
            ),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_plan_generates_all_9_stages_with_missions_last_and_diamond_guards() {
        let cfg = MmDailyConfig::default();
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages = plan_daily_harvest(&cfg, &profile).expect("default plan valid");
        assert_eq!(stages.len(), 9);
        assert_eq!(
            stages.first().unwrap().task_id,
            MmDailyTaskId::AutoBattleClaim
        );
        assert_eq!(
            stages.last().unwrap().task_id,
            MmDailyTaskId::DailyMissionsClaim
        );

        let fast = stages
            .iter()
            .find(|s| s.task_id == MmDailyTaskId::FreeFastBattle)
            .unwrap();
        assert!(
            fast.actions
                .iter()
                .any(|a| a.diamond_guard_roi_key.as_deref()
                    == Some("adventure_fast_battle_price_roi"))
        );
    }

    #[test]
    fn planner_rejects_diamond_spend_and_forbidden_zone_overlap() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let bad_cfg = MmDailyConfig {
            allow_diamond_spend: true,
            ..Default::default()
        };
        assert!(plan_daily_harvest(&bad_cfg, &profile).is_err());

        // Move `gift_claim_all` into the forbidden Gacha zone -> planner MUST refuse!
        let mut bad_profile = MmAnchorProfile::default_global_zh_tw();
        let gacha_rect = bad_profile
            .forbidden_zones
            .iter()
            .find(|z| z.id == "gacha_summon")
            .expect("gacha_summon forbidden zone")
            .rect;
        bad_profile.set_anchor("gift_claim_all", gacha_rect);
        let good_cfg = MmDailyConfig::default();
        let err = plan_daily_harvest(&good_cfg, &bad_profile).unwrap_err();
        assert!(err.contains("禁止區"));
    }
}
