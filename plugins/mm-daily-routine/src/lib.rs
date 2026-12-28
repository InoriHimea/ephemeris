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
#[cfg(test)]
use game_mementomori::point_in_vip_purchase_zone;
use game_mementomori::{navigation_zone_permit, MmAnchorProfile, GAME_ID};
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
    MonthlySignInClaim,
    EventSignInClaim,
    WorldRewardClaim,
    VipDailyGiftClaim,
    FriendPoints,
    GuildCheckinAndRaid,
    FountainOfPrayers,
    TowerOfInfinitySweep,
    TimeCaveSkip,
    StageSweep,
    BattleLeagueFree,
    DailyMissionsClaim,
    /// Red-dot exploration (rc.65+, user-requested): enter every entry whose badge is lit —
    /// known or unknown — look for a free 「領取」/「掃蕩」 button and claim it, close on a
    /// diamond price, and come back to the lobby. Executed by a dynamic block in the runner
    /// (never by planned fixed-coordinate actions): one placeholder action stands for it.
    RedDotExplore,
}

impl MmDailyTaskId {
    /// Canonical safe execution order (claims daily missions last after all activities complete).
    pub const ALL_ORDERED: &'static [Self] = &[
        Self::AutoBattleClaim,
        Self::FreeFastBattle,
        Self::GiftBoxClaim,
        Self::MonthlySignInClaim,
        Self::EventSignInClaim,
        Self::WorldRewardClaim,
        Self::VipDailyGiftClaim,
        Self::FriendPoints,
        Self::GuildCheckinAndRaid,
        Self::FountainOfPrayers,
        Self::TowerOfInfinitySweep,
        Self::TimeCaveSkip,
        Self::StageSweep,
        Self::BattleLeagueFree,
        // Exploration after every dedicated stage (it skips their entries) and before the
        // missions claim, so whatever it claims still counts toward today's mission progress.
        Self::RedDotExplore,
        Self::DailyMissionsClaim,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AutoBattleClaim => "auto_battle_claim",
            Self::FreeFastBattle => "free_fast_battle",
            Self::GiftBoxClaim => "gift_box_claim",
            Self::MonthlySignInClaim => "monthly_signin_claim",
            Self::EventSignInClaim => "event_signin_claim",
            Self::WorldRewardClaim => "world_reward_claim",
            Self::VipDailyGiftClaim => "vip_daily_gift_claim",
            Self::FriendPoints => "friend_points",
            Self::GuildCheckinAndRaid => "guild_checkin_and_raid",
            Self::FountainOfPrayers => "fountain_of_prayers",
            Self::TowerOfInfinitySweep => "tower_of_infinity_sweep",
            Self::TimeCaveSkip => "time_cave_skip",
            Self::StageSweep => "stage_sweep",
            Self::BattleLeagueFree => "battle_league_free",
            Self::DailyMissionsClaim => "daily_missions_claim",
            Self::RedDotExplore => "red_dot_explore",
        }
    }

    pub fn title_zh_tw(&self) -> &'static str {
        match self {
            Self::AutoBattleClaim => "冒險・自動戰鬥領獎",
            Self::FreeFastBattle => "冒險・免費高速戰鬥",
            Self::GiftBoxClaim => "禮物箱・一鍵領取",
            Self::MonthlySignInClaim => "主頁・每月簽到獎勵",
            Self::EventSignInClaim => "主頁・活動簽到獎勵",
            Self::WorldRewardClaim => "主頁・世界獎勵領取",
            Self::VipDailyGiftClaim => "VIP特權・每日免費福利",
            Self::FriendPoints => "好友點數・一鍵收發",
            Self::GuildCheckinAndRaid => "公會・簽到與討伐掃蕩",
            Self::FountainOfPrayers => "試煉・祈願之泉收派",
            Self::TowerOfInfinitySweep => "試煉・無窮之塔掃蕩",
            Self::TimeCaveSkip => "試煉・時空洞窟跳過前兩層",
            Self::StageSweep => "冒險・主線關卡掃蕩",
            Self::BattleLeagueFree => "試煉・競技場免費挑戰",
            Self::DailyMissionsClaim => "任務・每日獎勵一鍵領取",
            Self::RedDotExplore => "紅點探索・逐入口檢查",
        }
    }

    pub fn parse_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto_battle_claim" | "idle" => Some(Self::AutoBattleClaim),
            "free_fast_battle" | "fast_battle" => Some(Self::FreeFastBattle),
            "gift_box_claim" | "gift" | "mail" => Some(Self::GiftBoxClaim),
            "monthly_signin_claim" | "monthly_signin" => Some(Self::MonthlySignInClaim),
            "event_signin_claim" | "event_signin" => Some(Self::EventSignInClaim),
            "world_reward_claim" | "world_reward" => Some(Self::WorldRewardClaim),
            "vip_daily_gift_claim" | "vip_daily_gift" | "vip_gift" => Some(Self::VipDailyGiftClaim),
            "friend_points" | "friends" => Some(Self::FriendPoints),
            "guild_checkin_and_raid" | "guild" => Some(Self::GuildCheckinAndRaid),
            "fountain_of_prayers" | "fountain" => Some(Self::FountainOfPrayers),
            "tower_of_infinity_sweep" | "tower" => Some(Self::TowerOfInfinitySweep),
            "time_cave_skip" | "cave" => Some(Self::TimeCaveSkip),
            "stage_sweep" => Some(Self::StageSweep),
            "battle_league_free" | "arena" | "battle_league" => Some(Self::BattleLeagueFree),
            "daily_missions_claim" | "missions" => Some(Self::DailyMissionsClaim),
            "red_dot_explore" | "explore" | "red_dot" => Some(Self::RedDotExplore),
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
        "reward_dismiss_tap"
            | "modal_close"
            | "back_button"
            | "dialog_cancel"
            | "dialog_close"
            | "arena_battle_skip"
            | "login_bonus_cancel"
            | "adventure_idle_bag"
            | "stage_node_next"
            | "lobby_event_signin"
            | "fountain_auto_expedition"
            | "fountain_auto_dispatch"
            | "cave_skip"
            | "cave_skip_confirm"
            | "friends_send_receive_all"
            | "tower_sweep"
            | "tower_result_dismiss"
            | "popup_outside_tap"
            | "missions_tab_weekly"
            | "missions_chest_1"
            | "missions_chest_2"
            | "missions_chest_3"
            | "missions_chest_4"
            | "missions_chest_5"
    ) || anchor_key.starts_with("nav_")
}

