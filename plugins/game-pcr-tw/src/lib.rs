//! Princess Connect! Re:Dive TW (`超異域公主連結☆Re:Dive`, So-net Traditional Chinese `zh-TW`)
//! game base plugin (`game-pcr-tw`).
//!
//! Provides:
//! - Canonical `1920x1080` 16:9 landscape anchor profile (`PcrAnchorProfile`), persisted to
//!   `~/.ephemeris/pcr_tw_anchors.json` so users can calibrate exact MuMu 12 / emulator coordinates
//!   without recompiling.
//! - Hard-blocked forbidden zones (`gacha_tab`, `jewel_topup`, `stamina_jewel_refill`,
//!   `mana_jewel_exchange`) that automated routines are strictly forbidden from tapping.
//! - Language-agnostic red-dot telemetry (`inspect_pcr_frame`) and screen navigation graph.

use core_vision::{
    detect_red_dot_in_rect, is_button_enabled, sample_region_color_stats, RedDotDetection,
};
use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext,
    LogicalPoint, LogicalRect, PluginError, PluginKind, PluginManifest, PluginPermissions,
    PluginRuntimeConfig, RoiOverlayBox, StepOutcome, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};

pub const GAME_ID: &str = "game-pcr-tw";
pub const ANDROID_PACKAGE_ID: &str = "tw.sonet.princessconnect";
pub const ANCHOR_PROFILE_SCHEMA_VERSION: u32 = 1;

/// Hard-blocked rectangular region that automated daily harvest must NEVER tap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrForbiddenZone {
    pub id: String,
    pub label: String,
    pub rect: LogicalRect,
}

impl PcrForbiddenZone {
    pub fn contains(&self, pt: LogicalPoint) -> bool {
        pt.x >= self.rect.x
            && pt.x <= self.rect.x + self.rect.width
            && pt.y >= self.rect.y
            && pt.y <= self.rect.y + self.rect.height
    }
}

/// Descriptive metadata for one named anchor in `PcrAnchorProfile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcrAnchorMeta {
    pub key: &'static str,
    pub label_zh_tw: &'static str,
    pub group: &'static str,
    pub scan_red_dot: bool,
}

