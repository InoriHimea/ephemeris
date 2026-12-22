//! Princess Connect! Re:Dive TW Tier-1 daily harvest planner (`pcr-daily-routine`).
//!
//! Covers the core zero-jewel-spend daily harvest loop for Princess Connect! Re:Dive TW
//! (`tw.sonet.princessconnect`, So-net Traditional Chinese `zh-TW`):
//! 1. `GuildhouseCollect`   — 公會小屋・一鍵收取體力、瑪那、掃蕩券與藥水
//! 2. `ClanLike`            — 戰隊・每日幫戰友點讚領取 10 體力
//! 3. `GrottoSweep`         — 冒險・探索（經驗值/瑪那免費掃蕩，掛載寶石阻斷護欄）
//! 4. `ResearchSweep`       — 冒險・調查（聖跡/神殿調查免費掃蕩，掛載寶石阻斷護欄）
//! 5. `DungeonSkip`         — 冒險・地下城（已通關地下城一鍵跳過）
//! 6. `ArenaRewardCollect`  — 冒險・戰鬥競技場與公主競技場時間報酬領取
//! 7. `MissionsClaim`       — 任務・每日/每週任務一鍵領取
//! 8. `PresentBoxClaim`     — 禮物箱・一鍵領取獎勵（末段統一結算）

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext,
    LogicalPoint, LowTierPlan, PlannedStep, PluginError, PluginKind, PluginManifest,
    PluginPermissions, PluginRuntimeConfig, StepOutcome, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};
use game_pcr_tw::{PcrAnchorProfile, GAME_ID};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const PLUGIN_ID: &str = "pcr-daily-routine";

/// Ordered Tier-1 daily harvest modules for Princess Connect! Re:Dive TW.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PcrDailyTaskId {
    GuildhouseCollect,
    ClanLike,
    GrottoSweep,
    ResearchSweep,
    DungeonSkip,
    ArenaRewardCollect,
    MissionsClaim,
    PresentBoxClaim,
}

impl PcrDailyTaskId {
    /// Canonical safe execution order (claims missions & present box last).
    pub const ALL_ORDERED: &'static [Self] = &[
        Self::GuildhouseCollect,
        Self::ClanLike,
        Self::GrottoSweep,
        Self::ResearchSweep,
        Self::DungeonSkip,
        Self::ArenaRewardCollect,
        Self::MissionsClaim,
        Self::PresentBoxClaim,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GuildhouseCollect => "guildhouse_collect",
            Self::ClanLike => "clan_like",
            Self::GrottoSweep => "grotto_sweep",
            Self::ResearchSweep => "research_sweep",
            Self::DungeonSkip => "dungeon_skip",
            Self::ArenaRewardCollect => "arena_reward_collect",
            Self::MissionsClaim => "missions_claim",
            Self::PresentBoxClaim => "present_box_claim",
        }
    }

    pub fn title_zh_tw(&self) -> &'static str {
        match self {
            Self::GuildhouseCollect => "公會小屋・全部收取",
            Self::ClanLike => "戰隊・每日點讚領體力",
            Self::GrottoSweep => "冒險・探索免費掃蕩（經驗/瑪那）",
            Self::ResearchSweep => "冒險・調查免費掃蕩（聖跡/神殿）",
            Self::DungeonSkip => "冒險・地下城一鍵跳過",
            Self::ArenaRewardCollect => "冒險・雙競技場時間報酬領取",
            Self::MissionsClaim => "任務・每日任務一鍵領取",
            Self::PresentBoxClaim => "禮物箱・一鍵領取獎勵",
        }
    }

    pub fn parse_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "guildhouse_collect" | "guildhouse" | "house" => Some(Self::GuildhouseCollect),
            "clan_like" | "clan" | "like" => Some(Self::ClanLike),
            "grotto_sweep" | "grotto" | "explore" => Some(Self::GrottoSweep),
            "research_sweep" | "research" | "sanctum" => Some(Self::ResearchSweep),
            "dungeon_skip" | "dungeon" => Some(Self::DungeonSkip),
            "arena_reward_collect" | "arena" => Some(Self::ArenaRewardCollect),
            "missions_claim" | "missions" => Some(Self::MissionsClaim),
            "present_box_claim" | "present" | "gift" => Some(Self::PresentBoxClaim),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_jitter() -> f32 {
    6.0
}
fn default_delay_ms() -> u64 {
    950
}