/// Guild raid bosses visited per run (the event boss plus the regular one).
/// Anchor key of the single placeholder action of [`MmDailyTaskId::RedDotExplore`]. It is not in
/// the anchor profile on purpose: the runner intercepts it by this key and never taps its target.
pub const RED_DOT_EXPLORE_PLACEHOLDER: &str = "red_dot_explore_placeholder";

const MM_GUILD_RAID_BOSSES: usize = 2;
/// Free sweep attempts per raid boss per day.
const MM_GUILD_RAID_ATTEMPTS: usize = 2;

/// Gold 「領取」 rows claimed per mission tab (a tab never lists more than a few claimable rows).
const MM_MISSION_ROW_CLAIMS: usize = 5;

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

    if let Some(zone) = profile
        .point_in_forbidden_zone(target)
        .filter(|zone| !navigation_zone_permit(anchor_key, &zone.id))
    {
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
                red_dot_anchor_key = Some("nav_adventure".into());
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
                    "adventure_idle_bag",
                    "打開掛機獎勵（地圖上的錢袋）",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "idle_reward_claim",
                    "領取掛機獎勵（報酬領取提示）",
                    delay + 350,
                    None,
                    true,
                )?;
                safety_notes.push(
                    "掛機獎勵每次收菜領一次：彈窗沒有取消鍵與二次確認、內容不含鑽石；「領取」按鈕呈金色才點，置灰/不在畫面上即視為無可領取".into(),
                );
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
                    delay + 400,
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
                    "dialog_cancel",
                    "若高速戰鬥彈窗仍開著則取消關閉",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "高速戰鬥彈窗的「需要」行永遠帶鑽石圖標，改以讀取「需要 N」判斷：只有確認為 0 才會執行，否則取消".into(),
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
                    "dialog_close",
                    "關閉禮物箱（底部「關閉」，右上角是幫助按鈕）",
                    delay,
                    None,
                    false,
                )?;
                safety_notes
                    .push("只點「全部領取」，不點「刪除已讀」；按鈕置灰時自動安全跳過".into());
            }
            MmDailyTaskId::MonthlySignInClaim => {
                red_dot_anchor_key = Some("lobby_monthly_signin".into());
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
                    "lobby_monthly_signin",
                    "打開每月累計簽到",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "login_bonus_claim",
                    "領取今日簽到獎勵",
                    delay + 350,
                    Some("login_bonus_claim"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉簽到獎勵提示",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "login_bonus_cancel",
                    "關閉簽到視窗（取消）",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "只點金色「領取」；按鈕呈灰色或領取區出現鑽石圖標即跳過（補簽若彈出帶價格的確認框，由確認框護欄取消）".into(),
                );
            }
            MmDailyTaskId::EventSignInClaim => {
                red_dot_anchor_key = Some("lobby_event_signin".into());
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
                    "lobby_event_signin",
                    "打開活動簽到獎勵（頁面載入約 10 秒；活動結束時圖標消失，此步容忍無變化）",
                    delay + 800,
                    None,
                    false,
                )?;
                for idx in 1..=2 {
                    push_action(
                        &mut actions,
                        profile,
                        "event_signin_claim",
                        &format!("領取活動簽到獎勵（第 {idx}/2 次）"),
                        delay + 350,
                        Some("event_signin_claim"),
                        true,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        "關閉獎勵提示",
                        delay,
                        None,
                        false,
                    )?;
                }
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉活動簽到視窗（右上 X）",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "頁內「簽到滿 N 天可獲得 1000 鑽石」是獎勵圖標，不在領取區內；領取區檢出鑽石圖標或按鈕置灰即跳過；右上「？」在禁區，只點 X".into(),
                );
            }
            MmDailyTaskId::WorldRewardClaim => {
                red_dot_anchor_key = Some("lobby_world_reward".into());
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
                    "lobby_world_reward",
                    "打開世界獎勵",
                    delay + 500,
                    None,
                    false,
                )?;
                for idx in 1..=3 {
                    push_action(
                        &mut actions,
                        profile,
                        "world_reward_claim",
                        &format!("領取世界獎勵金色檔位（第 {idx}/3 次）"),
                        delay + 350,
                        None,
                        true,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        "關閉獎勵提示",
                        delay,
                        None,
                        false,
                    )?;
                }
                push_action(
                    &mut actions,
                    profile,
                    "dialog_close",
                    "關閉世界獎勵（底部「關閉」）",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "逐檔領取：只點掃描到的金色「領取」；「已領取」與未達標檔位是暗色，不會被點；最多 3 檔".into(),
                );
            }
            MmDailyTaskId::VipDailyGiftClaim => {
                red_dot_anchor_key = Some("lobby_packs_entry".into());
                for (key, label, settle) in [
                    ("nav_lobby", "返回主頁大廳", delay + 300),
                    (
                        "lobby_packs_entry",
                        "打開精選組合（僅免費導航）",
                        delay + 450,
                    ),
                    (
                        "packs_diamond_tab",
                        "切換鑽石商店（僅免費導航）",
                        delay + 500,
                    ),
                    (
                        "vip_daily_entry",
                        "打開VIP每日福利（等待懶加載）",
                        delay + 500,
                    ),
                    (
                        "vip_daily_gift_chest",
                        "領取VIP每日免費寶箱（需紅點）",
                        delay + 400,
                    ),
                    ("reward_dismiss_tap", "關閉獲得道具彈窗", delay),
                    ("vip_daily_close", "關閉VIP特權（底部關閉）", delay + 300),
                    ("back_button", "返回大廳", delay + 300),
                ] {
                    push_action(&mut actions, profile, key, label, settle, None, false)?;
                }
                safety_notes.push(
                    "免費導航不是購買白名單：僅精選組合入口一步豁免入口區，購買鑽石/750鑽商品/現金按鈕仍是禁區；福利標題與寶箱紅點缺一即不點".into(),
                );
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
                // Collected-today state: the stone button is inert and the tap changes nothing
                // (rc.55 live run). That is a finished stage, not a failed one.
                push_action(
                    &mut actions,
                    profile,
                    "friends_send_receive_all",
                    "一鍵送禮與領取好友點數（今日已收則無變化）",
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
                    "back_button",
                    "返回主頁大廳",
                    delay + 250,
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
                    "進入公會頁（進入即完成每日「公會簽到」任務）",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "guild_raid_entry",
                    "進入公會討伐戰",
                    delay + 500,
                    None,
                    false,
                )?;
                // An event runs two bosses (▷ switches, red dot when the other one is pending), each
                // with two attempts a day. `掃蕩` opens a confirmation (「上回總傷害」, 取消/掃蕩); one
                // confirm spends one attempt. A spent or never-challenged boss greys `掃蕩`, which
                // the runner detects and skips. `挑戰` starts a real battle and is never tapped.
                for boss in 0..MM_GUILD_RAID_BOSSES {
                    if boss > 0 {
                        push_action(
                            &mut actions,
                            profile,
                            "guild_raid_next_boss",
                            "切換到下一個討伐頭目",
                            delay + 450,
                            None,
                            false,
                        )?;
                    }
                    for attempt in 1..=MM_GUILD_RAID_ATTEMPTS {
                        push_action(
                            &mut actions,
                            profile,
                            "guild_raid_sweep",
                            &format!("公會討伐掃蕩（第 {attempt} 次）"),
                            delay + 450,
                            Some("guild_raid_price_roi"),
                            true,
                        )?;
                        push_action(
                            &mut actions,
                            profile,
                            "guild_raid_sweep_confirm",
                            "確認掃蕩",
                            delay + 900,
                            None,
                            false,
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
                    }
                }
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回公會頁",
                    delay + 250,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "公會討伐只做免費掃蕩（每個頭目至多 2 次），絕不點「挑戰」；掃蕩置灰即跳過"
                        .into(),
                );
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
                    "fountain_auto_expedition",
                    "點「自動遠征」（全部派遣完時此按鈕不在畫面上，容忍無變化）",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "fountain_auto_dispatch",
                    "確認派遣（彈窗右側「遠征」，左側是「取消」）",
                    delay + 400,
                    None,
                    false,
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
                safety_notes.push(
                    "領取已完成遠征後用「自動遠征」派遣（6 小時倒計時）；派遣後出現的金色「高速遠征」是花鑽加速，絕不點；不刷新任務、不消耗鑽石".into(),
                );
            }
            MmDailyTaskId::TowerOfInfinitySweep => {
                red_dot_anchor_key = Some("trials_tower".into());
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
                    "進入無窮之塔選單",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "tower_enter_card",
                    "進入中間的「無窮之塔」",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "tower_floor_below",
                    "選擇已通關的樓層（最高開放層只有「挑戰」，沒有「掃蕩」）",
                    delay + 500,
                    None,
                    false,
                )?;
                // 掃蕩 opens the 「自動掃蕩」 dialog (slider defaults to every remaining attempt,
                // 取消/掃蕩, no price). One confirm sweeps them all; rc.55 pressed 掃蕩 three times
                // and never confirmed, so nothing was swept. `max_tower_sweeps` no longer applies.
                push_action(
                    &mut actions,
                    profile,
                    "tower_sweep",
                    "點「掃蕩」開啟自動掃蕩視窗",
                    delay + 450,
                    Some("tower_price_roi"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "tower_sweep_confirm",
                    "確認自動掃蕩（次數滑塊預設最大，右側「掃蕩」）",
                    delay + 900,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "tower_result_dismiss",
                    "關閉戰利品結算（點彈窗外左側空白）",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回無窮之塔選單",
                    delay + 250,
                    None,
                    false,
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
                safety_notes.push(
                    "掃蕩只在已通關樓層出現；按鈕不存在時自動跳過，絕不點「挑戰」；確認框無價格，一次確認掃完當日剩餘次數".into(),
                );
            }
            MmDailyTaskId::TimeCaveSkip => {
                red_dot_anchor_key = Some("trials_time_cave".into());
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
                    "trials_time_cave",
                    "進入時空洞窟",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "cave_skip",
                    "點右下沙漏「跳過」（今日已用完時沙漏消失，容忍無變化）",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "cave_skip_confirm",
                    "確認跳過第一、二層（彈窗右側「前進」，左側是「取消」）",
                    delay + 500,
                    None,
                    false,
                )?;
                for idx in 1..=3 {
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        &format!("關閉獲得道具／離開神秘攤販（第 {idx}/3 次）"),
                        delay,
                        None,
                        false,
                    )?;
                }
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "離開洞窟返回試煉總覽",
                    delay + 250,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "只跳過第一、二層（免費、無價格）；之後的「神秘攤販」商品全部標鑽石價，只點底部「離開」，絕不購買；第三層路線選擇與戰鬥不做".into(),
                );
            }
            MmDailyTaskId::StageSweep => {
                red_dot_anchor_key = Some("stage_node_next".into());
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
                    "stage_node_next",
                    "點開主線關卡節點",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "stage_sweep",
                    "點「掃蕩」（次數用完時按鈕不存在，容忍無變化）",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "stage_sweep_confirm",
                    "確認自動掃蕩（次數滑塊預設最大，右側「掃蕩」）",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉戰利品結算彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "nav_lobby",
                    "回主頁大廳（不繼續點畫面中部，避免誤觸下一個節點）",
                    delay + 300,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "掃蕩消耗免費挑戰次數（非鑽石）；「＋」買次數在禁區；結算關閉後直接回大廳，不連點畫面中部（避免點到背後地圖節點）".into(),
                );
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
                    "進入古競技場",
                    delay + 450,
                    None,
                    false,
                )?;
                for idx in 1..=battles {
                    push_action(
                        &mut actions,
                        profile,
                        "arena_challenge_open",
                        &format!("競技場挑戰底層對手（第 {idx}/{battles} 場）"),
                        delay + 350,
                        Some("arena_price_roi"),
                        false,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "arena_battle_start",
                        "編組畫面點「戰鬥開始」",
                        delay + 3000,
                        None,
                        false,
                    )?;
                    push_action(
                        &mut actions,
                        profile,
                        "arena_battle_skip",
                        "戰鬥中點「跳過」",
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
                    push_action(
                        &mut actions,
                        profile,
                        "reward_dismiss_tap",
                        "關閉排名變動彈窗",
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
                safety_notes.push(
                    "古競技場沒有掃蕩：挑戰 → 戰鬥開始 → 跳過；免費次數用完時會出現鑽石購買確認框，由確認框護欄取消".into(),
                );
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
                // Daily tab, then the weekly tab: claim every gold row, then the activity chests.
                for tab in 0..2 {
                    if tab == 1 {
                        push_action(
                            &mut actions,
                            profile,
                            "missions_tab_weekly",
                            "切換到「每週」任務頁簽",
                            delay + 400,
                            None,
                            false,
                        )?;
                    }
                    let tab_name = if tab == 0 { "每日" } else { "每週" };
                    for idx in 1..=MM_MISSION_ROW_CLAIMS {
                        push_action(
                            &mut actions,
                            profile,
                            "missions_claim_row",
                            &format!(
                                "領取{tab_name}任務獎勵（第 {idx}/{MM_MISSION_ROW_CLAIMS} 次，掃描金色「領取」）"
                            ),
                            delay + 350,
                            None,
                            true,
                        )?;
                        push_action(
                            &mut actions,
                            profile,
                            "popup_outside_tap",
                            "關閉獎勵彈窗",
                            delay,
                            None,
                            false,
                        )?;
                    }
                    // One tap on a claimable chest claims all reached chests. The runner taps a
                    // chest only while it carries its claim badge (reached and unopened) and then
                    // skips its dismiss; unreached or opened chests are left alone (rc.65 item 8).
                    for chest in [
                        "missions_chest_1",
                        "missions_chest_2",
                        "missions_chest_3",
                        "missions_chest_4",
                        "missions_chest_5",
                    ] {
                        push_action(
                            &mut actions,
                            profile,
                            chest,
                            &format!("領取{tab_name}活躍度寶箱"),
                            delay + 350,
                            None,
                            false,
                        )?;
                        push_action(
                            &mut actions,
                            profile,
                            "popup_outside_tap",
                            "關閉獎勵彈窗",
                            delay,
                            None,
                            false,
                        )?;
                    }
                }
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉任務視窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push(
                    "任務頁只有逐行「領取」，沒有「全部領取」；掃描金色「領取」逐行領，已領取/未達成是暗色不會被點；每日與每週兩個頁簽都處理".into(),
                );
            }
            // The whole stage is a dynamic runner block (one placeholder, never a fixed script):
            // entries are chosen from what the frame's red-dot scan returns, buttons are located
            // by template on the page the entry opened, and every tap goes through the guarded
            // point path with the forbidden zones still enforced. The placeholder target is the
            // lobby centre — the runner block never taps it.
            MmDailyTaskId::RedDotExplore => {
                red_dot_anchor_key = None;
                // Not `push_action`: the placeholder has no anchor of its own and must never
                // be resolved to a coordinate. The runner intercepts it by key.
                actions.push(MmTapAction {
                    label_zh_tw: "紅點探索（由執行器動態處理，此步不會真的點擊）".into(),
                    anchor_key: RED_DOT_EXPLORE_PLACEHOLDER.into(),
                    target: LogicalPoint::new(LOGICAL_WIDTH / 2.0, LOGICAL_HEIGHT / 2.0),
                    settle_ms: delay,
                    diamond_guard_roi_key: None,
                    skip_if_button_disabled: false,
                    // Never tapped, so the flag is moot; it follows the planner-wide rule that
                    // only dismiss-style anchors tolerate an unchanged screen.
                    tolerate_no_change: anchor_tolerates_no_change(RED_DOT_EXPLORE_PLACEHOLDER),
                });
                safety_notes.push(
                    "紅點探索：逐個點開亮紅點的入口（含未知入口，絕不點任何固定座標）；頁面內只點模板定位的「領取/掃蕩」，按鈕帶鑽石圖標即點 X/取消關閉；精選組合入口（付費商店）與禮物箱/好友/任務/簽到/世界獎勵等已有專屬階段的入口不在探索範圍；每入口限 6 次點擊、總計 8 個入口；探索的失敗一律記為完成備註，不觸發連續失敗中止".into(),
                );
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
    fn default_plan_generates_all_16_stages_with_missions_last_and_diamond_guards() {
        let cfg = MmDailyConfig::default();
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages = plan_daily_harvest(&cfg, &profile).expect("default plan valid");
        assert_eq!(stages.len(), 16);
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

    #[test]
    fn vip_stage_permits_only_the_entry_zone_and_never_a_purchase_control() {
        let keys = stage_keys(MmDailyTaskId::VipDailyGiftClaim);
        assert_eq!(
            keys,
            vec![
                "nav_lobby",
                "lobby_packs_entry",
                "packs_diamond_tab",
                "vip_daily_entry",
                "vip_daily_gift_chest",
                "reward_dismiss_tap",
                "vip_daily_close",
                "back_button",
            ]
        );
        let profile = MmAnchorProfile::default_global_zh_tw();
        // Only this one (step, zone) pair is a navigation permit.
        assert!(navigation_zone_permit(
            "lobby_packs_entry",
            "paid_packs_bundle"
        ));
        // No purchase control may ever be permitted, on any step.
        for step in &keys {
            for zone in [
                "gacha_summon",
                "paid_shop_button",
                "vip_buy_diamonds",
                "vip_paid_gift_pack",
            ] {
                assert!(
                    !navigation_zone_permit(step, zone),
                    "step `{step}` must never be permitted into zone `{zone}`"
                );
            }
        }
        // The chest must never sit inside a VIP-page purchase zone.
        let chest = profile.anchor_center("vip_daily_gift_chest").unwrap();
        assert!(point_in_vip_purchase_zone(chest).is_none());
        // The 750-price purchase button IS inside a VIP-page purchase zone (blocked at runtime).
        let buy = LogicalPoint::new(1585.0, 790.0);
        assert!(point_in_vip_purchase_zone(buy).is_some());
    }

    #[test]
    fn vip_purchase_zones_do_not_leak_into_the_global_lobby_zones() {
        // The VIP purchase controls sit where the lobby's right-bottom utility bar is. They must
        // NOT be in the global forbidden set, or the normal gift-box / friends stages are blocked.
        let profile = MmAnchorProfile::default_global_zh_tw();
        assert!(
            profile
                .forbidden_zones
                .iter()
                .all(|z| !z.id.starts_with("vip_")),
            "VIP purchase zones must stay scene-scoped, not global"
        );
        // The lobby gift-box centre is reachable (not blocked) by the global guard.
        let gift = profile.anchor_center("lobby_gift_box").unwrap();
        assert!(profile.point_in_forbidden_zone(gift).is_none());
        // But that same point IS inside a VIP purchase zone when on the VIP page.
        assert!(point_in_vip_purchase_zone(gift).is_some());
    }

    #[test]
    fn vip_stage_rejects_a_profile_that_moves_the_chest_into_a_global_zone() {
        // A chest dragged onto a *global* purchase zone (e.g. the summon bar) is refused at plan time.
        let mut profile = MmAnchorProfile::default_global_zh_tw();
        let summon = profile
            .forbidden_zones
            .iter()
            .find(|z| z.id == "gacha_summon")
            .unwrap()
            .rect;
        profile.set_anchor("vip_daily_gift_chest", summon);
        let cfg = MmDailyConfig {
            tasks: vec![MmDailyTaskId::VipDailyGiftClaim],
            ..Default::default()
        };
        assert!(plan_daily_harvest(&cfg, &profile).is_err());
    }

    fn stage_keys(task: MmDailyTaskId) -> Vec<String> {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages = plan_daily_harvest(&MmDailyConfig::default(), &profile).unwrap();
        stages
            .into_iter()
            .find(|s| s.task_id == task)
            .unwrap()
            .actions
            .into_iter()
            .map(|a| a.anchor_key)
            .collect()
    }

    #[test]
    fn plan_never_references_buttons_that_do_not_exist_in_this_game_version() {
        // Live check 2026-12-21: no idle chest/claim on the adventure map, no check-in button on the
        // guild page, no dispatch button in the fountain, no `modal_confirm` step to rely on.
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages = plan_daily_harvest(&MmDailyConfig::default(), &profile).unwrap();
        for stage in &stages {
            for a in &stage.actions {
                assert!(
                    !matches!(
                        a.anchor_key.as_str(),
                        "adventure_idle_chest"
                            | "adventure_claim_idle"
                            | "guild_checkin"
                            | "fountain_dispatch_all"
                            | "modal_confirm"
                    ),
                    "stage {:?} still taps `{}`",
                    stage.task_id,
                    a.anchor_key
                );
            }
        }
    }

    #[test]
    fn idle_reward_is_claimed_through_the_gold_gated_popup_button() {
        let keys = stage_keys(MmDailyTaskId::AutoBattleClaim);
        assert_eq!(
            keys,
            vec!["nav_adventure", "adventure_idle_bag", "idle_reward_claim"]
        );
        let profile = MmAnchorProfile::default_global_zh_tw();
        let cfg = MmDailyConfig {
            tasks: vec![MmDailyTaskId::AutoBattleClaim],
            ..MmDailyConfig::default()
        };
        let stage = plan_daily_harvest(&cfg, &profile).unwrap().remove(0);
        let claim = stage
            .actions
            .iter()
            .find(|a| a.anchor_key == "idle_reward_claim")
            .unwrap();
        // Gated (a spent/absent popup must be skipped) and never tolerated as a no-op.
        assert!(claim.skip_if_button_disabled && !claim.tolerate_no_change);
        let bag = stage
            .actions
            .iter()
            .find(|a| a.anchor_key == "adventure_idle_bag")
            .unwrap();
        assert!(bag.tolerate_no_change);
    }

    #[test]
    fn lobby_activity_stages_open_claim_gated_and_close() {
        for (task, open, claims, close) in [
            (
                MmDailyTaskId::MonthlySignInClaim,
                "lobby_monthly_signin",
                vec!["login_bonus_claim"],
                "login_bonus_cancel",
            ),
            (
                MmDailyTaskId::EventSignInClaim,
                "lobby_event_signin",
                vec!["event_signin_claim", "event_signin_claim"],
                "modal_close",
            ),
            (
                MmDailyTaskId::WorldRewardClaim,
                "lobby_world_reward",
                vec!["world_reward_claim"; 3],
                "dialog_close",
            ),
        ] {
            let keys = stage_keys(task);
            assert_eq!(keys[0], "nav_lobby", "{task:?}");
            assert_eq!(keys[1], open, "{task:?}");
            assert_eq!(keys.last().unwrap().as_str(), close, "{task:?}");
            let got: Vec<&str> = keys
                .iter()
                .filter(|k| k.ends_with("_claim"))
                .map(String::as_str)
                .collect();
            assert_eq!(got, claims, "{task:?}");
        }
        // Claim buttons are gated and never tolerate a no-op tap; the sign-in claims also guard
        // against a gem icon on the button.
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages = plan_daily_harvest(&MmDailyConfig::default(), &profile).unwrap();
        for a in stages.iter().flat_map(|s| s.actions.iter()) {
            if matches!(
                a.anchor_key.as_str(),
                "event_signin_claim" | "login_bonus_claim" | "world_reward_claim"
            ) {
                assert!(a.skip_if_button_disabled && !a.tolerate_no_change, "{a:?}");
            }
            if a.anchor_key == "event_signin_claim" || a.anchor_key == "login_bonus_claim" {
                assert_eq!(
                    a.diamond_guard_roi_key.as_deref(),
                    Some(a.anchor_key.as_str())
                );
            }
        }
        // The event icon disappears when the event ends: opening it tolerates "nothing happened".
        let event_open = stages
            .iter()
            .flat_map(|s| s.actions.iter())
            .find(|a| a.anchor_key == "lobby_event_signin")
            .unwrap();
        assert!(event_open.tolerate_no_change);
    }

    #[test]
    fn fountain_dispatches_with_auto_expedition_after_claiming_and_before_leaving() {
        let keys = stage_keys(MmDailyTaskId::FountainOfPrayers);
        let claim = keys.iter().position(|k| k == "fountain_claim_all").unwrap();
        let auto = keys
            .iter()
            .position(|k| k == "fountain_auto_expedition")
            .unwrap();
        let dispatch = keys
            .iter()
            .position(|k| k == "fountain_auto_dispatch")
            .unwrap();
        let back = keys.iter().position(|k| k == "back_button").unwrap();
        assert!(
            claim < auto && auto + 1 == dispatch && dispatch < back,
            "{keys:?}"
        );
        // The dispatch confirm is the RIGHT button of the dialog (the left one is 取消); the
        // 高速遠征 gem-speedup buttons live in the list, far from both anchors.
        let profile = MmAnchorProfile::default_global_zh_tw();
        let d = profile.anchor_center("fountain_auto_dispatch").unwrap();
        assert!(d.x > 1000.0 && d.x < 1200.0 && d.y > 940.0, "{d:?}");
    }

    #[test]
    fn the_time_cave_skips_two_floors_and_only_ever_leaves_the_vendor() {
        let keys = stage_keys(MmDailyTaskId::TimeCaveSkip);
        assert_eq!(
            keys,
            vec![
                "nav_trials",
                "trials_time_cave",
                "cave_skip",
                "cave_skip_confirm",
                "reward_dismiss_tap",
                "reward_dismiss_tap",
                "reward_dismiss_tap",
                "back_button",
            ]
        );
        let profile = MmAnchorProfile::default_global_zh_tw();
        // 「前進」 is the dialog's right button (左側「取消」)，and 3 safe taps land on (960,960):
        // both reward popups dismiss on any tap and the 神秘攤販 「離開」 sits there too.
        let confirm = profile.anchor_center("cave_skip_confirm").unwrap();
        assert!(
            confirm.x > 1000.0 && (900.0..=960.0).contains(&confirm.y),
            "{confirm:?}"
        );
        let safe = profile.anchor_center("reward_dismiss_tap").unwrap();
        assert!(
            (safe.x - 960.0).abs() < 2.0 && (safe.y - 960.0).abs() < 2.0,
            "{safe:?}"
        );
        // No step buys anything: no anchor of the plan is a vendor item (items sit at y 300-700).
        let stages = plan_daily_harvest(&MmDailyConfig::default(), &profile).unwrap();
        let cave = stages
            .iter()
            .find(|s| s.task_id == MmDailyTaskId::TimeCaveSkip)
            .unwrap();
        for a in &cave.actions {
            assert!(
                a.tolerate_no_change
                    || a.anchor_key == "trials_time_cave"
                    || a.anchor_key == "nav_trials",
                "{a:?}"
            );
        }
    }

    #[test]
    fn newer_forbidden_zones_are_merged_into_an_older_profile_by_id() {
        use ephemeris_plugin_sdk::LogicalRect;
        let mut old = MmAnchorProfile::default_global_zh_tw();
        old.forbidden_zones.retain(|z| z.id != "stage_buy_attempts");
        // A hand-adjusted zone keeps its edits; only the missing one is added back.
        old.forbidden_zones[0].rect = LogicalRect::new(1.0, 2.0, 3.0, 4.0);
        let before = old.forbidden_zones.len();
        old.merge_missing_defaults();
        assert_eq!(old.forbidden_zones.len(), before + 1);
        assert!(old
            .forbidden_zones
            .iter()
            .any(|z| z.id == "stage_buy_attempts"));
        assert_eq!(old.forbidden_zones[0].rect.x, 1.0);
    }

    #[test]
    fn tower_stage_selects_a_cleared_floor_before_sweeping() {
        // The highest open floor only offers 挑戰; 掃蕩 appears once a cleared floor is selected.
        let keys = stage_keys(MmDailyTaskId::TowerOfInfinitySweep);
        let floor = keys.iter().position(|k| k == "tower_floor_below").unwrap();
        let first_sweep = keys.iter().position(|k| k == "tower_sweep").unwrap();
        assert!(floor < first_sweep, "{keys:?}");
        assert!(keys.iter().position(|k| k == "tower_enter_card").unwrap() < floor);
    }

    #[test]
    fn the_tower_stage_confirms_the_auto_sweep_dialog_exactly_once() {
        // rc.55 pressed 掃蕩 three times and never confirmed the 「自動掃蕩」 dialog, so nothing was
        // swept. One 掃蕩 opens the dialog (slider already at every remaining attempt), one confirm
        // sweeps them all, then the loot popup is closed by tapping outside it.
        let keys = stage_keys(MmDailyTaskId::TowerOfInfinitySweep);
        let count = |name: &str| keys.iter().filter(|k| k.as_str() == name).count();
        assert_eq!(count("tower_sweep"), 1, "{keys:?}");
        assert_eq!(count("tower_sweep_confirm"), 1, "{keys:?}");
        let sweep = keys.iter().position(|k| k == "tower_sweep").unwrap();
        let confirm = keys
            .iter()
            .position(|k| k == "tower_sweep_confirm")
            .unwrap();
        let dismiss = keys
            .iter()
            .position(|k| k == "tower_result_dismiss")
            .unwrap();
        assert!(sweep < confirm && confirm < dismiss, "{keys:?}");
    }

    #[test]
    fn the_missions_stage_claims_gold_rows_then_chests_on_both_tabs() {
        let keys = stage_keys(MmDailyTaskId::DailyMissionsClaim);
        let count = |name: &str| keys.iter().filter(|k| k.as_str() == name).count();
        assert_eq!(
            count("missions_claim_row"),
            2 * MM_MISSION_ROW_CLAIMS,
            "{keys:?}"
        );
        assert_eq!(count("missions_tab_weekly"), 1, "{keys:?}");
        assert_eq!(count("missions_claim_all"), 0, "{keys:?}");
        let chests = keys
            .iter()
            .filter(|k| k.starts_with("missions_chest_"))
            .count();
        assert_eq!(chests, 10, "{keys:?}");
        // The weekly tab is opened after the daily rows and chests, before the weekly ones.
        let tab = keys
            .iter()
            .position(|k| k == "missions_tab_weekly")
            .unwrap();
        let first_row = keys.iter().position(|k| k == "missions_claim_row").unwrap();
        let last_row = keys
            .iter()
            .rposition(|k| k == "missions_claim_row")
            .unwrap();
        assert!(first_row < tab && tab < last_row, "{keys:?}");
        // Every popup is dismissed outside its card, never on the reward card itself.
        assert!(!keys.iter().any(|k| k == "reward_dismiss_tap"), "{keys:?}");
        assert_eq!(keys.last().map(String::as_str), Some("modal_close"));
    }

    #[test]
    fn arena_stage_challenges_and_skips_instead_of_sweeping() {
        let keys = stage_keys(MmDailyTaskId::BattleLeagueFree);
        assert!(!keys.iter().any(|k| k.contains("sweep")), "{keys:?}");
        let challenge = keys
            .iter()
            .position(|k| k == "arena_challenge_open")
            .unwrap();
        let start = keys.iter().position(|k| k == "arena_battle_start").unwrap();
        let skip = keys.iter().position(|k| k == "arena_battle_skip").unwrap();
        assert!(challenge < start && start < skip, "{keys:?}");
    }

    #[test]
    fn guild_raid_sweeps_two_bosses_twice_each_and_never_challenges() {
        let keys = stage_keys(MmDailyTaskId::GuildCheckinAndRaid);
        let count = |k: &str| keys.iter().filter(|x| *x == k).count();
        assert_eq!(count("guild_raid_sweep"), 4, "{keys:?}");
        assert_eq!(count("guild_raid_sweep_confirm"), 4, "{keys:?}");
        assert_eq!(count("guild_raid_next_boss"), 1, "{keys:?}");
        assert!(keys.iter().all(|k| !k.contains("challenge")), "{keys:?}");
        // Every sweep is confirmed right after it.
        for (i, key) in keys.iter().enumerate() {
            if key == "guild_raid_sweep" {
                assert_eq!(keys[i + 1], "guild_raid_sweep_confirm", "{keys:?}");
            }
        }
    }

    #[test]
    fn dismiss_style_and_conditional_taps_tolerate_a_screen_that_does_not_change() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let stages = plan_daily_harvest(&MmDailyConfig::default(), &profile).unwrap();
        for a in stages.iter().flat_map(|s| s.actions.iter()) {
            // Dismiss-style taps, plus conditional open/confirm taps whose target may legitimately
            // be absent (a popup already closed, an event icon after the event ended, the cave
            // sandglass used up today, an all-dispatched fountain, a map node that moved on).
            let expect_tolerant = matches!(
                a.anchor_key.as_str(),
                "reward_dismiss_tap"
                    | "modal_close"
                    | "back_button"
                    | "dialog_cancel"
                    | "dialog_close"
                    | "arena_battle_skip"
                    | "login_bonus_cancel"
                    | "adventure_idle_bag"
                    | "stage_node_next"
                    | "lobby_event_signin"
                    | "fountain_auto_expedition"
                    | "fountain_auto_dispatch"
                    | "cave_skip"
                    | "cave_skip_confirm"
                    | "friends_send_receive_all"
                    | "tower_sweep"
                    | "tower_result_dismiss"
                    | "popup_outside_tap"
                    | "missions_tab_weekly"
                    | "missions_chest_1"
                    | "missions_chest_2"
                    | "missions_chest_3"
                    | "missions_chest_4"
                    | "missions_chest_5"
            ) || a.anchor_key.starts_with("nav_");
            assert_eq!(a.tolerate_no_change, expect_tolerant, "{}", a.anchor_key);
        }
        // Sweeps and claims change the screen when they work, so they are NOT tolerant.
        let sweep_tolerant = stages
            .iter()
            .flat_map(|s| s.actions.iter())
            // `tower_sweep` is the one exception: with no attempts left its button stays on the
            // page but does nothing, and the confirm step is gated on this tap having worked.
            .filter(|a| {
                (a.anchor_key.ends_with("sweep") || a.anchor_key.contains("claim"))
                    && a.anchor_key != "tower_sweep"
            })
            .any(|a| a.tolerate_no_change);
        assert!(!sweep_tolerant);
    }
}