/// Canonical metadata catalog for all Princess Connect! Re:Dive TW `1920x1080` anchors.
pub const ANCHOR_CATALOG: &[PcrAnchorMeta] = &[
    // Bottom navigation bar (7 tabs across 1920px; 轉蛋 is a hard forbidden zone!)
    PcrAnchorMeta {
        key: "nav_home",
        label_zh_tw: "底欄・主頁面",
        group: "nav",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "nav_characters",
        label_zh_tw: "底欄・角色",
        group: "nav",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "nav_story",
        label_zh_tw: "底欄・劇情",
        group: "nav",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "nav_quest",
        label_zh_tw: "底欄・冒險",
        group: "nav",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "nav_guildhouse",
        label_zh_tw: "底欄・公會小屋",
        group: "nav",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "nav_menu",
        label_zh_tw: "底欄・選單",
        group: "nav",
        scan_red_dot: false,
    },
    // Home utilities
    PcrAnchorMeta {
        key: "home_present_box",
        label_zh_tw: "主頁・禮物箱",
        group: "home",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "home_missions",
        label_zh_tw: "主頁・任務",
        group: "home",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "home_clan",
        label_zh_tw: "主頁・戰隊",
        group: "home",
        scan_red_dot: true,
    },
    // Common modals & startup popups
    PcrAnchorMeta {
        key: "back_button",
        label_zh_tw: "通用・返回",
        group: "common",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "modal_close",
        label_zh_tw: "通用・關閉彈窗",
        group: "common",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "modal_cancel",
        label_zh_tw: "通用・取消",
        group: "common",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "modal_confirm",
        label_zh_tw: "通用・確認/OK",
        group: "common",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "reward_dismiss_tap",
        label_zh_tw: "通用・關閉獎勵彈窗安全區",
        group: "common",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "login_bonus_skip",
        label_zh_tw: "登入獎勵・跳過/關閉",
        group: "common",
        scan_red_dot: false,
    },
    // Guildhouse (公會小屋)
    PcrAnchorMeta {
        key: "guildhouse_collect_all",
        label_zh_tw: "公會小屋・全部收取",
        group: "guildhouse",
        scan_red_dot: true,
    },
    // Clan (戰隊)
    PcrAnchorMeta {
        key: "clan_members_entry",
        label_zh_tw: "戰隊・成員資訊",
        group: "clan",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "clan_like_member",
        label_zh_tw: "戰隊・讚（領 10 體力）",
        group: "clan",
        scan_red_dot: true,
    },
    // Quest hub: Grotto (探索)
    PcrAnchorMeta {
        key: "quest_grotto_entry",
        label_zh_tw: "冒險・探索入口",
        group: "grotto",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "grotto_exp_entry",
        label_zh_tw: "探索・經驗值關卡",
        group: "grotto",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "grotto_mana_entry",
        label_zh_tw: "探索・瑪那關卡",
        group: "grotto",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "grotto_top_stage",
        label_zh_tw: "探索・最高已通關關卡",
        group: "grotto",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "grotto_sweep_button",
        label_zh_tw: "探索・免費掃蕩執行",
        group: "grotto",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "grotto_sweep_price_roi",
        label_zh_tw: "探索・寶石防誤觸檢測區",
        group: "guard",
        scan_red_dot: false,
    },
    // Quest hub: Research (聖跡/神殿調查)
    PcrAnchorMeta {
        key: "quest_research_entry",
        label_zh_tw: "冒險・調查入口",
        group: "research",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "research_sanctum_entry",
        label_zh_tw: "調查・聖跡調查",
        group: "research",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "research_temple_entry",
        label_zh_tw: "調查・神殿調查",
        group: "research",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "research_top_stage",
        label_zh_tw: "調查・最高已通關關卡",
        group: "research",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "research_sweep_button",
        label_zh_tw: "調查・免費掃蕩執行",
        group: "research",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "research_sweep_price_roi",
        label_zh_tw: "調查・寶石防誤觸檢測區",
        group: "guard",
        scan_red_dot: false,
    },
    // Quest hub: Dungeon (地下城)
    PcrAnchorMeta {
        key: "quest_dungeon_entry",
        label_zh_tw: "冒險・地下城入口",
        group: "dungeon",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "dungeon_target_card",
        label_zh_tw: "地下城・選擇目標地下城",
        group: "dungeon",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "dungeon_skip_button",
        label_zh_tw: "地下城・一鍵跳過",
        group: "dungeon",
        scan_red_dot: false,
    },
    // Quest hub: Arena rewards (戰鬥競技場 / 公主競技場)
    PcrAnchorMeta {
        key: "quest_battle_arena_entry",
        label_zh_tw: "冒險・戰鬥競技場入口",
        group: "arena",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "quest_princess_arena_entry",
        label_zh_tw: "冒險・公主競技場入口",
        group: "arena",
        scan_red_dot: true,
    },
    PcrAnchorMeta {
        key: "arena_collect_reward",
        label_zh_tw: "競技場・領取時間報酬",
        group: "arena",
        scan_red_dot: true,
    },
    // Bulk claims (任務 / 禮物箱)
    PcrAnchorMeta {
        key: "missions_claim_all",
        label_zh_tw: "任務・全部領取",
        group: "home",
        scan_red_dot: false,
    },
    PcrAnchorMeta {
        key: "present_claim_all",
        label_zh_tw: "禮物箱・全部領取",
        group: "home",
        scan_red_dot: false,
    },
];

/// Persistent, user-calibratable `1920x1080` anchor & forbidden-zone profile for PCR TW.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrAnchorProfile {
    pub schema_version: u32,
    pub server_region: String,
    pub locale: String,
    /// Optional TW server label (e.g. `美食殿堂` / `真步真步王國` / `破曉之星` / `小小甜心`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    /// True only once the user has verified/adjusted anchors against real MuMu 12 screenshots.
    /// Live clicking refuses to run uncalibrated profiles unless explicitly overridden.
    pub calibrated: bool,
    pub calibration_note: String,
    pub anchors: BTreeMap<String, LogicalRect>,
    pub forbidden_zones: Vec<PcrForbiddenZone>,
}

impl Default for PcrAnchorProfile {
    fn default() -> Self {
        Self::default_tw_sonet()
    }
}