/// Runtime configuration for `pcr-daily-routine` (strictly fail-closed defaults).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrDailyConfig {
    /// Selected harvest tasks; empty means all `PcrDailyTaskId::ALL_ORDERED`.
    #[serde(default)]
    pub tasks: Vec<PcrDailyTaskId>,
    /// Default `true`: trial-run preview only, zero clicks sent.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Hard safety lock: NEVER allow paid jewel spend in Tier-1 daily harvest.
    #[serde(default)]
    pub allow_jewel_spend: bool,
    /// Require `PcrAnchorProfile::calibrated == true` before allowing live taps.
    #[serde(default = "default_true")]
    pub require_calibrated_anchors: bool,
    /// When true, skips stages whose entry red-dot anchor shows no notification badge.
    #[serde(default)]
    pub only_when_red_dot_present: bool,
    /// Bounded human-like tap coordinate jitter radius in canonical 1080p pixels (0..=12).
    #[serde(default = "default_jitter")]
    pub jitter_radius_px: f32,
    /// Minimum post-tap settle delay in milliseconds (human-paced throttle).
    #[serde(default = "default_delay_ms")]
    pub step_delay_ms: u64,
}

impl Default for PcrDailyConfig {
    fn default() -> Self {
        Self {
            tasks: PcrDailyTaskId::ALL_ORDERED.to_vec(),
            dry_run: true,
            allow_jewel_spend: false,
            require_calibrated_anchors: true,
            only_when_red_dot_present: false,
            jitter_radius_px: 6.0,
            step_delay_ms: 950,
        }
    }
}

/// One guarded tap action within a PCR TW daily harvest stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrTapAction {
    pub label_zh_tw: String,
    pub anchor_key: String,
    pub target: LogicalPoint,
    pub settle_ms: u64,
    /// If set and `allow_jewel_spend == false`, runner checks this ROI for jewel icon BEFORE tapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jewel_guard_roi_key: Option<String>,
    /// If true, skips this tap gracefully when button appears greyed-out/disabled.
    #[serde(default)]
    pub skip_if_button_disabled: bool,
}

/// Complete execution plan for one Tier-1 harvest task stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrHarvestStagePlan {
    pub task_id: PcrDailyTaskId,
    pub title_zh_tw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_dot_anchor_key: Option<String>,
    pub actions: Vec<PcrTapAction>,
    pub safety_notes: Vec<String>,
}

fn push_action(
    actions: &mut Vec<PcrTapAction>,
    profile: &PcrAnchorProfile,
    anchor_key: &str,
    label_zh_tw: &str,
    settle_ms: u64,
    jewel_guard_roi_key: Option<&str>,
    skip_if_button_disabled: bool,
) -> Result<(), String> {
    let target = profile.anchor_center(anchor_key).ok_or_else(|| {
        format!("缺少必要錨點 `{anchor_key}`（請重置或補齊 pcr_tw_anchors.json）")
    })?;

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

    actions.push(PcrTapAction {
        label_zh_tw: label_zh_tw.to_owned(),
        anchor_key: anchor_key.to_owned(),
        target,
        settle_ms,
        jewel_guard_roi_key: jewel_guard_roi_key.map(str::to_owned),
        skip_if_button_disabled,
    });
    Ok(())
}

