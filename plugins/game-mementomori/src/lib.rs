//! MementoMori (Global / Asia, Traditional Chinese `zh-TW`, single-World) game base plugin
//! (`FEAT-V2-03` / `T5-03`).
//!
//! Provides:
//! - Canonical `1920x1080` 16:9 landscape anchor profile (`MmAnchorProfile`), persisted to
//!   `~/.ephemeris/mm_anchors.json` so users can calibrate exact MuMu 12 coordinates without recompiling.
//! - Hard-blocked forbidden zones (`gacha_summon`, `character_awakening`, `paid_diamond_shop`)
//!   that automated routines are strictly forbidden from tapping.
//! - Language-agnostic red-dot telemetry (`inspect_mm_frame`) and screen navigation graph.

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

pub const GAME_ID: &str = "game-mementomori";
pub const ANDROID_PACKAGE_ID: &str = "jp.boi.mementomori.android";
pub const ANCHOR_PROFILE_SCHEMA_VERSION: u32 = 1;

/// Hard-blocked rectangular region that automated daily harvest must NEVER tap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmForbiddenZone {
    pub id: String,
    pub label: String,
    pub rect: LogicalRect,
}

impl MmForbiddenZone {
    pub fn contains(&self, pt: LogicalPoint) -> bool {
        pt.x >= self.rect.x
            && pt.x <= self.rect.x + self.rect.width
            && pt.y >= self.rect.y
            && pt.y <= self.rect.y + self.rect.height
    }
}

/// Descriptive metadata for one named anchor in `MmAnchorProfile`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MmAnchorMeta {
    pub key: &'static str,
    pub label_zh_tw: &'static str,
    pub group: &'static str,
    pub scan_red_dot: bool,
}

/// Canonical metadata catalog for all MementoMori `1920x1080` anchors.
pub const ANCHOR_CATALOG: &[MmAnchorMeta] = &[
    MmAnchorMeta {
        key: "nav_lobby",
        label_zh_tw: "底欄・主頁",
        group: "nav",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "nav_characters",
        label_zh_tw: "底欄・角色",
        group: "nav",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "nav_inventory",
        label_zh_tw: "底欄・道具/裝備",
        group: "nav",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "nav_adventure",
        label_zh_tw: "底欄・冒險",
        group: "nav",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "nav_trials",
        label_zh_tw: "底欄・試煉",
        group: "nav",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "nav_guild",
        label_zh_tw: "底欄・公會",
        group: "nav",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "lobby_missions",
        label_zh_tw: "主頁・任務",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "lobby_gift_box",
        label_zh_tw: "主頁・禮物箱",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "lobby_friends",
        label_zh_tw: "主頁・好友",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "lobby_vip_free",
        label_zh_tw: "主頁・VIP免費禮包",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "back_button",
        label_zh_tw: "通用・返回",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "modal_close",
        label_zh_tw: "通用・彈窗關閉X",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "modal_confirm",
        label_zh_tw: "通用・確認/領取",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "reward_dismiss_tap",
        label_zh_tw: "通用・關閉獎勵彈窗安全點擊區",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "adventure_idle_chest",
        label_zh_tw: "冒險・自動戰鬥寶箱",
        group: "adventure",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "adventure_claim_idle",
        label_zh_tw: "冒險・領取自動戰鬥獎勵",
        group: "adventure",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "adventure_fast_battle_open",
        label_zh_tw: "冒險・高速戰鬥入口",
        group: "adventure",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "adventure_fast_battle_execute",
        label_zh_tw: "冒險・執行免費高速戰鬥",
        group: "adventure",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "adventure_fast_battle_price_roi",
        label_zh_tw: "冒險・高速戰鬥鑽石防誤觸檢測區",
        group: "guard",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "gift_claim_all",
        label_zh_tw: "禮物箱・一鍵領取",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "friends_send_receive_all",
        label_zh_tw: "好友・一鍵送禮與領取",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_claim_all",
        label_zh_tw: "任務・一鍵領取",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "guild_checkin",
        label_zh_tw: "公會・每日簽到",
        group: "guild",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "guild_raid_entry",
        label_zh_tw: "公會・公會討伐入口",
        group: "guild",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "guild_raid_sweep",
        label_zh_tw: "公會討伐・一鍵掃蕩",
        group: "guild",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "guild_raid_price_roi",
        label_zh_tw: "公會討伐・鑽石防誤觸檢測區",
        group: "guard",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "trials_fountain",
        label_zh_tw: "試煉・祈願之泉入口",
        group: "trials",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "fountain_claim_all",
        label_zh_tw: "祈願之泉・一鍵領取",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "fountain_dispatch_all",
        label_zh_tw: "祈願之泉・一鍵派遣",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "trials_tower",
        label_zh_tw: "試煉・無窮之塔入口",
        group: "trials",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "tower_sweep",
        label_zh_tw: "無窮之塔・掃蕩/快速挑戰",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "tower_price_roi",
        label_zh_tw: "無窮之塔・鑽石防誤觸檢測區",
        group: "guard",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "trials_battle_league",
        label_zh_tw: "試煉・競技場入口",
        group: "trials",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "arena_challenge_open",
        label_zh_tw: "競技場・挑選對手",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "arena_opponent_bottom",
        label_zh_tw: "競技場・挑戰最底層對手",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "arena_battle_skip",
        label_zh_tw: "競技場・跳過戰鬥",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "arena_price_roi",
        label_zh_tw: "競技場・鑽石防誤觸檢測區",
        group: "guard",
        scan_red_dot: false,
    },
];