impl PcrAnchorProfile {
    /// Initial `1920x1080` 16:9 landscape template for Princess Connect! Re:Dive TW
    /// (`tw.sonet.princessconnect`, So-net `zh-TW`).
    /// Marked `calibrated: false` by default so live runs require overlay verification first.
    pub fn default_tw_sonet() -> Self {
        let mut anchors = BTreeMap::new();

        // Bottom navigation bar (7 tabs across 1920px: 主頁面/角色/劇情/冒險/公會小屋/轉蛋[禁區]/選單)
        anchors.insert(
            "nav_home".into(),
            LogicalRect::new(45.0, 976.0, 210.0, 96.0),
        );
        anchors.insert(
            "nav_characters".into(),
            LogicalRect::new(315.0, 976.0, 210.0, 96.0),
        );
        anchors.insert(
            "nav_story".into(),
            LogicalRect::new(585.0, 976.0, 210.0, 96.0),
        );
        anchors.insert(
            "nav_quest".into(),
            LogicalRect::new(855.0, 976.0, 210.0, 96.0),
        );
        anchors.insert(
            "nav_guildhouse".into(),
            LogicalRect::new(1125.0, 976.0, 210.0, 96.0),
        );
        anchors.insert(
            "nav_menu".into(),
            LogicalRect::new(1665.0, 976.0, 210.0, 96.0),
        );

        // Home utility buttons (主頁面右側禮物箱/任務與戰隊入口)
        anchors.insert(
            "home_present_box".into(),
            LogicalRect::new(1745.0, 665.0, 140.0, 115.0),
        );
        anchors.insert(
            "home_missions".into(),
            LogicalRect::new(1745.0, 800.0, 140.0, 115.0),
        );
        anchors.insert(
            "home_clan".into(),
            LogicalRect::new(1575.0, 800.0, 145.0, 115.0),
        );

        // Common modal & navigation buttons
        anchors.insert(
            "back_button".into(),
            LogicalRect::new(24.0, 20.0, 130.0, 74.0),
        );
        anchors.insert(
            "modal_close".into(),
            LogicalRect::new(820.0, 865.0, 280.0, 82.0),
        );
        anchors.insert(
            "modal_cancel".into(),
            LogicalRect::new(620.0, 820.0, 280.0, 82.0),
        );
        anchors.insert(
            "modal_confirm".into(),
            LogicalRect::new(1020.0, 820.0, 280.0, 82.0),
        );
        anchors.insert(
            "reward_dismiss_tap".into(),
            LogicalRect::new(820.0, 900.0, 280.0, 68.0),
        );
        anchors.insert(
            "login_bonus_skip".into(),
            LogicalRect::new(1680.0, 860.0, 200.0, 80.0),
        );

        // Guildhouse (公會小屋・全部收取)
        anchors.insert(
            "guildhouse_collect_all".into(),
            LogicalRect::new(1710.0, 830.0, 175.0, 115.0),
        );

        // Clan (戰隊・成員資訊・讚)
        anchors.insert(
            "clan_members_entry".into(),
            LogicalRect::new(1460.0, 745.0, 320.0, 92.0),
        );
        anchors.insert(
            "clan_like_member".into(),
            LogicalRect::new(1520.0, 345.0, 230.0, 76.0),
        );

        // Quest hub: Grotto (探索：經驗值 / 瑪那)
        anchors.insert(
            "quest_grotto_entry".into(),
            LogicalRect::new(1310.0, 225.0, 260.0, 220.0),
        );
        anchors.insert(
            "grotto_exp_entry".into(),
            LogicalRect::new(1030.0, 210.0, 740.0, 250.0),
        );
        anchors.insert(
            "grotto_mana_entry".into(),
            LogicalRect::new(1030.0, 515.0, 740.0, 250.0),
        );
        anchors.insert(
            "grotto_top_stage".into(),
            LogicalRect::new(1030.0, 215.0, 740.0, 145.0),
        );
        anchors.insert(
            "grotto_sweep_button".into(),
            LogicalRect::new(1320.0, 635.0, 340.0, 84.0),
        );
        anchors.insert(
            "grotto_sweep_price_roi".into(),
            LogicalRect::new(1330.0, 642.0, 320.0, 70.0),
        );

        // Quest hub: Research (調查：聖跡調查 / 神殿調查)
        anchors.insert(
            "quest_research_entry".into(),
            LogicalRect::new(1600.0, 225.0, 260.0, 220.0),
        );
        anchors.insert(
            "research_sanctum_entry".into(),
            LogicalRect::new(1030.0, 210.0, 740.0, 250.0),
        );
        anchors.insert(
            "research_temple_entry".into(),
            LogicalRect::new(1030.0, 515.0, 740.0, 250.0),
        );
        anchors.insert(
            "research_top_stage".into(),
            LogicalRect::new(1030.0, 215.0, 740.0, 145.0),
        );
        anchors.insert(
            "research_sweep_button".into(),
            LogicalRect::new(1320.0, 635.0, 340.0, 84.0),
        );
        anchors.insert(
            "research_sweep_price_roi".into(),
            LogicalRect::new(1330.0, 642.0, 320.0, 70.0),
        );

        // Quest hub: Dungeon (地下城・一鍵跳過)
        anchors.insert(
            "quest_dungeon_entry".into(),
            LogicalRect::new(1310.0, 485.0, 260.0, 220.0),
        );
        anchors.insert(
            "dungeon_target_card".into(),
            LogicalRect::new(1240.0, 260.0, 540.0, 220.0),
        );
        anchors.insert(
            "dungeon_skip_button".into(),
            LogicalRect::new(1460.0, 795.0, 320.0, 86.0),
        );

        // Quest hub: Battle Arena & Princess Arena (雙競技場領取報酬)
        anchors.insert(
            "quest_battle_arena_entry".into(),
            LogicalRect::new(1020.0, 720.0, 380.0, 195.0),
        );
        anchors.insert(
            "quest_princess_arena_entry".into(),
            LogicalRect::new(1450.0, 720.0, 380.0, 195.0),
        );
        anchors.insert(
            "arena_collect_reward".into(),
            LogicalRect::new(1055.0, 725.0, 260.0, 84.0),
        );

        // Bulk claim modals (任務 / 禮物箱)
        anchors.insert(
            "missions_claim_all".into(),
            LogicalRect::new(1480.0, 825.0, 320.0, 84.0),
        );
        anchors.insert(
            "present_claim_all".into(),
            LogicalRect::new(1480.0, 825.0, 320.0, 84.0),
        );

        // Hard-blocked forbidden zones (strictly enforced by planner AND live runner)
        let forbidden_zones = vec![
            PcrForbiddenZone {
                id: "gacha_tab".into(),
                label: "底欄・轉蛋（抽卡禁區，嚴禁誤觸）".into(),
                rect: LogicalRect::new(1370.0, 965.0, 250.0, 115.0),
            },
            PcrForbiddenZone {
                id: "jewel_topup".into(),
                label: "頂欄・寶石儲值加號（付費禁區，嚴禁誤觸）".into(),
                rect: LogicalRect::new(1265.0, 10.0, 210.0, 72.0),
            },
            PcrForbiddenZone {
                id: "stamina_jewel_refill".into(),
                label: "頂欄・寶石回復體力加號（嚴禁誤觸）".into(),
                rect: LogicalRect::new(520.0, 10.0, 130.0, 72.0),
            },
            PcrForbiddenZone {
                id: "mana_jewel_exchange".into(),
                label: "頂欄・寶石購買瑪那加號（嚴禁誤觸）".into(),
                rect: LogicalRect::new(930.0, 10.0, 130.0, 72.0),
            },
        ];

        Self {
            schema_version: ANCHOR_PROFILE_SCHEMA_VERSION,
            server_region: "tw".into(),
            locale: "zh-TW".into(),
            server_name: Some("美食殿堂".into()),
            calibrated: false,
            calibration_note:
                "公主連結 Re:Dive 台服 (So-net 1920x1080 繁中) 初始 16:9 模板；實機點擊前請先以 `pcr inspect` 截屏疊圖核對錨點與 4 大禁區，確認對齊後再標記 calibrated=true。"
                    .into(),
            anchors,
            forbidden_zones,
        }
    }