/// Deterministically plans and safety-validates the Princess Connect! Re:Dive TW daily harvest stages.
///
/// Guarantees:
/// - Rejects any tap falling inside `profile.forbidden_zones` (Gacha / Jewel Top-up / Stamina / Mana).
/// - Rejects `allow_jewel_spend == true`.
/// - Attaches `jewel_guard_roi_key` on sweep buttons that could become paid jewel-reset prompts.
pub fn plan_pcr_daily_harvest(
    config: &PcrDailyConfig,
    profile: &PcrAnchorProfile,
) -> Result<Vec<PcrHarvestStagePlan>, String> {
    if config.allow_jewel_spend {
        return Err(
            "公主連結日常收菜插件嚴禁自動消耗寶石（allow_jewel_spend 必須為 false）；涉及花石操作請走人工確認。".into(),
        );
    }

    let delay = config.step_delay_ms.clamp(450, 5_000);
    let selected: Vec<PcrDailyTaskId> = if config.tasks.is_empty() {
        PcrDailyTaskId::ALL_ORDERED.to_vec()
    } else {
        let wanted: HashSet<PcrDailyTaskId> = config.tasks.iter().copied().collect();
        PcrDailyTaskId::ALL_ORDERED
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
            PcrDailyTaskId::GuildhouseCollect => {
                red_dot_anchor_key = Some("nav_guildhouse".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_guildhouse",
                    "切換至公會小屋",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "guildhouse_collect_all",
                    "全部收取體力與家具產出",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉收取結果視窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("純無損收取公會小屋家具產出，絕不觸碰寶石按鈕".into());
            }
            PcrDailyTaskId::ClanLike => {
                red_dot_anchor_key = Some("home_clan".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_home",
                    "返回主頁面",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "home_clan",
                    "進入戰隊大廳",
                    delay + 500,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "clan_members_entry",
                    "打開戰隊成員資訊",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "clan_like_member",
                    "點擊「讚」領取 10 體力",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉點讚完成提示",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("按鈕置灰（今日已讚）時自動安全跳過".into());
            }
            PcrDailyTaskId::GrottoSweep => {
                red_dot_anchor_key = Some("quest_grotto_entry".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_quest",
                    "切換至冒險總覽",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "quest_grotto_entry",
                    "進入探索",
                    delay + 400,
                    None,
                    false,
                )?;
                // Experience grotto
                push_action(
                    &mut actions,
                    profile,
                    "grotto_exp_entry",
                    "選擇經驗值關卡",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "grotto_top_stage",
                    "選擇最高已通關經驗值關卡",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "grotto_sweep_button",
                    "執行經驗值關卡免費掃蕩",
                    delay + 400,
                    Some("grotto_sweep_price_roi"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認使用掃蕩券",
                    delay + 400,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉探索結算視窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回探索選單",
                    delay + 300,
                    None,
                    false,
                )?;
                // Mana grotto
                push_action(
                    &mut actions,
                    profile,
                    "grotto_mana_entry",
                    "選擇瑪那關卡",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "grotto_top_stage",
                    "選擇最高已通關瑪那關卡",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "grotto_sweep_button",
                    "執行瑪那關卡免費掃蕩",
                    delay + 400,
                    Some("grotto_sweep_price_roi"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認使用掃蕩券",
                    delay + 400,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉探索結算視窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                safety_notes
                    .push("掃蕩按鈕掛載寶石守衛：次數歸零或出現寶石提示立即安全跳過".into());
            }
            PcrDailyTaskId::ResearchSweep => {
                red_dot_anchor_key = Some("quest_research_entry".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_quest",
                    "確認位於冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "quest_research_entry",
                    "進入調查（聖跡/神殿）",
                    delay + 400,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "research_sanctum_entry",
                    "進入聖跡調查",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "research_top_stage",
                    "選擇最高已通關聖跡關卡",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "research_sweep_button",
                    "執行聖跡調查免費掃蕩",
                    delay + 400,
                    Some("research_sweep_price_roi"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認掃蕩",
                    delay + 400,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉調查結算視窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回調查選單",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "research_temple_entry",
                    "進入神殿調查",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "research_top_stage",
                    "選擇最高已通關神殿關卡",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "research_sweep_button",
                    "執行神殿調查免費掃蕩",
                    delay + 400,
                    Some("research_sweep_price_roi"),
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認掃蕩",
                    delay + 400,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉調查結算視窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                safety_notes.push("嚴禁使用寶石重置調查挑戰次數；按鈕置灰或檢出寶石即跳過".into());
            }
            PcrDailyTaskId::DungeonSkip => {
                red_dot_anchor_key = Some("quest_dungeon_entry".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_quest",
                    "確認位於冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "quest_dungeon_entry",
                    "進入地下城",
                    delay + 450,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "dungeon_target_card",
                    "選擇目標已通關地下城",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "dungeon_skip_button",
                    "執行地下城一鍵跳過",
                    delay + 400,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認跳過地下城",
                    delay + 500,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "reward_dismiss_tap",
                    "關閉地下城結算獎勵",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                safety_notes
                    .push("僅執行已解鎖「一鍵跳過」之地下城，按鈕置灰時自動安全跳過".into());
            }
            PcrDailyTaskId::ArenaRewardCollect => {
                red_dot_anchor_key = Some("quest_battle_arena_entry".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_quest",
                    "確認位於冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "quest_battle_arena_entry",
                    "進入戰鬥競技場",
                    delay + 450,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "arena_collect_reward",
                    "領取戰鬥競技場時間報酬",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉報酬彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回冒險總覽",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "quest_princess_arena_entry",
                    "進入公主競技場",
                    delay + 450,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "arena_collect_reward",
                    "領取公主競技場時間報酬",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉報酬彈窗",
                    delay,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "back_button",
                    "返回冒險總覽",
                    delay + 300,
                    None,
                    false,
                )?;
                safety_notes.push("只領取累計時間報酬，絕不花寶石重置冷卻或買票".into());
            }
            PcrDailyTaskId::MissionsClaim => {
                red_dot_anchor_key = Some("home_missions".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_home",
                    "返回主頁面",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "home_missions",
                    "打開任務視窗",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "missions_claim_all",
                    "一鍵領取全部任務獎勵",
                    delay + 400,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_close",
                    "關閉領取結果與任務視窗",
                    delay,
                    None,
                    false,
                )?;
                safety_notes.push("置於日常末段統一領取本日活躍度任務獎勵".into());
            }
            PcrDailyTaskId::PresentBoxClaim => {
                red_dot_anchor_key = Some("home_present_box".into());
                push_action(
                    &mut actions,
                    profile,
                    "nav_home",
                    "確認位於主頁面",
                    delay + 300,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "home_present_box",
                    "打開禮物箱",
                    delay + 350,
                    None,
                    false,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "present_claim_all",
                    "一鍵領取禮物箱物品",
                    delay + 350,
                    None,
                    true,
                )?;
                push_action(
                    &mut actions,
                    profile,
                    "modal_confirm",
                    "確認領取禮物",
                    delay + 350,
                    None,
                    true,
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
        }

        stages.push(PcrHarvestStagePlan {
            task_id,
            title_zh_tw: task_id.title_zh_tw().to_owned(),
            red_dot_anchor_key,
            actions,
            safety_notes,
        });
    }

    Ok(stages)
}

/// Official `pcr-daily-routine` feature plugin implementation.
pub struct PcrDailyRoutinePlugin {
    manifest: PluginManifest,
    config: PcrDailyConfig,
}

impl Default for PcrDailyRoutinePlugin {
    fn default() -> Self {
        Self::new(PcrDailyConfig::default())
    }
}

impl PcrDailyRoutinePlugin {
    pub fn new(config: PcrDailyConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.to_owned(),
                name: "公主連結 Re:Dive 台服每日收菜（零花寶石護欄）".to_owned(),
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
                    fuel_per_tick: 2_000_000,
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

impl EphemerisPlugin for PcrDailyRoutinePlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let parsed: PcrDailyConfig = serde_json::from_value(config.clone()).map_err(|e| {
            PluginError::InvalidConfig(format!("invalid pcr-daily-routine config: {e}"))
        })?;
        if parsed.allow_jewel_spend {
            return Err(PluginError::InvalidConfig(
                "pcr-daily-routine 永久禁止自動花費寶石（allow_jewel_spend 必須為 false）".into(),
            ));
        }
        Ok(())
    }

    fn plan(&self, _ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let profile = PcrAnchorProfile::default_tw_sonet();
        let stages =
            plan_pcr_daily_harvest(&self.config, &profile).map_err(PluginError::InvalidConfig)?;
        let steps = stages
            .into_iter()
            .map(|st| PlannedStep {
                step_id: st.task_id.as_str().to_owned(),
                description: format!("{} ({} 步點擊)", st.title_zh_tw, st.actions.len()),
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
                "pcr-daily-routine planned step `{}` ready for ephemerisd::pcr_runner",
                step.step.step_id
            ),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ephemeris_plugin_sdk::LogicalRect;

    #[test]
    fn planner_rejects_jewel_spend_and_forbidden_zone_overlap() {
        let profile = PcrAnchorProfile::default_tw_sonet();
        let bad_cfg = PcrDailyConfig {
            allow_jewel_spend: true,
            ..PcrDailyConfig::default()
        };
        let err = plan_pcr_daily_harvest(&bad_cfg, &profile).unwrap_err();
        assert!(err.contains("嚴禁自動消耗寶石"));

        // Move an anchor directly inside gacha_tab forbidden zone
        let mut tampered = profile.clone();
        tampered.set_anchor(
            "nav_guildhouse",
            LogicalRect::new(1400.0, 980.0, 120.0, 80.0),
        );
        let err2 = plan_pcr_daily_harvest(&PcrDailyConfig::default(), &tampered).unwrap_err();
        assert!(err2.contains("禁止區"));
        assert!(err2.contains("gacha_tab"));
    }

    #[test]
    fn default_plan_generates_all_8_stages_with_present_box_last_and_jewel_guards() {
        let profile = PcrAnchorProfile::default_tw_sonet();
        let stages = plan_pcr_daily_harvest(&PcrDailyConfig::default(), &profile).unwrap();
        assert_eq!(stages.len(), 8);
        assert_eq!(
            stages.first().unwrap().task_id,
            PcrDailyTaskId::GuildhouseCollect
        );
        assert_eq!(
            stages.last().unwrap().task_id,
            PcrDailyTaskId::PresentBoxClaim
        );

        let guarded_count: usize = stages
            .iter()
            .flat_map(|s| s.actions.iter())
            .filter(|a| a.jewel_guard_roi_key.is_some())
            .count();
        assert_eq!(guarded_count, 4);
    }
}