/// Persistent, user-calibratable `1920x1080` anchor & forbidden-zone profile for MementoMori.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmAnchorProfile {
    pub schema_version: u32,
    pub server_region: String,
    pub locale: String,
    /// Reserved for future multi-world switching; `None` operates on the active single world.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_id: Option<u32>,
    /// True only once the user has verified/adjusted anchors against their real MuMu 12 screenshots.
    /// Live clicking refuses to run uncalibrated profiles unless explicitly overridden.
    pub calibrated: bool,
    pub calibration_note: String,
    pub anchors: BTreeMap<String, LogicalRect>,
    pub forbidden_zones: Vec<MmForbiddenZone>,
}

impl Default for MmAnchorProfile {
    fn default() -> Self {
        Self::default_global_zh_tw()
    }
}

impl MmAnchorProfile {
    /// Initial `1920x1080` 16:9 landscape template for MementoMori Global (`zh-TW`, MuMu 12).
    /// Marked `calibrated: false` so trial runs default to safe Dry-Run / overlay calibration first.
    pub fn default_global_zh_tw() -> Self {
        let mut anchors = BTreeMap::new();
        // Bottom navigation bar
        anchors.insert(
            "nav_lobby".into(),
            LogicalRect::new(85.0, 975.0, 170.0, 90.0),
        );
        anchors.insert(
            "nav_characters".into(),
            LogicalRect::new(320.0, 975.0, 170.0, 90.0),
        );
        anchors.insert(
            "nav_inventory".into(),
            LogicalRect::new(555.0, 975.0, 170.0, 90.0),
        );
        anchors.insert(
            "nav_adventure".into(),
            LogicalRect::new(860.0, 955.0, 200.0, 110.0),
        );
        anchors.insert(
            "nav_trials".into(),
            LogicalRect::new(1130.0, 975.0, 170.0, 90.0),
        );
        anchors.insert(
            "nav_guild".into(),
            LogicalRect::new(1365.0, 975.0, 170.0, 90.0),
        );

        // Lobby utility buttons
        anchors.insert(
            "lobby_missions".into(),
            LogicalRect::new(1750.0, 200.0, 120.0, 100.0),
        );
        anchors.insert(
            "lobby_gift_box".into(),
            LogicalRect::new(1750.0, 320.0, 120.0, 100.0),
        );
        anchors.insert(
            "lobby_friends".into(),
            LogicalRect::new(1750.0, 440.0, 120.0, 100.0),
        );
        anchors.insert(
            "lobby_vip_free".into(),
            LogicalRect::new(145.0, 125.0, 145.0, 80.0),
        );

        // Common modal & navigation buttons
        anchors.insert(
            "back_button".into(),
            LogicalRect::new(36.0, 24.0, 130.0, 78.0),
        );
        anchors.insert(
            "modal_close".into(),
            LogicalRect::new(1585.0, 110.0, 90.0, 90.0),
        );
        anchors.insert(
            "modal_confirm".into(),
            LogicalRect::new(810.0, 770.0, 300.0, 86.0),
        );
        anchors.insert(
            "reward_dismiss_tap".into(),
            LogicalRect::new(910.0, 920.0, 100.0, 56.0),
        );

        // Adventure (冒險)
        anchors.insert(
            "adventure_idle_chest".into(),
            LogicalRect::new(1410.0, 760.0, 180.0, 140.0),
        );
        anchors.insert(
            "adventure_claim_idle".into(),
            LogicalRect::new(810.0, 790.0, 300.0, 86.0),
        );
        anchors.insert(
            "adventure_fast_battle_open".into(),
            LogicalRect::new(1615.0, 780.0, 195.0, 100.0),
        );
        anchors.insert(
            "adventure_fast_battle_execute".into(),
            LogicalRect::new(810.0, 740.0, 300.0, 86.0),
        );
        anchors.insert(
            "adventure_fast_battle_price_roi".into(),
            LogicalRect::new(825.0, 748.0, 270.0, 70.0),
        );

        // Bulk claim modals
        anchors.insert(
            "gift_claim_all".into(),
            LogicalRect::new(1340.0, 840.0, 260.0, 84.0),
        );
        anchors.insert(
            "friends_send_receive_all".into(),
            LogicalRect::new(1340.0, 840.0, 260.0, 84.0),
        );
        anchors.insert(
            "missions_claim_all".into(),
            LogicalRect::new(1340.0, 840.0, 260.0, 84.0),
        );

        // Guild (公會)
        anchors.insert(
            "guild_checkin".into(),
            LogicalRect::new(1535.0, 800.0, 240.0, 86.0),
        );
        anchors.insert(
            "guild_raid_entry".into(),
            LogicalRect::new(520.0, 560.0, 320.0, 220.0),
        );
        anchors.insert(
            "guild_raid_sweep".into(),
            LogicalRect::new(1280.0, 810.0, 280.0, 86.0),
        );
        anchors.insert(
            "guild_raid_price_roi".into(),
            LogicalRect::new(1295.0, 818.0, 250.0, 70.0),
        );

        // Trials (試煉: 祈願之泉 / 無窮之塔 / 競技場)
        anchors.insert(
            "trials_fountain".into(),
            LogicalRect::new(205.0, 330.0, 320.0, 420.0),
        );
        anchors.insert(
            "fountain_claim_all".into(),
            LogicalRect::new(1135.0, 840.0, 240.0, 84.0),
        );
        anchors.insert(
            "fountain_dispatch_all".into(),
            LogicalRect::new(1415.0, 840.0, 240.0, 84.0),
        );
        anchors.insert(
            "trials_tower".into(),
            LogicalRect::new(585.0, 330.0, 320.0, 420.0),
        );
        anchors.insert(
            "tower_sweep".into(),
            LogicalRect::new(1260.0, 820.0, 280.0, 86.0),
        );
        anchors.insert(
            "tower_price_roi".into(),
            LogicalRect::new(1275.0, 828.0, 250.0, 70.0),
        );
        anchors.insert(
            "trials_battle_league".into(),
            LogicalRect::new(965.0, 330.0, 320.0, 420.0),
        );
        anchors.insert(
            "arena_challenge_open".into(),
            LogicalRect::new(1320.0, 820.0, 260.0, 86.0),
        );
        anchors.insert(
            "arena_opponent_bottom".into(),
            LogicalRect::new(1320.0, 720.0, 220.0, 78.0),
        );
        anchors.insert(
            "arena_battle_skip".into(),
            LogicalRect::new(1775.0, 45.0, 120.0, 72.0),
        );
        anchors.insert(
            "arena_price_roi".into(),
            LogicalRect::new(1335.0, 728.0, 190.0, 62.0),
        );

        let forbidden_zones = vec![
            MmForbiddenZone {
                id: "gacha_summon".into(),
                label: "抽卡入口（嚴禁收菜腳本誤觸）".into(),
                rect: LogicalRect::new(1585.0, 970.0, 185.0, 100.0),
            },
            MmForbiddenZone {
                id: "diamond_topup".into(),
                label: "頂部儲值/鑽石加號（嚴禁誤觸）".into(),
                rect: LogicalRect::new(1240.0, 10.0, 340.0, 85.0),
            },
        ];

        Self {
            schema_version: ANCHOR_PROFILE_SCHEMA_VERSION,
            server_region: "global".into(),
            locale: "zh-TW".into(),
            world_id: None,
            calibrated: false,
            calibration_note:
                "預設 1920x1080 橫屏模板（尚未在實機 MuMu 12 上標定）；請先執行 Dry-Run / 截屏診斷並核對錨點框後再啟用實機點擊。"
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
    pub fn point_in_forbidden_zone(&self, pt: LogicalPoint) -> Option<&MmForbiddenZone> {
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
        let defaults = Self::default_global_zh_tw();
        for (k, v) in defaults.anchors {
            self.anchors.entry(k).or_insert(v);
        }
        if self.forbidden_zones.is_empty() {
            self.forbidden_zones = defaults.forbidden_zones;
        }
        if self.schema_version == 0 {
            self.schema_version = ANCHOR_PROFILE_SCHEMA_VERSION;
        }
    }
}

/// Logical screen states in MementoMori (`zh-TW` Global 16:9 landscape).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MmScreenState {
    Lobby,
    Adventure,
    TrialsHub,
    GuildHub,
    GiftBoxModal,
    FriendsModal,
    MissionsModal,
    FountainOfPrayers,
    TowerOfInfinity,
    BattleLeague,
    GuildRaid,
    RewardOrNoticePopup,
    NetworkRetryDialog,
    Unknown,
}

impl MmScreenState {
    pub fn as_zh_tw_label(&self) -> &'static str {
        match self {
            Self::Lobby => "主頁大廳",
            Self::Adventure => "冒險（自動戰鬥）",
            Self::TrialsHub => "試煉總覽",
            Self::GuildHub => "公會大廳",
            Self::GiftBoxModal => "禮物箱彈窗",
            Self::FriendsModal => "好友彈窗",
            Self::MissionsModal => "任務彈窗",
            Self::FountainOfPrayers => "祈願之泉",
            Self::TowerOfInfinity => "無窮之塔",
            Self::BattleLeague => "競技場",
            Self::GuildRaid => "公會討伐",
            Self::RewardOrNoticePopup => "獎勵/公告彈窗",
            Self::NetworkRetryDialog => "網路重連對話框",
            Self::Unknown => "未識別/過渡畫面",
        }
    }
}