    /// Returns the center point of a named anchor if present.
    pub fn anchor_center(&self, key: &str) -> Option<LogicalPoint> {
        let r = self.anchors.get(key)?;
        Some(LogicalPoint::new(r.x + r.width * 0.5, r.y + r.height * 0.5))
    }

    /// Returns the first forbidden zone containing `pt`, if any.
    pub fn point_in_forbidden_zone(&self, pt: LogicalPoint) -> Option<&PcrForbiddenZone> {
        self.forbidden_zones.iter().find(|z| z.contains(pt))
    }

    /// Updates an existing or new anchor rectangle, clamping inside canonical `1920x1080`.
    pub fn set_anchor(&mut self, key: impl Into<String>, rect: LogicalRect) {
        let clamped = LogicalRect::new(
            rect.x.clamp(0.0, LOGICAL_WIDTH - 1.0),
            rect.y.clamp(0.0, LOGICAL_HEIGHT - 1.0),
            rect.width.clamp(4.0, LOGICAL_WIDTH),
            rect.height.clamp(4.0, LOGICAL_HEIGHT),
        );
        self.anchors.insert(key.into(), clamped);
    }

    /// Fills in any missing default keys after loading an older user JSON file.
    pub fn merge_missing_defaults(&mut self) {
        let defaults = Self::default_tw_sonet();
        for (k, v) in defaults.anchors {
            self.anchors.entry(k).or_insert(v);
        }
        if self.forbidden_zones.is_empty() {
            self.forbidden_zones = defaults.forbidden_zones;
        }
        if self.schema_version < ANCHOR_PROFILE_SCHEMA_VERSION {
            self.schema_version = ANCHOR_PROFILE_SCHEMA_VERSION;
        }
    }
}

/// Logical screen states in Princess Connect! Re:Dive TW (16:9 landscape).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PcrScreenState {
    Home,
    Characters,
    Story,
    QuestHub,
    Guildhouse,
    Menu,
    ClanHub,
    Grotto,
    Research,
    Dungeon,
    BattleArena,
    PrincessArena,
    MissionsModal,
    PresentBoxModal,
    LoginBonusOrNoticePopup,
    RewardPopup,
    NetworkRetryDialog,
    Unknown,
}