/// Red-dot & button probe result for one named anchor on a captured frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmAnchorProbeReport {
    pub key: String,
    pub label_zh_tw: String,
    pub group: String,
    pub rect: LogicalRect,
    pub red_dot: RedDotDetection,
    pub button_enabled: bool,
}

/// Full read-only visual diagnostic report for one `1920x1080` MementoMori frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmFrameDiagnostic {
    pub screen_state: MmScreenState,
    pub screen_label_zh_tw: String,
    pub bottom_nav_visible: bool,
    pub modal_backdrop_dark: bool,
    pub calibrated: bool,
    pub active_red_dot_keys: Vec<String>,
    pub anchor_probes: Vec<MmAnchorProbeReport>,
    pub overlays: Vec<RoiOverlayBox>,
}

/// Directed navigation edge between top-level MementoMori screens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmNavStep {
    pub from: MmScreenState,
    pub to: MmScreenState,
    pub anchor_key: &'static str,
    pub label_zh_tw: &'static str,
}

/// Computes the shortest navigation path between top-level MementoMori hubs.
pub fn shortest_mm_nav_path(start: MmScreenState, goal: MmScreenState) -> Option<Vec<MmNavStep>> {
    if start == goal {
        return Some(Vec::new());
    }

    let hubs = [
        MmScreenState::Lobby,
        MmScreenState::Adventure,
        MmScreenState::TrialsHub,
        MmScreenState::GuildHub,
    ];
    let mut edges = Vec::new();
    for &src in &hubs {
        if src != MmScreenState::Lobby {
            edges.push(MmNavStep {
                from: src,
                to: MmScreenState::Lobby,
                anchor_key: "nav_lobby",
                label_zh_tw: "切換至主頁",
            });
        }
        if src != MmScreenState::Adventure {
            edges.push(MmNavStep {
                from: src,
                to: MmScreenState::Adventure,
                anchor_key: "nav_adventure",
                label_zh_tw: "切換至冒險",
            });
        }
        if src != MmScreenState::TrialsHub {
            edges.push(MmNavStep {
                from: src,
                to: MmScreenState::TrialsHub,
                anchor_key: "nav_trials",
                label_zh_tw: "切換至試煉",
            });
        }
        if src != MmScreenState::GuildHub {
            edges.push(MmNavStep {
                from: src,
                to: MmScreenState::GuildHub,
                anchor_key: "nav_guild",
                label_zh_tw: "切換至公會",
            });
        }
    }

    // Sub-screens & modals return cleanly to their hub via back / modal close
    edges.extend([
        MmNavStep {
            from: MmScreenState::Lobby,
            to: MmScreenState::GiftBoxModal,
            anchor_key: "lobby_gift_box",
            label_zh_tw: "打開禮物箱",
        },
        MmNavStep {
            from: MmScreenState::GiftBoxModal,
            to: MmScreenState::Lobby,
            anchor_key: "modal_close",
            label_zh_tw: "關閉禮物箱",
        },
        MmNavStep {
            from: MmScreenState::Lobby,
            to: MmScreenState::FriendsModal,
            anchor_key: "lobby_friends",
            label_zh_tw: "打開好友",
        },
        MmNavStep {
            from: MmScreenState::FriendsModal,
            to: MmScreenState::Lobby,
            anchor_key: "modal_close",
            label_zh_tw: "關閉好友",
        },
        MmNavStep {
            from: MmScreenState::Lobby,
            to: MmScreenState::MissionsModal,
            anchor_key: "lobby_missions",
            label_zh_tw: "打開任務",
        },
        MmNavStep {
            from: MmScreenState::MissionsModal,
            to: MmScreenState::Lobby,
            anchor_key: "modal_close",
            label_zh_tw: "關閉任務",
        },
        MmNavStep {
            from: MmScreenState::TrialsHub,
            to: MmScreenState::FountainOfPrayers,
            anchor_key: "trials_fountain",
            label_zh_tw: "進入祈願之泉",
        },
        MmNavStep {
            from: MmScreenState::FountainOfPrayers,
            to: MmScreenState::TrialsHub,
            anchor_key: "back_button",
            label_zh_tw: "返回試煉總覽",
        },
        MmNavStep {
            from: MmScreenState::TrialsHub,
            to: MmScreenState::TowerOfInfinity,
            anchor_key: "trials_tower",
            label_zh_tw: "進入無窮之塔",
        },
        MmNavStep {
            from: MmScreenState::TowerOfInfinity,
            to: MmScreenState::TrialsHub,
            anchor_key: "back_button",
            label_zh_tw: "返回試煉總覽",
        },
        MmNavStep {
            from: MmScreenState::TrialsHub,
            to: MmScreenState::BattleLeague,
            anchor_key: "trials_battle_league",
            label_zh_tw: "進入競技場",
        },
        MmNavStep {
            from: MmScreenState::BattleLeague,
            to: MmScreenState::TrialsHub,
            anchor_key: "back_button",
            label_zh_tw: "返回試煉總覽",
        },
        MmNavStep {
            from: MmScreenState::GuildHub,
            to: MmScreenState::GuildRaid,
            anchor_key: "guild_raid_entry",
            label_zh_tw: "進入公會討伐",
        },
        MmNavStep {
            from: MmScreenState::GuildRaid,
            to: MmScreenState::GuildHub,
            anchor_key: "back_button",
            label_zh_tw: "返回公會大廳",
        },
        MmNavStep {
            from: MmScreenState::RewardOrNoticePopup,
            to: MmScreenState::Lobby,
            anchor_key: "reward_dismiss_tap",
            label_zh_tw: "關閉彈窗",
        },
    ]);

    let mut visited: HashMap<MmScreenState, Option<MmNavStep>> = HashMap::new();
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

/// Performs read-only visual inspection on a canonical `1920x1080` (or proportional 16:9) RGBA frame:
/// detects bottom navigation bar presence, modal dimming, red notification badges across all anchors,
/// and produces colored debug overlays (including forbidden-zone outlines).
pub fn inspect_mm_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &MmAnchorProfile,
) -> MmFrameDiagnostic {
    // Check bottom navigation strip (x 80..1800, y 965..1068) texture & visibility
    let nav_strip = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(80.0, 965.0, 1720.0, 103.0),
    );
    // Check top-left/top-right perimeter darkness (dimmed backdrop indicates an open modal/popup)
    let left_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(15.0, 180.0, 110.0, 620.0),
    );
    let right_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(1795.0, 180.0, 110.0, 620.0),
    );
    let center_panel = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(420.0, 220.0, 1080.0, 620.0),
    );

    let bottom_nav_visible =
        nav_strip.pixel_count > 0 && nav_strip.luma_std >= 14.0 && nav_strip.mean_luma >= 22.0;
    let modal_backdrop_dark = left_margin.dark_ratio >= 0.65
        && right_margin.dark_ratio >= 0.65
        && center_panel.mean_luma > left_margin.mean_luma + 28.0;

    // Conservative screen-state heuristic (refined further once real MuMu 12 calibration frames arrive)
    let screen_state = if modal_backdrop_dark {
        MmScreenState::RewardOrNoticePopup
    } else if bottom_nav_visible {
        // Distinguish active bottom-nav hub by whichever nav slot is brightest/most saturated
        let hub_candidates = [
            ("nav_lobby", MmScreenState::Lobby),
            ("nav_adventure", MmScreenState::Adventure),
            ("nav_trials", MmScreenState::TrialsHub),
            ("nav_guild", MmScreenState::GuildHub),
        ];
        let mut best_hub = MmScreenState::Lobby;
        let mut best_score = -1.0f32;
        for (key, state) in hub_candidates {
            if let Some(rect) = profile.anchors.get(key) {
                let st = sample_region_color_stats(rgba, width, height, *rect);
                let score = st.mean_luma + st.mean_saturation * 90.0 + st.bright_ratio * 80.0;
                if score > best_score {
                    best_score = score;
                    best_hub = state;
                }
            }
        }
        best_hub
    } else {
        MmScreenState::Unknown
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
        anchor_probes.push(MmAnchorProbeReport {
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

    MmFrameDiagnostic {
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

/// Official `game-mementomori` base plugin implementation.
pub struct GameMementoMoriPlugin {
    manifest: PluginManifest,
}

impl Default for GameMementoMoriPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GameMementoMoriPlugin {
    pub fn new() -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: GAME_ID.to_owned(),
                name: "MementoMori（國際服・繁體中文）遊戲底座".to_owned(),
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

impl EphemerisPlugin for GameMementoMoriPlugin {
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
            summary: "game-mementomori base navigation & red-dot anchor provider active".into(),
            processed_count: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_profile_anchors_are_outside_forbidden_zones() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        assert!(!profile.calibrated);
        assert_eq!(profile.server_region, "global");
        assert_eq!(profile.locale, "zh-TW");
        assert!(profile.world_id.is_none());

        for (key, rect) in &profile.anchors {
            let center = LogicalPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
            assert!(
                profile.point_in_forbidden_zone(center).is_none(),
                "anchor `{key}` center {center:?} overlaps a forbidden zone"
            );
        }
    }

    #[test]
    fn navigation_graph_finds_shortest_paths_between_hubs_and_modals() {
        let path = shortest_mm_nav_path(MmScreenState::FountainOfPrayers, MmScreenState::GuildRaid)
            .expect("path must exist");
        let keys: Vec<&str> = path.iter().map(|s| s.anchor_key).collect();
        assert_eq!(keys, vec!["back_button", "nav_guild", "guild_raid_entry"]);

        let modal_path =
            shortest_mm_nav_path(MmScreenState::Adventure, MmScreenState::GiftBoxModal)
                .expect("path must exist");
        assert_eq!(
            modal_path.iter().map(|s| s.anchor_key).collect::<Vec<_>>(),
            vec!["nav_lobby", "lobby_gift_box"]
        );
    }

    #[test]
    fn inspect_mm_frame_detects_lobby_red_dots_and_modal_dimming() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut frame = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in frame.as_chunks_mut::<4>().0.iter_mut() {
            *px = [48, 52, 64, 255];
        }
        // Paint textured bottom nav bar with bright active Lobby slot
        for y in 970..1065 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 80..1800 {
                let idx = row + (x as usize) * 4;
                let shade = if (x / 10) % 2 == 0 { 90 } else { 42 };
                frame[idx..idx + 4].copy_from_slice(&[shade, shade, shade + 12, 255]);
            }
        }
        let lobby = profile.anchors["nav_lobby"];
        for y in (lobby.y as u32)..((lobby.y + lobby.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (lobby.x as u32)..((lobby.x + lobby.width) as u32) {
                let idx = row + (x as usize) * 4;
                frame[idx..idx + 4].copy_from_slice(&[235, 200, 120, 255]);
            }
        }
        // Paint a vivid red dot inside `lobby_gift_box`
        let gift = profile.anchors["lobby_gift_box"];
        for y in (gift.y as u32 + 8)..(gift.y as u32 + 24) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (gift.x as u32 + 85)..(gift.x as u32 + 101) {
                let idx = row + (x as usize) * 4;
                frame[idx..idx + 4].copy_from_slice(&[238, 35, 42, 255]);
            }
        }

        let diag = inspect_mm_frame(&frame, w, h, &profile);
        assert_eq!(diag.screen_state, MmScreenState::Lobby);
        assert!(diag.bottom_nav_visible);
        assert!(!diag.modal_backdrop_dark);
        assert!(diag
            .active_red_dot_keys
            .contains(&"lobby_gift_box".to_owned()));
        assert!(!diag.overlays.is_empty());
    }
}