impl PcrScreenState {
    pub fn as_zh_tw_label(&self) -> &'static str {
        match self {
            Self::Home => "主頁面",
            Self::Characters => "角色一覽",
            Self::Story => "劇情",
            Self::QuestHub => "冒險總覽",
            Self::Guildhouse => "公會小屋",
            Self::Menu => "選單",
            Self::ClanHub => "戰隊大廳",
            Self::Grotto => "探索（經驗/瑪那）",
            Self::Research => "調查（聖跡/神殿）",
            Self::Dungeon => "地下城",
            Self::BattleArena => "戰鬥競技場",
            Self::PrincessArena => "公主競技場",
            Self::MissionsModal => "任務視窗",
            Self::PresentBoxModal => "禮物箱視窗",
            Self::LoginBonusOrNoticePopup => "登入獎勵/公告彈窗",
            Self::RewardPopup => "獎勵結算彈窗",
            Self::NetworkRetryDialog => "連線重試對話框",
            Self::Unknown => "未識別/過渡畫面",
        }
    }
}

/// Red-dot & button probe result for one named anchor on a captured frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrAnchorProbeReport {
    pub key: String,
    pub label_zh_tw: String,
    pub group: String,
    pub rect: LogicalRect,
    pub red_dot: RedDotDetection,
    pub button_enabled: bool,
}

/// Full read-only visual diagnostic report for one `1920x1080` PCR TW frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrFrameDiagnostic {
    pub screen_state: PcrScreenState,
    pub screen_label_zh_tw: String,
    pub bottom_nav_visible: bool,
    pub modal_backdrop_dark: bool,
    pub calibrated: bool,
    pub active_red_dot_keys: Vec<String>,
    pub anchor_probes: Vec<PcrAnchorProbeReport>,
    pub overlays: Vec<RoiOverlayBox>,
}

/// Directed navigation edge between Princess Connect! Re:Dive TW screens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrNavStep {
    pub from: PcrScreenState,
    pub to: PcrScreenState,
    pub anchor_key: &'static str,
    pub label_zh_tw: &'static str,
}

/// Computes the shortest navigation path between PCR TW screens (never traversing `gacha_tab`).
pub fn shortest_pcr_nav_path(
    start: PcrScreenState,
    goal: PcrScreenState,
) -> Option<Vec<PcrNavStep>> {
    if start == goal {
        return Some(Vec::new());
    }

    let hubs = [
        PcrScreenState::Home,
        PcrScreenState::QuestHub,
        PcrScreenState::Guildhouse,
        PcrScreenState::Menu,
    ];
    let mut edges = Vec::new();
    for &src in &hubs {
        if src != PcrScreenState::Home {
            edges.push(PcrNavStep {
                from: src,
                to: PcrScreenState::Home,
                anchor_key: "nav_home",
                label_zh_tw: "切換至主頁面",
            });
        }
        if src != PcrScreenState::QuestHub {
            edges.push(PcrNavStep {
                from: src,
                to: PcrScreenState::QuestHub,
                anchor_key: "nav_quest",
                label_zh_tw: "切換至冒險",
            });
        }
        if src != PcrScreenState::Guildhouse {
            edges.push(PcrNavStep {
                from: src,
                to: PcrScreenState::Guildhouse,
                anchor_key: "nav_guildhouse",
                label_zh_tw: "切換至公會小屋",
            });
        }
        if src != PcrScreenState::Menu {
            edges.push(PcrNavStep {
                from: src,
                to: PcrScreenState::Menu,
                anchor_key: "nav_menu",
                label_zh_tw: "切換至選單",
            });
        }
    }

    edges.extend([
        PcrNavStep {
            from: PcrScreenState::Home,
            to: PcrScreenState::PresentBoxModal,
            anchor_key: "home_present_box",
            label_zh_tw: "打開禮物箱",
        },
        PcrNavStep {
            from: PcrScreenState::PresentBoxModal,
            to: PcrScreenState::Home,
            anchor_key: "modal_close",
            label_zh_tw: "關閉禮物箱",
        },
        PcrNavStep {
            from: PcrScreenState::Home,
            to: PcrScreenState::MissionsModal,
            anchor_key: "home_missions",
            label_zh_tw: "打開任務",
        },
        PcrNavStep {
            from: PcrScreenState::MissionsModal,
            to: PcrScreenState::Home,
            anchor_key: "modal_close",
            label_zh_tw: "關閉任務",
        },
        PcrNavStep {
            from: PcrScreenState::Home,
            to: PcrScreenState::ClanHub,
            anchor_key: "home_clan",
            label_zh_tw: "進入戰隊",
        },
        PcrNavStep {
            from: PcrScreenState::ClanHub,
            to: PcrScreenState::Home,
            anchor_key: "nav_home",
            label_zh_tw: "返回主頁面",
        },
        PcrNavStep {
            from: PcrScreenState::QuestHub,
            to: PcrScreenState::Grotto,
            anchor_key: "quest_grotto_entry",
            label_zh_tw: "進入探索",
        },
        PcrNavStep {
            from: PcrScreenState::Grotto,
            to: PcrScreenState::QuestHub,
            anchor_key: "back_button",
            label_zh_tw: "返回冒險總覽",
        },
        PcrNavStep {
            from: PcrScreenState::QuestHub,
            to: PcrScreenState::Research,
            anchor_key: "quest_research_entry",
            label_zh_tw: "進入調查",
        },
        PcrNavStep {
            from: PcrScreenState::Research,
            to: PcrScreenState::QuestHub,
            anchor_key: "back_button",
            label_zh_tw: "返回冒險總覽",
        },
        PcrNavStep {
            from: PcrScreenState::QuestHub,
            to: PcrScreenState::Dungeon,
            anchor_key: "quest_dungeon_entry",
            label_zh_tw: "進入地下城",
        },
        PcrNavStep {
            from: PcrScreenState::Dungeon,
            to: PcrScreenState::QuestHub,
            anchor_key: "back_button",
            label_zh_tw: "返回冒險總覽",
        },
        PcrNavStep {
            from: PcrScreenState::QuestHub,
            to: PcrScreenState::BattleArena,
            anchor_key: "quest_battle_arena_entry",
            label_zh_tw: "進入戰鬥競技場",
        },
        PcrNavStep {
            from: PcrScreenState::BattleArena,
            to: PcrScreenState::QuestHub,
            anchor_key: "back_button",
            label_zh_tw: "返回冒險總覽",
        },
        PcrNavStep {
            from: PcrScreenState::QuestHub,
            to: PcrScreenState::PrincessArena,
            anchor_key: "quest_princess_arena_entry",
            label_zh_tw: "進入公主競技場",
        },
        PcrNavStep {
            from: PcrScreenState::PrincessArena,
            to: PcrScreenState::QuestHub,
            anchor_key: "back_button",
            label_zh_tw: "返回冒險總覽",
        },
        PcrNavStep {
            from: PcrScreenState::LoginBonusOrNoticePopup,
            to: PcrScreenState::Home,
            anchor_key: "modal_close",
            label_zh_tw: "關閉登入/公告彈窗",
        },
        PcrNavStep {
            from: PcrScreenState::RewardPopup,
            to: PcrScreenState::Home,
            anchor_key: "reward_dismiss_tap",
            label_zh_tw: "關閉獎勵彈窗",
        },
    ]);

    let mut visited: HashMap<PcrScreenState, Option<PcrNavStep>> = HashMap::new();
    let mut queue = VecDeque::new();
    visited.insert(start, None);
    queue.push_back(start);

    while let Some(cur) = queue.pop_front() {
        if cur == goal {
            break;
        }
        for edge in edges.iter().filter(|e| e.from == cur) {
            if let std::collections::hash_map::Entry::Vacant(e) = visited.entry(edge.to) {
                e.insert(Some(edge.clone()));
                queue.push_back(edge.to);
            }
        }
    }

    if !visited.contains_key(&goal) {
        return None;
    }

    let mut path = Vec::new();
    let mut cursor = goal;
    while cursor != start {
        let step = visited.get(&cursor)?.as_ref()?.clone();
        cursor = step.from;
        path.push(step);
    }
    path.reverse();
    Some(path)
}

/// Computes the ratio of bright saturated/warm pixels in a PCR bottom-nav slot to detect the
/// highlighted active tab (PCR highlights the active bottom tab with a bright blue/gold glow).
fn nav_tab_highlight_score(rgba: &[u8], width: u32, height: u32, rect: LogicalRect) -> f32 {
    let st = sample_region_color_stats(rgba, width, height, rect);
    if st.pixel_count == 0 {
        return 0.0;
    }
    st.mean_luma + st.mean_saturation * 120.0 + st.bright_ratio * 90.0
}

/// Performs read-only visual inspection on a canonical `1920x1080` (or proportional 16:9) RGBA
/// Princess Connect! Re:Dive TW frame: detects bottom navigation bar visibility, modal dimming,
/// active hub tab, red notification badges across anchors, and produces colored debug overlays.
pub fn inspect_pcr_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &PcrAnchorProfile,
) -> PcrFrameDiagnostic {
    let nav_strip = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(40.0, 976.0, 1840.0, 96.0),
    );
    let left_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(0.0, 180.0, 64.0, 660.0),
    );
    let right_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(1856.0, 180.0, 64.0, 660.0),
    );
    let center_panel = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(460.0, 180.0, 1000.0, 660.0),
    );

    // PCR modal dialogs dim outer borders & bottom nav strongly while keeping a bright white/cream
    // rounded panel in the center.
    let center_dimmed_modal = center_panel.mean_luma > left_margin.mean_luma + 45.0
        && ((left_margin.dark_ratio >= 0.50 && right_margin.dark_ratio >= 0.50)
            || (nav_strip.mean_luma < 52.0 && left_margin.mean_luma < 90.0));

    let modal_backdrop_dark = center_dimmed_modal;
    // PCR bottom navigation strip is bright white/pastel with icon texture (std >= 14, luma >= 55).
    let bottom_nav_visible = !modal_backdrop_dark
        && nav_strip.pixel_count > 0
        && nav_strip.luma_std >= 14.0
        && nav_strip.mean_luma >= 55.0;

    let screen_state = if center_dimmed_modal {
        let close_btn = profile
            .anchors
            .get("modal_close")
            .copied()
            .unwrap_or_else(|| LogicalRect::new(820.0, 865.0, 280.0, 82.0));
        let close_stats = sample_region_color_stats(rgba, width, height, close_btn);
        if close_stats.mean_luma >= 140.0 {
            PcrScreenState::LoginBonusOrNoticePopup
        } else {
            PcrScreenState::RewardPopup
        }
    } else if bottom_nav_visible {
        let candidates = [
            ("nav_home", PcrScreenState::Home),
            ("nav_quest", PcrScreenState::QuestHub),
            ("nav_guildhouse", PcrScreenState::Guildhouse),
            ("nav_menu", PcrScreenState::Menu),
        ];
        let mut best_state = PcrScreenState::Home;
        let mut best_score = -1.0f32;
        let mut second_score = -1.0f32;
        for (key, state) in candidates {
            if let Some(rect) = profile.anchors.get(key) {
                let sc = nav_tab_highlight_score(rgba, width, height, *rect);
                if sc > best_score {
                    second_score = best_score;
                    best_score = sc;
                    best_state = state;
                } else if sc > second_score {
                    second_score = sc;
                }
            }
        }
        if best_score - second_score >= 12.0 {
            best_state
        } else {
            PcrScreenState::Home
        }
    } else {
        PcrScreenState::Unknown
    };

    let mut anchor_probes = Vec::new();
    let mut active_red_dot_keys = Vec::new();
    let mut overlays = Vec::new();

    for meta in ANCHOR_CATALOG {
        let Some(&rect) = profile.anchors.get(meta.key) else {
            continue;
        };
        let red_dot = detect_red_dot_in_rect(rgba, width, height, rect);
        let btn = is_button_enabled(rgba, width, height, rect);
        if meta.scan_red_dot && red_dot.present {
            active_red_dot_keys.push(meta.key.to_owned());
        }
        let color_rgba: u32 = if meta.scan_red_dot && red_dot.present {
            0xEF4444FF
        } else if meta.group == "guard" {
            0xF59E0BFF
        } else if meta.group == "nav" {
            0x38BDF8FF
        } else {
            0x22C55EFF
        };
        let label = if meta.scan_red_dot && red_dot.present {
            format!("[紅點] {}", meta.label_zh_tw)
        } else {
            meta.label_zh_tw.to_owned()
        };
        overlays.push(RoiOverlayBox {
            rect,
            label,
            color_rgba,
            confidence: if meta.scan_red_dot && red_dot.present {
                Some(red_dot.red_ratio)
            } else {
                None
            },
        });
        anchor_probes.push(PcrAnchorProbeReport {
            key: meta.key.to_owned(),
            label_zh_tw: meta.label_zh_tw.to_owned(),
            group: meta.group.to_owned(),
            rect,
            red_dot,
            button_enabled: btn.enabled,
        });
    }

    for zone in &profile.forbidden_zones {
        overlays.push(RoiOverlayBox {
            rect: zone.rect,
            label: format!("[禁區] {}", zone.label),
            color_rgba: 0xDC2626FF,
            confidence: None,
        });
    }

    PcrFrameDiagnostic {
        screen_state,
        screen_label_zh_tw: screen_state.as_zh_tw_label().to_owned(),
        bottom_nav_visible,
        modal_backdrop_dark,
        calibrated: profile.calibrated,
        active_red_dot_keys,
        anchor_probes,
        overlays,
    }
}

/// Official `game-pcr-tw` base plugin implementation.
pub struct GamePcrTwPlugin {
    manifest: PluginManifest,
}

impl Default for GamePcrTwPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GamePcrTwPlugin {
    pub fn new() -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: GAME_ID.to_owned(),
                name: "超異域公主連結☆Re:Dive（台服 So-net 繁中）遊戲底座".to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                kind: PluginKind::GameBase,
                game_id: GAME_ID.to_owned(),
                min_core_version: "0.1.0".to_owned(),
                requires: Vec::new(),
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
        }
    }
}

impl EphemerisPlugin for GamePcrTwPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, _config: &serde_json::Value) -> Result<(), PluginError> {
        Ok(())
    }

    fn plan(&self, _ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        Ok(ExecutionPlan::default())
    }

    fn execute_step(
        &self,
        _ctx: &mut dyn HostGuardedContext,
        _step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError> {
        Ok(StepOutcome::Completed {
            summary: "game-pcr-tw base navigation & red-dot anchor provider active".into(),
            processed_count: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_pcr_profile_anchors_are_outside_forbidden_zones() {
        let profile = PcrAnchorProfile::default_tw_sonet();
        assert!(!profile.calibrated);
        assert_eq!(profile.server_region, "tw");
        assert_eq!(profile.locale, "zh-TW");
        assert_eq!(profile.forbidden_zones.len(), 4);

        for (key, rect) in &profile.anchors {
            let center = LogicalPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
            assert!(
                profile.point_in_forbidden_zone(center).is_none(),
                "anchor `{key}` center {center:?} overlaps a forbidden zone"
            );
        }
    }

    #[test]
    fn navigation_graph_finds_shortest_paths_between_hubs_and_quest_modes() {
        let path = shortest_pcr_nav_path(PcrScreenState::Guildhouse, PcrScreenState::Grotto)
            .expect("path must exist");
        assert_eq!(
            path.iter().map(|s| s.anchor_key).collect::<Vec<_>>(),
            vec!["nav_quest", "quest_grotto_entry"]
        );

        let ret =
            shortest_pcr_nav_path(PcrScreenState::BattleArena, PcrScreenState::PresentBoxModal)
                .expect("path must exist");
        assert_eq!(
            ret.iter().map(|s| s.anchor_key).collect::<Vec<_>>(),
            vec!["back_button", "nav_home", "home_present_box"]
        );
    }

    #[test]
    fn inspect_pcr_frame_detects_home_red_dots_and_dimmed_modal() {
        let (w, h) = (1920u32, 1080u32);
        let profile = PcrAnchorProfile::default_tw_sonet();
        let mut frame = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in frame.as_chunks_mut::<4>().0.iter_mut() {
            *px = [120, 140, 165, 255];
        }
        // Paint textured pastel bottom nav bar
        for y in 976..1072 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 40..1880 {
                let idx = row + (x as usize) * 4;
                let shade = if (x / 12) % 2 == 0 { 220 } else { 150 };
                frame[idx..idx + 4].copy_from_slice(&[shade, shade, shade, 255]);
            }
        }
        // Highlight nav_quest with vivid blue/gold glow
        let quest = profile.anchors["nav_quest"];
        for y in (quest.y as u32)..((quest.y + quest.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (quest.x as u32)..((quest.x + quest.width) as u32) {
                let idx = row + (x as usize) * 4;
                frame[idx..idx + 4].copy_from_slice(&[255, 210, 75, 255]);
            }
        }
        // Paint vivid red notification dot on `home_present_box`
        let gift = profile.anchors["home_present_box"];
        for y in (gift.y as u32 + 6)..(gift.y as u32 + 24) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (gift.x as u32 + 100)..(gift.x as u32 + 120) {
                let idx = row + (x as usize) * 4;
                frame[idx..idx + 4].copy_from_slice(&[240, 32, 38, 255]);
            }
        }

        let diag = inspect_pcr_frame(&frame, w, h, &profile);
        assert_eq!(diag.screen_state, PcrScreenState::QuestHub);
        assert!(diag.bottom_nav_visible);
        assert!(!diag.modal_backdrop_dark);
        assert!(diag
            .active_red_dot_keys
            .contains(&"home_present_box".to_owned()));

        // Now paint a dimmed popup modal (dark outer margins, bright center dialog + close button)
        let mut modal = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in modal.as_chunks_mut::<4>().0.iter_mut() {
            *px = [24, 26, 32, 255];
        }
        for y in 180..840 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 460..1460 {
                let idx = row + (x as usize) * 4;
                modal[idx..idx + 4].copy_from_slice(&[242, 238, 232, 255]);
            }
        }
        let close = profile.anchors["modal_close"];
        for y in (close.y as u32)..((close.y + close.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (close.x as u32)..((close.x + close.width) as u32) {
                let idx = row + (x as usize) * 4;
                modal[idx..idx + 4].copy_from_slice(&[215, 220, 230, 255]);
            }
        }
        let modal_diag = inspect_pcr_frame(&modal, w, h, &profile);
        assert_eq!(
            modal_diag.screen_state,
            PcrScreenState::LoginBonusOrNoticePopup
        );
        assert!(!modal_diag.bottom_nav_visible);
        assert!(modal_diag.modal_backdrop_dark);
    }
}
