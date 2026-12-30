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
    detect_red_dot_in_rect, find_glyph, find_glyph_all, is_button_enabled,
    sample_region_color_stats, GlyphMatch, GlyphTemplate, RedDotDetection,
};
use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext,
    LogicalPoint, LogicalRect, PluginError, PluginKind, PluginManifest, PluginPermissions,
    PluginRuntimeConfig, RoiOverlayBox, StepOutcome, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};

pub const GAME_ID: &str = "game-mementomori";
pub const ANDROID_PACKAGE_ID: &str = "jp.boi.mementomori.android";
pub const ANCHOR_PROFILE_SCHEMA_VERSION: u32 = 4;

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
        key: "lobby_packs_entry",
        label_zh_tw: "主頁・精選組合入口（僅免費導航）",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "packs_diamond_tab",
        label_zh_tw: "精選組合・鑽石商店頁簽（僅免費導航）",
        group: "shop",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "vip_daily_entry",
        label_zh_tw: "鑽石商店・VIP每日福利入口",
        group: "shop",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "vip_daily_gift_chest",
        label_zh_tw: "VIP特權・每日免費寶箱",
        group: "shop",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "vip_daily_gift_badge",
        label_zh_tw: "VIP特權・免費寶箱可領紅點",
        group: "shop",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "vip_daily_close",
        label_zh_tw: "VIP特權・關閉",
        group: "shop",
        scan_red_dot: false,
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
        key: "login_bonus_cancel",
        label_zh_tw: "登入簽到・取消",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "login_bonus_claim",
        label_zh_tw: "登入簽到・領取",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "event_signin_claim",
        label_zh_tw: "活動簽到・領取",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "adventure_idle_bag",
        label_zh_tw: "冒險・掛機獎勵錢袋",
        group: "adventure",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "idle_reward_claim",
        label_zh_tw: "冒險・報酬領取提示「領取」",
        group: "adventure",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "lobby_monthly_signin",
        label_zh_tw: "主頁・簽到獎勵（每月累計）",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "lobby_event_signin",
        label_zh_tw: "主頁・活動簽到獎勵",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "lobby_world_reward",
        label_zh_tw: "主頁・世界獎勵",
        group: "lobby",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "world_reward_claim",
        label_zh_tw: "世界獎勵・金色領取（掃描定位）",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "fountain_auto_expedition",
        label_zh_tw: "祈願之泉・自動遠征",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "fountain_auto_dispatch",
        label_zh_tw: "祈願之泉・自動遠征彈窗「遠征」",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "trials_time_cave",
        label_zh_tw: "試煉・時空洞窟入口",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "trials_phantom_temple",
        label_zh_tw: "試煉・幻影神殿入口（預留）",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "trials_peak_arena",
        label_zh_tw: "試煉・巔峰競技場入口（預留）",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "cave_skip",
        label_zh_tw: "時空洞窟・跳過（沙漏）",
        group: "trials",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "cave_skip_confirm",
        label_zh_tw: "時空洞窟・跳過彈窗「前進」",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "stage_node_next",
        label_zh_tw: "冒險・主線關卡節點（掃蕩入口）",
        group: "adventure",
        scan_red_dot: true,
    },
    MmAnchorMeta {
        key: "stage_sweep",
        label_zh_tw: "冒險・關卡彈窗「掃蕩」",
        group: "adventure",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "stage_sweep_confirm",
        label_zh_tw: "冒險・自動掃蕩確認「掃蕩」",
        group: "adventure",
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
        key: "guild_raid_sweep_confirm",
        label_zh_tw: "公會討伐・掃蕩確認框「掃蕩」",
        group: "guild",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "guild_raid_next_boss",
        label_zh_tw: "公會討伐・切換下一個頭目（右箭頭）",
        group: "guild",
        scan_red_dot: true,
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
    MmAnchorMeta {
        key: "tower_sweep_confirm",
        label_zh_tw: "無窮之塔・自動掃蕩確認「掃蕩」",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "tower_result_dismiss",
        label_zh_tw: "無窮之塔・關閉戰利品（點彈窗外左側空白）",
        group: "trials",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_claim_row",
        label_zh_tw: "任務・逐行金色領取（掃描定位）",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_chest_1",
        label_zh_tw: "任務・活躍度寶箱 20",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_chest_2",
        label_zh_tw: "任務・活躍度寶箱 40",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_chest_3",
        label_zh_tw: "任務・活躍度寶箱 60",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_chest_4",
        label_zh_tw: "任務・活躍度寶箱 80",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_chest_5",
        label_zh_tw: "任務・活躍度寶箱 100",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "missions_tab_weekly",
        label_zh_tw: "任務・「每週」頁簽",
        group: "lobby",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "popup_outside_tap",
        label_zh_tw: "通用・點彈窗外下方空白關閉獎勵/確認獎勵",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "system_error_close",
        label_zh_tw: "系統錯誤（連線中斷）・關閉",
        group: "common",
        scan_red_dot: false,
    },
    MmAnchorMeta {
        key: "title_tap_start",
        label_zh_tw: "標題畫面・TAP TO START",
        group: "common",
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
    /// Calibrated `1920x1080` 16:9 landscape template for MementoMori Global (`zh-TW`, MuMu 12),
    /// measured from 10 live MuMu 12 screenshots (Lobby, Adventure, Fast Battle, Gift Box, Friends,
    /// Guild Hub, Guild Raid, Trials Hub, Fountain of Prayers, Missions).
    /// Marked `calibrated: false` by default so new setups still confirm via Dry-Run / overlay first.
    pub fn default_global_zh_tw() -> Self {
        let mut anchors = BTreeMap::new();
        // Bottom navigation bar (8 tabs across 1920px: 主頁/角色/儲物箱/冒險/試煉/召喚[禁區]/聊天/公會)
        anchors.insert(
            "nav_lobby".into(),
            LogicalRect::new(105.0, 975.0, 155.0, 100.0),
        );
        anchors.insert(
            "nav_characters".into(),
            LogicalRect::new(330.0, 975.0, 155.0, 100.0),
        );
        anchors.insert(
            "nav_inventory".into(),
            LogicalRect::new(555.0, 975.0, 155.0, 100.0),
        );
        anchors.insert(
            "nav_adventure".into(),
            LogicalRect::new(780.0, 975.0, 155.0, 100.0),
        );
        anchors.insert(
            "nav_trials".into(),
            LogicalRect::new(1005.0, 975.0, 155.0, 100.0),
        );
        anchors.insert(
            "nav_guild".into(),
            LogicalRect::new(1675.0, 975.0, 160.0, 100.0),
        );

        // Lobby utility buttons (calibrated on real 01_lobby.png)
        anchors.insert(
            "lobby_missions".into(),
            LogicalRect::new(1808.0, 807.0, 110.0, 110.0),
        );
        anchors.insert(
            "lobby_gift_box".into(),
            LogicalRect::new(1427.0, 807.0, 110.0, 110.0),
        );
        anchors.insert(
            "lobby_friends".into(),
            LogicalRect::new(1688.0, 807.0, 110.0, 110.0),
        );
        anchors.insert(
            "lobby_vip_free".into(),
            LogicalRect::new(15.0, 325.0, 145.0, 125.0),
        );
        // VIP daily gift: the entry may cross the paid-pack *entry* zone through an explicit
        // navigation permit, but the purchase buttons below/right of the chest stay forbidden.
        // Measured from the user's 972x547 frames, mapped to 1920x1080 logical coordinates.
        anchors.insert(
            "lobby_packs_entry".into(),
            LogicalRect::new(140.0, 175.0, 135.0, 135.0),
        );
        anchors.insert(
            "packs_diamond_tab".into(),
            LogicalRect::new(80.0, 625.0, 370.0, 180.0),
        );
        anchors.insert(
            "vip_daily_entry".into(),
            LogicalRect::new(730.0, 610.0, 270.0, 145.0),
        );
        anchors.insert(
            "vip_daily_gift_chest".into(),
            LogicalRect::new(1470.0, 395.0, 235.0, 160.0),
        );
        anchors.insert(
            "vip_daily_gift_badge".into(),
            // Measured on 972x547 user frame 21 (red badge centroid x~1604..1632, y~440..472):
            // centred on the badge, excludes the grey chest frame to the right and the 750-price row below.
            LogicalRect::new(1595.0, 428.0, 64.0, 64.0),
        );
        anchors.insert(
            "vip_daily_close".into(),
            LogicalRect::new(830.0, 920.0, 270.0, 80.0),
        );

        // Common modal & navigation buttons (calibrated on 03_fast_battle / 04_gift_box / 10_missions)
        anchors.insert(
            "back_button".into(),
            LogicalRect::new(12.0, 10.0, 80.0, 70.0),
        );
        anchors.insert(
            "modal_close".into(),
            LogicalRect::new(1765.0, 52.0, 70.0, 70.0),
        );
        anchors.insert(
            "modal_confirm".into(),
            LogicalRect::new(986.0, 785.0, 260.0, 80.0),
        );
        anchors.insert(
            "reward_dismiss_tap".into(),
            LogicalRect::new(830.0, 922.0, 260.0, 76.0),
        );
        // Monthly / Daily Login Bonus popup (每月累計簽到: 取消 / 領取, calibrated on real MuMu 12 frame)
        anchors.insert(
            "login_bonus_cancel".into(),
            LogicalRect::new(678.0, 922.0, 260.0, 76.0),
        );
        anchors.insert(
            "login_bonus_claim".into(),
            LogicalRect::new(992.0, 922.0, 260.0, 76.0),
        );
        // Event sign-in popup (「佳節簽到獎勵」, measured on a real 2026-12-22 frame): the gold
        // 「領取」 button sits in the bottom-right panel (dense gold pixels x 1525-1784, y 878-953)
        // and the popup closes with the usual top-right X (`modal_close`, its centre (1800,87) lies
        // on the X strokes x 1774-1839, y 40-115). The 1000-diamond icon at ~(1290,755) is a
        // reward, outside this rect: the rect holds no gem pixels on that page.
        anchors.insert(
            "event_signin_claim".into(),
            LogicalRect::new(1525.0, 877.0, 260.0, 78.0),
        );

        // Adventure (主線冒險 & 高速戰鬥, calibrated on 02_adventure / 03_fast_battle)
        anchors.insert(
            "adventure_idle_chest".into(),
            LogicalRect::new(680.0, 635.0, 560.0, 180.0),
        );
        anchors.insert(
            "adventure_claim_idle".into(),
            LogicalRect::new(830.0, 785.0, 260.0, 80.0),
        );
        anchors.insert(
            "adventure_fast_battle_open".into(),
            LogicalRect::new(1790.0, 850.0, 70.0, 70.0),
        );
        anchors.insert(
            "adventure_fast_battle_execute".into(),
            LogicalRect::new(986.0, 785.0, 260.0, 80.0),
        );
        anchors.insert(
            "adventure_fast_battle_price_roi".into(),
            LogicalRect::new(995.0, 792.0, 240.0, 66.0),
        );

        // Bulk claim modals (calibrated on 04_gift_box / 05_friends / 10_missions)
        anchors.insert(
            "gift_claim_all".into(),
            LogicalRect::new(1508.0, 830.0, 260.0, 75.0),
        );
        anchors.insert(
            "friends_send_receive_all".into(),
            LogicalRect::new(1558.0, 855.0, 270.0, 80.0),
        );
        anchors.insert(
            "missions_claim_all".into(),
            LogicalRect::new(1525.0, 350.0, 195.0, 65.0),
        );

        // Guild (公會資訊 & 公會討伐戰, calibrated on 06_guild_hub / 07_guild_raid)
        anchors.insert(
            "guild_checkin".into(),
            LogicalRect::new(130.0, 260.0, 340.0, 55.0),
        );
        anchors.insert(
            "guild_raid_entry".into(),
            LogicalRect::new(968.0, 425.0, 385.0, 500.0),
        );
        anchors.insert(
            "guild_raid_sweep".into(),
            LogicalRect::new(1285.0, 858.0, 230.0, 76.0),
        );
        anchors.insert(
            "guild_raid_sweep_confirm".into(),
            LogicalRect::new(1000.0, 710.0, 230.0, 68.0),
        );
        anchors.insert(
            "guild_raid_next_boss".into(),
            LogicalRect::new(1836.0, 470.0, 70.0, 140.0),
        );
        anchors.insert(
            "guild_raid_price_roi".into(),
            LogicalRect::new(1418.0, 864.0, 220.0, 64.0),
        );

        // Trials (試煉: 祈願之泉 / 無窮之塔 / 古競技場, calibrated on 08_trials_hub / 09_fountain)
        anchors.insert(
            "trials_fountain".into(),
            LogicalRect::new(550.0, 445.0, 320.0, 95.0),
        );
        anchors.insert(
            "fountain_claim_all".into(),
            LogicalRect::new(1508.0, 855.0, 260.0, 80.0),
        );
        anchors.insert(
            "trials_tower".into(),
            LogicalRect::new(1335.0, 635.0, 300.0, 85.0),
        );
        anchors.insert(
            "tower_sweep".into(),
            LogicalRect::new(1508.0, 855.0, 260.0, 80.0),
        );
        anchors.insert(
            "tower_price_roi".into(),
            LogicalRect::new(1516.0, 862.0, 244.0, 66.0),
        );
        anchors.insert(
            "trials_battle_league".into(),
            LogicalRect::new(900.0, 590.0, 205.0, 55.0),
        );
        anchors.insert(
            "arena_challenge_open".into(),
            LogicalRect::new(1540.0, 805.0, 200.0, 78.0),
        );
        anchors.insert(
            "arena_opponent_bottom".into(),
            LogicalRect::new(1480.0, 720.0, 220.0, 78.0),
        );
        anchors.insert(
            "arena_battle_skip".into(),
            LogicalRect::new(1570.0, 955.0, 156.0, 92.0),
        );
        anchors.insert(
            "arena_price_roi".into(),
            LogicalRect::new(1490.0, 728.0, 200.0, 62.0),
        );
        // Added from live screenshots (2026-12-21): dialog buttons, tower floor selection and the
        // arena battle flow (挑戰 -> 戰鬥開始 -> 跳過 -> 結算).
        anchors.insert(
            "dialog_cancel".into(),
            LogicalRect::new(745.0, 794.0, 120.0, 56.0),
        );
        anchors.insert(
            "dialog_close".into(),
            LogicalRect::new(899.0, 932.0, 120.0, 56.0),
        );
        anchors.insert(
            "tower_enter_card".into(),
            LogicalRect::new(800.0, 300.0, 320.0, 350.0),
        );
        anchors.insert(
            "tower_floor_below".into(),
            LogicalRect::new(180.0, 660.0, 210.0, 115.0),
        );
        anchors.insert(
            "arena_battle_start".into(),
            LogicalRect::new(1538.0, 934.0, 200.0, 56.0),
        );

        // Added 2026-12-22 (rc.53) from live screenshots: lobby activity icons, idle reward popup,
        // world reward, fountain auto-expedition, time-space cave and the reserved trials pages.
        anchors.insert(
            "adventure_idle_bag".into(),
            LogicalRect::new(720.0, 630.0, 160.0, 120.0),
        );
        anchors.insert(
            "idle_reward_claim".into(),
            LogicalRect::new(830.0, 900.0, 260.0, 80.0),
        );
        anchors.insert(
            "lobby_monthly_signin".into(),
            LogicalRect::new(90.0, 285.0, 160.0, 120.0),
        );
        anchors.insert(
            "lobby_event_signin".into(),
            LogicalRect::new(100.0, 575.0, 150.0, 130.0),
        );
        anchors.insert(
            "lobby_world_reward".into(),
            LogicalRect::new(311.0, 167.0, 170.0, 110.0),
        );
        anchors.insert(
            "world_reward_claim".into(),
            LogicalRect::new(1363.0, 575.0, 200.0, 64.0),
        );
        anchors.insert(
            "fountain_auto_expedition".into(),
            LogicalRect::new(1530.0, 855.0, 200.0, 76.0),
        );
        anchors.insert(
            "fountain_auto_dispatch".into(),
            LogicalRect::new(1056.0, 932.0, 120.0, 56.0),
        );
        anchors.insert(
            "trials_time_cave".into(),
            LogicalRect::new(426.0, 712.0, 160.0, 80.0),
        );
        anchors.insert(
            "trials_phantom_temple".into(),
            LogicalRect::new(1186.0, 808.0, 160.0, 80.0),
        );
        anchors.insert(
            "trials_peak_arena".into(),
            LogicalRect::new(1114.0, 396.0, 160.0, 80.0),
        );

        anchors.insert(
            "cave_skip".into(),
            LogicalRect::new(1726.0, 900.0, 160.0, 130.0),
        );
        anchors.insert(
            "cave_skip_confirm".into(),
            LogicalRect::new(1056.0, 902.0, 120.0, 56.0),
        );

        anchors.insert(
            "stage_node_next".into(),
            LogicalRect::new(1138.0, 532.0, 160.0, 120.0),
        );
        anchors.insert(
            "stage_sweep".into(),
            LogicalRect::new(1056.0, 928.0, 120.0, 56.0),
        );
        anchors.insert(
            "stage_sweep_confirm".into(),
            LogicalRect::new(1056.0, 672.0, 120.0, 56.0),
        );

        // Added 2026-12-23 (rc.56) from the 2026-12-22/23 live run: tower auto-sweep dialog,
        // mission rows / activity chests / weekly tab, and connection-loss recovery.
        anchors.insert(
            "tower_sweep_confirm".into(),
            LogicalRect::new(1054.0, 672.0, 120.0, 56.0),
        );
        anchors.insert(
            "tower_result_dismiss".into(),
            LogicalRect::new(140.0, 332.0, 120.0, 56.0),
        );
        anchors.insert(
            "missions_claim_row".into(),
            LogicalRect::new(1522.0, 350.0, 200.0, 58.0),
        );
        anchors.insert(
            "missions_chest_1".into(),
            LogicalRect::new(226.0, 820.0, 80.0, 72.0),
        );
        anchors.insert(
            "missions_chest_2".into(),
            LogicalRect::new(328.0, 820.0, 80.0, 72.0),
        );
        anchors.insert(
            "missions_chest_3".into(),
            LogicalRect::new(432.0, 820.0, 80.0, 72.0),
        );
        anchors.insert(
            "missions_chest_4".into(),
            LogicalRect::new(536.0, 820.0, 80.0, 72.0),
        );
        // The fifth chest (100 points) sits one ~103 px step further right (body centroid x 679
        // on both saved mission frames); it was missing, so a chest reached only at 100 after
        // 20–80 were opened was never claimed.
        anchors.insert(
            "missions_chest_5".into(),
            LogicalRect::new(638.0, 820.0, 80.0, 72.0),
        );
        anchors.insert(
            "missions_tab_weekly".into(),
            LogicalRect::new(860.0, 135.0, 200.0, 64.0),
        );
        anchors.insert(
            "popup_outside_tap".into(),
            LogicalRect::new(900.0, 962.0, 120.0, 46.0),
        );
        anchors.insert(
            "system_error_close".into(),
            LogicalRect::new(900.0, 648.0, 120.0, 56.0),
        );
        anchors.insert(
            "title_tap_start".into(),
            LogicalRect::new(840.0, 932.0, 240.0, 56.0),
        );

        let forbidden_zones = vec![
            MmForbiddenZone {
                id: "gacha_summon".into(),
                label: "底欄・召喚（抽卡禁區，嚴禁誤觸）".into(),
                rect: LogicalRect::new(1210.0, 965.0, 175.0, 115.0),
            },
            MmForbiddenZone {
                id: "paid_shop_button".into(),
                label: "主頁・商城（付費商店禁區，嚴禁誤觸）".into(),
                rect: LogicalRect::new(1281.0, 807.0, 110.0, 110.0),
            },
            MmForbiddenZone {
                id: "diamond_topup".into(),
                label: "左上鑽石儲值加號（嚴禁誤觸）".into(),
                rect: LogicalRect::new(600.0, 110.0, 100.0, 62.0),
            },
            MmForbiddenZone {
                id: "diamond_topup_subpage".into(),
                label: "子頁右上鑽石儲值加號（嚴禁誤觸）".into(),
                rect: LogicalRect::new(1650.0, 8.0, 100.0, 62.0),
            },
            MmForbiddenZone {
                id: "paid_packs_bundle".into(),
                label: "左上精選組合禮包（付費禁區，僅免費導航可進入）".into(),
                rect: LogicalRect::new(140.0, 175.0, 135.0, 135.0),
            },
            MmForbiddenZone {
                id: "stage_buy_attempts".into(),
                label: "關卡彈窗「剩餘次數」旁的＋（購買挑戰次數，嚴禁誤觸）".into(),
                rect: LogicalRect::new(1296.0, 822.0, 80.0, 80.0),
            },
        ];

        Self {
            schema_version: ANCHOR_PROFILE_SCHEMA_VERSION,
            server_region: "global".into(),
            locale: "zh-TW".into(),
            world_id: None,
            calibrated: false,
            calibration_note:
                "已依實機 MuMu 12 (1920x1080 繁中) 逐頁截圖校準主頁/冒險/高速戰鬥/禮物/好友/公會/討伐/試煉/祈願之泉/無窮之塔/古競技場/任務錨點與 5 大禁區（2026-12-21）；建議先執行截屏疊圖複核後點「標記已標定」。"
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

    /// Fills in any missing default keys after loading an older user JSON file,
    /// and auto-migrates uncalibrated v1 placeholder profiles to calibrated v2 real-device defaults.
    pub fn merge_missing_defaults(&mut self) {
        let defaults = Self::default_global_zh_tw();
        if self.schema_version < ANCHOR_PROFILE_SCHEMA_VERSION && !self.calibrated {
            *self = defaults;
            return;
        }
        for (k, v) in defaults.anchors {
            self.anchors.entry(k).or_insert(v);
        }
        // Safety rules only ever grow: zones introduced after a user's file was written are
        // added by id (an existing zone — possibly hand-adjusted — is never overwritten).
        for zone in defaults.forbidden_zones {
            if !self.forbidden_zones.iter().any(|z| z.id == zone.id) {
                self.forbidden_zones.push(zone);
            }
        }
        if self.schema_version < ANCHOR_PROFILE_SCHEMA_VERSION {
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
    PacksShop,
    VipPrivileges,
    LoginBonusModal,
    /// Event sign-in popup (e.g. 「佳節簽到獎勵」): full-screen ivory card, big dark title over the
    /// right panel, gold 「領取」 at the bottom-right (`event_signin_claim`), top-right X.
    EventSignInModal,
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
            Self::PacksShop => "精選組合・鑽石商店",
            Self::VipPrivileges => "VIP特權・每日福利",
            Self::LoginBonusModal => "登入簽到彈窗",
            Self::EventSignInModal => "活動簽到彈窗",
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

/// One navigation tap may enter a named *entry* zone, never a purchase control. This is a
/// capability granted by the planner's code, not by configuration: a script or an anchor profile
/// cannot widen it to a purchase button. The zone itself stays in `forbidden_zones`, so every
/// other action (including a drifted sweep) is still rejected by the ordinary guard.
pub fn navigation_zone_permit(anchor_key: &str, zone_id: &str) -> bool {
    anchor_key == "lobby_packs_entry" && zone_id == "paid_packs_bundle"
}

/// Purchase controls that exist only on the VIP-privileges page. These are deliberately NOT in the
/// global `forbidden_zones`: their screen position overlaps the lobby's right-bottom utility bar
/// (禮物箱 / 好友 / 商城), so a global zone would wrongly block the normal gift-box / friends stages.
/// They are applied only while the VIP gated flow is on the VIP page.
pub fn vip_privileges_forbidden_zones() -> [MmForbiddenZone; 2] {
    [
        MmForbiddenZone {
            id: "vip_buy_diamonds".into(),
            label: "VIP特權・購買鑽石（嚴禁誤觸）".into(),
            rect: LogicalRect::new(1430.0, 210.0, 290.0, 100.0),
        },
        MmForbiddenZone {
            id: "vip_paid_gift_pack".into(),
            label: "VIP特權・750鑽優惠商品購買（嚴禁誤觸）".into(),
            rect: LogicalRect::new(1400.0, 700.0, 370.0, 180.0),
        },
    ]
}

/// True when `point` falls inside a VIP-page purchase control. Used by the VIP gated flow.
pub fn point_in_vip_purchase_zone(point: LogicalPoint) -> Option<MmForbiddenZone> {
    vip_privileges_forbidden_zones()
        .into_iter()
        .find(|z| z.contains(point))
}

pub fn mm_scene_template(
    rgba: &[u8],
    width: u32,
    height: u32,
    key: &str,
    search: LogicalRect,
) -> Option<GlyphMatch> {
    let (template, min_score) = scene_template(key)?;
    find_glyph(rgba, width, height, &template, search, min_score)
}

/// The decoded template of scene label `key` and the score a match must reach.
fn scene_template(key: &str) -> Option<(GlyphTemplate, f32)> {
    let (bytes, min_score): (&[u8], f32) = match key {
        "packs_title" => (include_bytes!("../assets/mm_scene/packs_title.png"), 0.70),
        "vip_entry" => (include_bytes!("../assets/mm_scene/vip_entry.png"), 0.70),
        "vip_title" => (include_bytes!("../assets/mm_scene/vip_title.png"), 0.70),
        "vip_daily_title" => (
            include_bytes!("../assets/mm_scene/vip_daily_title.png"),
            0.70,
        ),
        "guild_hub_title" => (
            include_bytes!("../assets/mm_scene/guild_hub_title.png"),
            0.70,
        ),
        "guild_raid_title" => (
            include_bytes!("../assets/mm_scene/guild_raid_title.png"),
            0.70,
        ),
        // The title of the 「獲得道具」 reward overlay: 1.00 on the real frame, 0.22 elsewhere.
        "reward_title" => (include_bytes!("../assets/mm_scene/reward_title.png"), 0.60),
        // 「點擊畫面關閉」 under a battle result (guild raid sweep `WIN` / 戰利品 page): 1.00 on the
        // real frame, at most 0.45 on the 130 other harvest frames (plain ZNCC, rc.65 evidence).
        "tap_to_close" => (include_bytes!("../assets/mm_scene/tap_to_close.png"), 0.70),
        // The 「可領取」 tag on an event sign-in card: 0.96-1.00 on real frames, 0.39 elsewhere.
        "signin_claimable" => (
            include_bytes!("../assets/mm_scene/signin_claimable.png"),
            0.75,
        ),
        // 0.65 elsewhere: the monthly 「簽到獎勵」 icon shares the second line of this label.
        "lobby_event_signin_label" => (
            include_bytes!("../assets/mm_scene/lobby_event_signin_label.png"),
            0.78,
        ),
        // 0.75-1.00 on real lobby frames, 0.49 elsewhere.
        "lobby_world_reward_label" => (
            include_bytes!("../assets/mm_scene/lobby_world_reward_label.png"),
            0.65,
        ),
        // 「精選組合」 under the paid-packs entry: 0.91-1.00 on the 47 lobby frames in mm_debug (three
        // layouts, 2026-12), at most 0.35 on the other 89 harvest frames.
        "lobby_packs_label" => (
            include_bytes!("../assets/mm_scene/lobby_packs_label.png"),
            0.70,
        ),
        // 「簽到獎勵」 under the monthly sign-in icon: 0.96-1.00 on those lobby frames, at most 0.62
        // elsewhere. The second line of 「活動 / 簽到獎勵」 scores 0.96-0.99 as well, so
        // `monthly_signin_label` drops matches inside that label.
        "lobby_monthly_label" => (
            include_bytes!("../assets/mm_scene/lobby_monthly_label.png"),
            0.80,
        ),
        _ => return None,
    };
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut decoded = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut decoded).ok()?;
    let bytes = &decoded[..info.buffer_size()];
    let pixels = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => bytes
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    let template = GlyphTemplate::from_rgba(&pixels, info.width, info.height)?;
    Some((template, min_score))
}

/// Whether a tap-anywhere overlay covers the screen: the 「獲得道具」 reward overlay, or a battle
/// result page captioned 「點擊畫面關閉」 (rc.65: a guild raid sweep shows `WIN` / 戰利品 after its
/// reward popup). Both only dim or replace the page behind them, so the brightness rules read them
/// as navigable screens while every tap just dismisses the overlay.
pub fn reward_overlay_shown(rgba: &[u8], width: u32, height: u32) -> bool {
    mm_scene_template(
        rgba,
        width,
        height,
        "reward_title",
        LogicalRect::new(760.0, 180.0, 400.0, 120.0),
    )
    .is_some()
        || mm_scene_template(
            rgba,
            width,
            height,
            "tap_to_close",
            LogicalRect::new(740.0, 900.0, 440.0, 150.0),
        )
        .is_some()
}

/// Where to tap to select an event sign-in card still tagged 「可領取」. The popup claims only the
/// selected card, so with several claimable days the button greys out while one is still waiting.
pub fn event_signin_claimable_card(rgba: &[u8], width: u32, height: u32) -> Option<LogicalPoint> {
    mm_scene_template(
        rgba,
        width,
        height,
        "signin_claimable",
        LogicalRect::new(600.0, 350.0, 1300.0, 110.0),
    )
    // The tag sits at the card's top right corner.
    .map(|m| LogicalPoint::new(m.center.x - 22.0, m.center.y + 50.0))
}

/// Where the lobby's left-column labels are searched. It reaches below the fourth row: in the
/// layout before rc.65 「活動 / 簽到獎勵」 is centred at y 722, so its label ends near y 760.
const LOBBY_LABEL_SEARCH: LogicalRect = LogicalRect::new(0.0, 150.0, 620.0, 620.0);

/// Half the size of the two-line 「活動 / 簽到獎勵」 label (126x74).
const EVENT_LABEL_HALF: (f32, f32) = (63.0, 37.0);

/// Lobby anchors whose icon is found by its label. Events add and remove icons in the left
/// column, so on a lobby frame the label decides where these icons are, not the profile rect.
pub const LOBBY_LABEL_ANCHORS: &[&str] = &[
    "lobby_packs_entry",
    "lobby_monthly_signin",
    "lobby_event_signin",
    "lobby_world_reward",
];

/// A lobby icon located by its label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LobbyIcon {
    /// Where to tap: the icon above the label.
    pub tap: LogicalPoint,
    /// The icon with its label. The red dot sits at its top right (rc.65: about 55 px right of
    /// and 85 px above the label centre).
    pub rect: LogicalRect,
}

impl LobbyIcon {
    /// The icon whose label is centred at `label`. Labels of one row share their centre line
    /// whether they have one line or two, and the icons stand 135 px wide above them.
    fn above_label(anchor_key: &str, label: LogicalPoint) -> Self {
        let height = if anchor_key == "lobby_event_signin" {
            145.0
        } else {
            135.0
        };
        Self {
            tap: LogicalPoint::new(label.x, label.y - 50.0),
            rect: LogicalRect::new(label.x - 62.0, label.y - 106.0, 135.0, height),
        }
    }
}

/// The 「簽到獎勵」 label of the monthly sign-in icon. `event` is the 「活動 / 簽到獎勵」 label when
/// the frame shows one: its second line reads the same, so a match inside it is not this icon.
fn monthly_signin_label(
    rgba: &[u8],
    width: u32,
    height: u32,
    event: Option<GlyphMatch>,
) -> Option<GlyphMatch> {
    let (template, min_score) = scene_template("lobby_monthly_label")?;
    find_glyph_all(
        rgba,
        width,
        height,
        &template,
        LOBBY_LABEL_SEARCH,
        min_score,
        0.0,
    )
    .into_iter()
    .find(|m| {
        !event.is_some_and(|e| {
            (m.center.x - e.center.x).abs() <= EVENT_LABEL_HALF.0
                && (m.center.y - e.center.y).abs() <= EVENT_LABEL_HALF.1
        })
    })
}

fn lobby_event_label(rgba: &[u8], width: u32, height: u32) -> Option<GlyphMatch> {
    mm_scene_template(
        rgba,
        width,
        height,
        "lobby_event_signin_label",
        LOBBY_LABEL_SEARCH,
    )
}

/// The lobby icon behind `anchor_key` (one of [`LOBBY_LABEL_ANCHORS`]), located by its label.
pub fn locate_lobby_icon_at(
    rgba: &[u8],
    width: u32,
    height: u32,
    anchor_key: &str,
) -> Option<LobbyIcon> {
    let label = match anchor_key {
        "lobby_packs_entry" => {
            mm_scene_template(rgba, width, height, "lobby_packs_label", LOBBY_LABEL_SEARCH)
        }
        "lobby_monthly_signin" => {
            monthly_signin_label(rgba, width, height, lobby_event_label(rgba, width, height))
        }
        "lobby_event_signin" => lobby_event_label(rgba, width, height),
        "lobby_world_reward" => mm_scene_template(
            rgba,
            width,
            height,
            "lobby_world_reward_label",
            LOBBY_LABEL_SEARCH,
        ),
        _ => None,
    }?;
    Some(LobbyIcon::above_label(anchor_key, label.center))
}

/// Where to tap the lobby icon behind `anchor_key`, located by its label. Events add and remove
/// icons in the left column, so a fixed rect lands on whatever took the slot that day.
pub fn locate_lobby_icon(
    rgba: &[u8],
    width: u32,
    height: u32,
    anchor_key: &str,
) -> Option<LogicalPoint> {
    locate_lobby_icon_at(rgba, width, height, anchor_key).map(|icon| icon.tap)
}

/// Every [`LOBBY_LABEL_ANCHORS`] icon whose label this frame shows.
pub fn locate_lobby_icons(rgba: &[u8], width: u32, height: u32) -> Vec<(&'static str, LobbyIcon)> {
    let event = lobby_event_label(rgba, width, height);
    let labels = [
        (
            "lobby_packs_entry",
            mm_scene_template(rgba, width, height, "lobby_packs_label", LOBBY_LABEL_SEARCH),
        ),
        (
            "lobby_monthly_signin",
            monthly_signin_label(rgba, width, height, event),
        ),
        ("lobby_event_signin", event),
        (
            "lobby_world_reward",
            mm_scene_template(
                rgba,
                width,
                height,
                "lobby_world_reward_label",
                LOBBY_LABEL_SEARCH,
            ),
        ),
    ];
    labels
        .into_iter()
        .filter_map(|(key, label)| label.map(|m| (key, LobbyIcon::above_label(key, m.center))))
        .collect()
}

/// `profile` with its [`LOBBY_LABEL_ANCHORS`] moved to the icons whose labels `located` lists.
/// With `drop_missing`, an anchor whose label is absent is removed as well, so its stale slot is
/// neither drawn nor probed for a red dot. A frame on which no label was found keeps the profile
/// as it is: that is not a lobby whose layout was read (a transition, or a synthetic frame).
fn relocate_lobby_profile<'p>(
    profile: &'p MmAnchorProfile,
    located: &[(&'static str, LobbyIcon)],
    drop_missing: bool,
) -> Cow<'p, MmAnchorProfile> {
    if located.is_empty() {
        return Cow::Borrowed(profile);
    }
    let mut moved = profile.clone();
    for key in LOBBY_LABEL_ANCHORS {
        match located.iter().find(|(k, _)| k == key) {
            Some((_, icon)) => {
                moved.anchors.insert((*key).to_owned(), icon.rect);
            }
            None if drop_missing => {
                moved.anchors.remove(*key);
            }
            None => {}
        }
    }
    Cow::Owned(moved)
}

/// `profile` with the lobby icons moved to where this frame's labels put them; icons whose label
/// the frame does not show are dropped (see [`relocate_lobby_profile`]). Use it on a lobby frame
/// only: other pages have no labels and keep the profile as it is.
pub fn relocate_lobby_anchors<'p>(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &'p MmAnchorProfile,
) -> Cow<'p, MmAnchorProfile> {
    relocate_lobby_profile(profile, &locate_lobby_icons(rgba, width, height), true)
}

/// The rect of anchor `key` on this frame: for a [`LOBBY_LABEL_ANCHORS`] icon, where its label
/// puts it (`None` when the frame shows other lobby labels but not this one); otherwise, and on a
/// frame without lobby labels, the profile rect.
pub fn anchor_rect_on_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &MmAnchorProfile,
    key: &str,
) -> Option<LogicalRect> {
    if !LOBBY_LABEL_ANCHORS.contains(&key) {
        return profile.anchors.get(key).copied();
    }
    relocate_lobby_anchors(rgba, width, height, profile)
        .anchors
        .get(key)
        .copied()
}

/// One red-dot candidate found by [`scan_for_red_dot_candidates`]: the badge's centroid plus the
/// anchor key it falls on (`None` when it sits on no known catalog anchor — an unknown entry).
#[derive(Debug, Clone, PartialEq)]
pub struct RedDotCandidate {
    pub point: LogicalPoint,
    /// `Some(key)` when the badge sits on a catalog anchor rect, `None` for an unknown entry.
    pub anchor_key: Option<&'static str>,
}

/// Anchor keys whose red dot belongs to a dedicated harvest stage. The explorer must not enter
/// them (the stage that owns the entry handles it), and `lobby_packs_entry` is additionally the
/// paid shop entrance the VIP flow uses — never a free navigation target.
pub const RED_DOT_EXPLORE_SKIP_KEYS: &[&str] = &[
    "lobby_gift_box",
    "lobby_friends",
    "lobby_missions",
    "lobby_monthly_signin",
    "lobby_event_signin",
    "lobby_world_reward",
    "lobby_packs_entry",
    "nav_adventure",
];

/// Where red-dot entries may appear. The lobby's left column (the grid the events rearrange) and
/// the top-right utility column; hubs are entered through the bottom bar, whose own badges are
/// covered by dedicated stages or scanned per page later.
const RED_DOT_SCAN_AREAS: &[LogicalRect] = &[
    // Lobby left icon column. Badges sit at the icons' top right (fourth row: y 637), above the
    // labels `LOBBY_LABEL_SEARCH` reaches down to.
    LogicalRect::new(0.0, 150.0, 620.0, 570.0),
    // Lobby top-right utility column (任務 / 好友 / 禮物箱 live here when not in the left grid).
    LogicalRect::new(1350.0, 700.0, 570.0, 220.0),
];

/// Scans the known red-dot areas of one normalized `1920x1080` frame and returns one candidate
/// per detected badge, clustered so a badge that straddles probe tiles is reported once. Each
/// candidate says whether it sits on a catalog anchor (`anchor_key`) or is an unknown entry
/// (`None`). Read-only: it decides nothing and taps nothing.
pub fn scan_for_red_dot_candidates(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &MmAnchorProfile,
) -> Vec<RedDotCandidate> {
    let expected_len = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() < expected_len {
        return Vec::new();
    }
    // Classify against the icons where this frame's labels put them. An icon whose label is not
    // found keeps its profile slot here: a badge there stays a known (skipped) entry rather than
    // an unknown one to explore.
    let profile = relocate_lobby_profile(profile, &locate_lobby_icons(rgba, width, height), false);
    // Tiles overlap by half: a badge (about 20px) that straddles a tile edge is still wholly
    // inside some tile, so its red-pixel ratio is not split below the detector's floor.
    let tile = 90.0f32;
    let step = tile / 2.0;
    let mut hits: Vec<RedDotCandidate> = Vec::new();
    for area in RED_DOT_SCAN_AREAS {
        let mut y = area.y;
        while y + tile <= area.y + area.height {
            let mut x = area.x;
            while x + tile <= area.x + area.width {
                let rect = LogicalRect::new(x, y, tile, tile);
                let dot = detect_red_dot_in_rect(rgba, width, height, rect);
                if dot.present {
                    let (cx, cy) = (
                        dot.peak_x.unwrap_or(x + tile / 2.0),
                        dot.peak_y.unwrap_or(y + tile / 2.0),
                    );
                    // Only the lobby's own anchors: the catalog also holds every other page's
                    // controls, and the first of those covering the spot (the shop's diamond tab
                    // spans the fourth row) would name a lobby icon after a button not on screen.
                    let anchor_key = ANCHOR_CATALOG
                        .iter()
                        .filter(|meta| anchor_visible_on_screen(meta.key, MmScreenState::Lobby))
                        .find_map(|meta| {
                            profile
                                .anchors
                                .get(meta.key)
                                .filter(|r| r.contains(LogicalPoint::new(cx, cy)))
                                .map(|_| meta.key)
                        });
                    hits.push(RedDotCandidate {
                        point: LogicalPoint::new(cx, cy),
                        anchor_key,
                    });
                }
                x += step;
            }
            y += step;
        }
    }
    // Cluster: tiles that saw the same badge (their centroids within one tile) report it once.
    let mut clustered: Vec<RedDotCandidate> = Vec::new();
    for hit in hits {
        let near = clustered.iter().position(|seen| {
            let dx = seen.point.x - hit.point.x;
            let dy = seen.point.y - hit.point.y;
            dx * dx + dy * dy < tile * tile
        });
        match near {
            Some(i) => {
                // Keep the candidate whose anchor classification is known (an overlapping probe
                // tile may have caught the badge centre, another only its edge).
                if clustered[i].anchor_key.is_none() && hit.anchor_key.is_some() {
                    clustered[i] = hit;
                }
            }
            None => clustered.push(hit),
        }
    }
    clustered
}

/// The two pages of the guild raid flow, identified by their title labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildPage {
    /// 公會資訊 (the raid card lives here).
    Hub,
    /// 公會討伐戰 (boss page with 掃蕩 / 挑戰).
    Raid,
}

/// Which guild page a frame shows. `None` for loading pages, dialogs and anything else.
pub fn guild_page(rgba: &[u8], width: u32, height: u32) -> Option<GuildPage> {
    let title = |key: &str, window: LogicalRect| {
        mm_scene_template(rgba, width, height, key, window).is_some()
    };
    if title(
        "guild_raid_title",
        LogicalRect::new(115.0, 0.0, 265.0, 75.0),
    ) {
        Some(GuildPage::Raid)
    } else if title("guild_hub_title", LogicalRect::new(250.0, 0.0, 230.0, 75.0)) {
        Some(GuildPage::Hub)
    } else {
        None
    }
}

/// Whether the raid 掃蕩 button centred on `center` is lit. A spent (or never-challenged) button
/// keeps the same label, so the label template matches it just as well (0.948 vs 0.951 measured);
/// only its brightness differs (mean luma 88 greyed vs 155 lit).
pub fn raid_sweep_button_lit(rgba: &[u8], width: u32, height: u32, center: LogicalPoint) -> bool {
    let rect = LogicalRect::new(center.x - 110.0, center.y - 33.0, 220.0, 66.0);
    sample_region_color_stats(rgba, width, height, rect).mean_luma >= 120.0
}

/// Whether the mission activity chest at `chest` (its anchor rect) can be claimed now.
///
/// A reached, unopened chest carries an orange-red badge at its top-right corner (measured
/// RGB ≈ (235,64,26), ~490 px at 1080p, centred at `chest.x + 71, chest.y + 14`). A chest that
/// is not reached yet (grey bar, closed lid) or already opened (lid open) has no badge, and the
/// pink chest body (≈ (229,160,118)) fails the colour test, so tapping only badged chests stops
/// the 「確認獎勵」 popups that a blind tap on every chest opened (rc.65 item 8).
pub fn mission_chest_claimable(rgba: &[u8], width: u32, height: u32, chest: LogicalRect) -> bool {
    let (fw, fh) = (width as usize, height as usize);
    if fw == 0 || fh == 0 || rgba.len() < fw * fh * 4 {
        return false;
    }
    let sx = width as f32 / LOGICAL_WIDTH;
    let sy = height as f32 / LOGICAL_HEIGHT;
    let window = LogicalRect::new(chest.x + 40.0, chest.y - 15.0, 62.0, 65.0);
    let x0 = ((window.x * sx).max(0.0) as usize).min(fw);
    let y0 = ((window.y * sy).max(0.0) as usize).min(fh);
    let x1 = (((window.x + window.width) * sx).ceil().max(0.0) as usize).min(fw);
    let y1 = (((window.y + window.height) * sy).ceil().max(0.0) as usize).min(fh);
    let mut badge = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * fw + x) * 4;
            let (r, g, b) = (rgba[i], rgba[i + 1], rgba[i + 2]);
            if r >= 220 && (40..=140).contains(&g) && b <= 90 && r - g >= 110 {
                badge += 1;
            }
        }
    }
    // A quarter of the measured badge footprint, scaled with the frame area.
    badge as f32 >= 120.0 * sx * sy
}

/// Zone permits that hold only while the frame proves which page is showing. The raid 掃蕩 button
/// sits at the screen position of the lobby's shop icon (`paid_shop_button`); on the verified raid
/// page that position is the sweep button, anywhere else it stays forbidden.
pub fn scene_zone_permit(anchor_key: &str, zone_id: &str, page: Option<GuildPage>) -> bool {
    anchor_key == "guild_raid_sweep"
        && zone_id == "paid_shop_button"
        && page == Some(GuildPage::Raid)
}

/// Page identity needed by the free VIP daily-gift action. The shop tab's badge only leads to
/// the VIP entry, never to the chest itself; the chest needs the page title and its own badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VipDailyGiftVisualState {
    pub packs_title: bool,
    pub vip_entry: bool,
    pub vip_title: bool,
    pub daily_title: bool,
}

impl VipDailyGiftVisualState {
    pub fn screen(self) -> MmScreenState {
        if self.packs_title && self.vip_entry {
            MmScreenState::PacksShop
        } else if self.vip_title && self.daily_title {
            MmScreenState::VipPrivileges
        } else {
            MmScreenState::Unknown
        }
    }
}

pub fn vip_daily_gift_visual_state(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> VipDailyGiftVisualState {
    let packs_title = mm_scene_template(
        rgba,
        width,
        height,
        "packs_title",
        LogicalRect::new(40.0, 0.0, 420.0, 85.0),
    )
    .is_some();
    let vip_entry = mm_scene_template(
        rgba,
        width,
        height,
        "vip_entry",
        LogicalRect::new(680.0, 565.0, 340.0, 215.0),
    )
    .is_some();
    let vip_title = mm_scene_template(
        rgba,
        width,
        height,
        "vip_title",
        LogicalRect::new(740.0, 10.0, 480.0, 100.0),
    )
    .is_some();
    let daily_title = mm_scene_template(
        rgba,
        width,
        height,
        "vip_daily_title",
        LogicalRect::new(1400.0, 300.0, 350.0, 100.0),
    )
    .is_some();
    VipDailyGiftVisualState {
        packs_title,
        vip_entry,
        vip_title,
        daily_title,
    }
}

/// Full read-only visual diagnostic report for one `1920x1080` MementoMori frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmFrameDiagnostic {
    pub screen_state: MmScreenState,
    pub packs_title_matched: bool,
    pub vip_entry_matched: bool,
    pub vip_title_matched: bool,
    pub vip_daily_title_matched: bool,
    pub screen_label_zh_tw: String,
    pub bottom_nav_visible: bool,
    pub modal_backdrop_dark: bool,
    pub calibrated: bool,
    pub active_red_dot_keys: Vec<String>,
    pub anchor_probes: Vec<MmAnchorProbeReport>,
    pub overlays: Vec<RoiOverlayBox>,
}

/// Whether the catalog anchor `key` is worth drawing on `screen`. The catalog holds the controls
/// of every page at once; a preview that draws all of them over one frame is unreadable and
/// reports red dots for buttons that are not there.
///
/// Display only, and only the recognised screen: the runner keeps the full report. In particular
/// `lobby_vip_free` is excluded because no harvest step uses it and its rect overlaps
/// `lobby_monthly_signin`; that is a display gap to revisit when VIP free packs are automated.
pub fn anchor_visible_on_screen(key: &str, screen: MmScreenState) -> bool {
    use MmScreenState as S;
    let nav = key.starts_with("nav_");
    match screen {
        S::Lobby => {
            nav || matches!(
                key,
                "lobby_missions"
                    | "lobby_gift_box"
                    | "lobby_friends"
                    | "lobby_monthly_signin"
                    | "lobby_event_signin"
                    | "lobby_world_reward"
                    | "lobby_packs_entry"
            )
        }
        S::Adventure => {
            nav || matches!(
                key,
                "adventure_idle_bag"
                    | "adventure_idle_chest"
                    | "adventure_claim_idle"
                    | "adventure_fast_battle_open"
                    | "stage_node_next"
                    | "stage_sweep"
            )
        }
        S::TrialsHub => nav || key.starts_with("trials_"),
        S::PacksShop => {
            nav || matches!(key, "packs_diamond_tab" | "vip_daily_entry" | "back_button")
        }
        S::VipPrivileges => matches!(
            key,
            "vip_daily_gift_chest" | "vip_daily_gift_badge" | "vip_daily_close"
        ),
        S::GuildHub => nav || matches!(key, "guild_checkin" | "guild_raid_entry"),
        S::GuildRaid => {
            nav || matches!(
                key,
                "guild_raid_sweep"
                    | "guild_raid_sweep_confirm"
                    | "guild_raid_next_boss"
                    | "guild_raid_price_roi"
                    | "back_button"
            )
        }
        S::FountainOfPrayers => {
            nav || matches!(
                key,
                "fountain_claim_all"
                    | "fountain_auto_expedition"
                    | "fountain_auto_dispatch"
                    | "back_button"
            )
        }
        S::TowerOfInfinity => nav || key.starts_with("tower_") || key == "back_button",
        S::BattleLeague => nav || key.starts_with("arena_") || key == "back_button",
        S::FriendsModal => matches!(key, "friends_send_receive_all" | "modal_close"),
        S::GiftBoxModal => matches!(key, "gift_claim_all" | "modal_close"),
        S::MissionsModal => key.starts_with("missions_") || key == "modal_close",
        S::LoginBonusModal => matches!(key, "login_bonus_claim" | "login_bonus_cancel"),
        S::EventSignInModal => matches!(key, "event_signin_claim" | "modal_close"),
        S::RewardOrNoticePopup => matches!(
            key,
            "reward_dismiss_tap" | "popup_outside_tap" | "modal_close" | "modal_confirm"
        ),
        S::NetworkRetryDialog => matches!(key, "system_error_close" | "modal_confirm"),
        S::Unknown => nav || matches!(key, "back_button" | "modal_close" | "title_tap_start"),
    }
}

/// Whether the forbidden zone `id` guards something that is on `screen`. Display only: the runner
/// refuses taps inside every zone on every screen.
fn zone_visible_on_screen(id: &str, screen: MmScreenState) -> bool {
    match id {
        "paid_shop_button" | "diamond_topup" | "paid_packs_bundle" => {
            screen == MmScreenState::Lobby
        }
        "diamond_topup_subpage" => screen != MmScreenState::Lobby,
        "vip_buy_diamonds" | "vip_paid_gift_pack" => screen == MmScreenState::VipPrivileges,
        "stage_buy_attempts" => screen == MmScreenState::Adventure,
        _ => true,
    }
}

impl MmFrameDiagnostic {
    /// Narrows a full diagnostic to the current screen, for display only. The runner keeps using
    /// the full report.
    pub fn retain_current_screen(&mut self, profile: &MmAnchorProfile) {
        let screen = self.screen_state;
        let keep: Vec<bool> = self
            .anchor_probes
            .iter()
            .map(|p| anchor_visible_on_screen(&p.key, screen))
            .collect();
        // `overlays` lists one box per anchor probe, in order, followed by the forbidden zones.
        let zones = self.overlays.split_off(keep.len().min(self.overlays.len()));
        let mut flags = keep.iter();
        self.overlays
            .retain(|_| flags.next().copied().unwrap_or(false));
        let mut flags = keep.iter();
        self.anchor_probes
            .retain(|_| flags.next().copied().unwrap_or(false));
        self.active_red_dot_keys
            .retain(|k| anchor_visible_on_screen(k, screen));
        // The forbidden zones guard the hub pages; over a popup they would only point at whatever
        // the popup is covering.
        if self.bottom_nav_visible && !self.modal_backdrop_dark
            || self.screen_state == MmScreenState::VipPrivileges
        {
            self.overlays.extend(
                zones
                    .into_iter()
                    .zip(&profile.forbidden_zones)
                    .filter(|(_, zone)| zone_visible_on_screen(&zone.id, screen))
                    .map(|(overlay, _)| overlay),
            );
        }
    }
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
            // The top-right icon of this sheet is the 「？」help button (it opens the 指南 page);
            // the way out is the stone 「關閉」 at the bottom centre.
            anchor_key: "dialog_close",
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
            from: MmScreenState::LoginBonusModal,
            to: MmScreenState::Lobby,
            anchor_key: "login_bonus_cancel",
            label_zh_tw: "關閉登入簽到彈窗",
        },
        MmNavStep {
            from: MmScreenState::EventSignInModal,
            to: MmScreenState::Lobby,
            anchor_key: "modal_close",
            label_zh_tw: "關閉活動簽到彈窗",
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

/// Computes the fraction of warm-glowing pixels (`R > B + 15 && luma > 70`) in `rect`,
/// which cleanly isolates the active highlighted bottom-navigation tab in MementoMori.
fn nav_slot_warm_glow_ratio(rgba: &[u8], width: u32, height: u32, rect: LogicalRect) -> f32 {
    if width == 0 || height == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return 0.0;
    }
    let sx = width as f64 / LOGICAL_WIDTH as f64;
    let sy = height as f64 / LOGICAL_HEIGHT as f64;
    let x0 = ((rect.x as f64) * sx).floor().clamp(0.0, width as f64) as u32;
    let y0 = ((rect.y as f64) * sy).floor().clamp(0.0, height as f64) as u32;
    let x1 = (((rect.x + rect.width) as f64) * sx)
        .ceil()
        .clamp(0.0, width as f64) as u32;
    let y1 = (((rect.y + rect.height) as f64) * sy)
        .ceil()
        .clamp(0.0, height as f64) as u32;
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let mut total = 0u32;
    let mut warm = 0u32;
    for y in y0..y1 {
        let row = (y as usize) * (width as usize) * 4;
        for x in x0..x1 {
            let idx = row + (x as usize) * 4;
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let luma = 0.299 * (r as f32) + 0.587 * (g as f32) + 0.114 * (b as f32);
            total += 1;
            if r > b.saturating_add(15) && luma > 70.0 {
                warm += 1;
            }
        }
    }
    if total == 0 {
        0.0
    } else {
        warm as f32 / total as f32
    }
}

/// Returns `true` when the login-bonus `領取` button displays its active warm-gold fill
/// (`mean_saturation >= 0.22` and `warm_glow_ratio >= 0.45`), distinguishing an unclaimed
/// daily check-in reward from a greyed-out/disabled button.
pub fn is_login_bonus_claim_active(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> bool {
    let stats = sample_region_color_stats(rgba, width, height, rect);
    let warm = nav_slot_warm_glow_ratio(rgba, width, height, rect);
    stats.pixel_count > 0
        && stats.mean_saturation >= 0.22
        && warm >= 0.45
        && (85.0..=220.0).contains(&stats.mean_luma)
}

/// Stricter sibling of [`is_login_bonus_claim_active`] for the gold 「全部領取」 button of the gift
/// box: `true` only while the button shows its bright gold fill (a claimable gift). A greyed
/// button — nothing left to claim — is a dim brown. Measured on real frames with the rect placed
/// by template matching and jittered ±10px: claimable sat 0.30–0.38 / warm 0.73–0.78 / luma 144–168;
/// greyed sat 0.29–0.37 / warm 0.21–0.44 / luma 77–94. The thresholds sit mid-gap on warm and luma
/// (the loose probe's 85 luma floor was only a few units above the greyed button).
pub fn is_gold_button_active(rgba: &[u8], width: u32, height: u32, rect: LogicalRect) -> bool {
    let stats = sample_region_color_stats(rgba, width, height, rect);
    let warm = nav_slot_warm_glow_ratio(rgba, width, height, rect);
    stats.pixel_count > 0
        && stats.mean_saturation >= 0.22
        && warm >= 0.60
        && (115.0..=220.0).contains(&stats.mean_luma)
}

/// Title band of the event sign-in popup: the big dark heading (`佳節簽到獎勵` etc.) sits over the
/// right-hand panel around x 1101-1444, y 113-167 on a 1920x1080 frame.
const EVENT_SIGNIN_TITLE_BAND: LogicalRect = LogicalRect {
    x: 1080.0,
    y: 100.0,
    width: 400.0,
    height: 80.0,
};

/// `true` when the ivory card shown is an event sign-in popup (e.g. 「佳節簽到獎勵」) rather than
/// the missions / gift-box / formation sheets, told apart by the large dark title in the band
/// above the right-hand panel. Measured on real frames: event sign-in mean luma 200 / std 72;
/// missions 232 / 25, gift box 248 / 16, formation 250 / 14. The monthly login bonus (mean 173-182,
/// std 48-55) also matches here but is classified before this check by its bottom-centre buttons.
fn is_event_signin_popup(rgba: &[u8], width: u32, height: u32) -> bool {
    let title = sample_region_color_stats(rgba, width, height, EVENT_SIGNIN_TITLE_BAND);
    title.mean_luma <= 215.0 && title.luma_std >= 50.0
}

/// Performs read-only visual inspection on a canonical `1920x1080` (or proportional 16:9) RGBA frame:
/// detects bottom navigation bar presence, modal dimming, warm-glow active hub & sub-screen state,
/// red notification badges across all anchors, and produces colored debug overlays.
///
/// The lobby icons the events move ([`LOBBY_LABEL_ANCHORS`]) are probed at their profile slots;
/// use [`inspect_mm_frame_with_lobby_labels`] where those icons are read or shown.
pub fn inspect_mm_frame(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &MmAnchorProfile,
) -> MmFrameDiagnostic {
    inspect_mm_frame_impl(rgba, width, height, profile, false)
}

/// [`inspect_mm_frame`] that, on a lobby frame, probes and draws the lobby icons the events move
/// where their labels are ([`relocate_lobby_anchors`]); an icon the lobby does not show today
/// gets no box and no red dot. It costs five label searches per lobby frame, so it belongs where
/// those icons matter (overlay previews, the packs-entry badge), not in every settle loop.
pub fn inspect_mm_frame_with_lobby_labels(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &MmAnchorProfile,
) -> MmFrameDiagnostic {
    inspect_mm_frame_impl(rgba, width, height, profile, true)
}

fn inspect_mm_frame_impl(
    rgba: &[u8],
    width: u32,
    height: u32,
    profile: &MmAnchorProfile,
    read_lobby_labels: bool,
) -> MmFrameDiagnostic {
    // Check bottom navigation strip (x 80..1840, y 975..1075) texture & visibility
    let nav_strip = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(80.0, 975.0, 1760.0, 100.0),
    );
    // Outer left/right/bottom margins (dimmed on center dialogs & full-screen ivory modals)
    let left_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(0.0, 200.0, 48.0, 620.0),
    );
    let right_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(1872.0, 200.0, 48.0, 620.0),
    );
    let bottom_margin = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(200.0, 1045.0, 1520.0, 35.0),
    );
    let center_panel = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(560.0, 220.0, 800.0, 600.0),
    );
    let modal_top_header = sample_region_color_stats(
        rgba,
        width,
        height,
        LogicalRect::new(720.0, 45.0, 480.0, 60.0),
    );

    // Real MuMu 12 dark-ink bottom nav strip averages luma ~65..74 with std ~55;
    // full-screen ivory modals cover y=975..1075 with bright parchment (luma ~165),
    // and dimmed center popups darken the bottom nav below luma ~45.
    let full_ivory_modal = nav_strip.mean_luma >= 115.0
        && modal_top_header.mean_luma >= 205.0
        && (left_margin.mean_luma <= 135.0
            || (left_margin.mean_luma <= 155.0 && bottom_margin.mean_luma <= 70.0));
    let center_dimmed_modal = center_panel.mean_luma > left_margin.mean_luma + 45.0
        && ((left_margin.dark_ratio >= 0.55 && right_margin.dark_ratio >= 0.55)
            || (nav_strip.mean_luma < 48.0 && left_margin.mean_luma < 95.0));

    let reward_overlay = reward_overlay_shown(rgba, width, height);

    let modal_backdrop_dark = full_ivory_modal || center_dimmed_modal || reward_overlay;
    let bottom_nav_visible = !modal_backdrop_dark
        && nav_strip.pixel_count > 0
        && nav_strip.luma_std >= 14.0
        && (22.0..115.0).contains(&nav_strip.mean_luma);

    let vip_state = vip_daily_gift_visual_state(rgba, width, height);
    let screen_state = match vip_state.screen() {
        _ if reward_overlay => MmScreenState::RewardOrNoticePopup,
        vip @ (MmScreenState::PacksShop | MmScreenState::VipPrivileges) => vip,
        _ if full_ivory_modal => {
            // bottom-center buttons (`取消` left, gold `領取` right) separated by a bright ivory gap.
            let cancel_rect = profile
                .anchors
                .get("login_bonus_cancel")
                .copied()
                .unwrap_or_else(|| LogicalRect::new(678.0, 922.0, 260.0, 76.0));
            let claim_rect = profile
                .anchors
                .get("login_bonus_claim")
                .copied()
                .unwrap_or_else(|| LogicalRect::new(992.0, 922.0, 260.0, 76.0));
            let above_btns = sample_region_color_stats(
                rgba,
                width,
                height,
                LogicalRect::new(680.0, 895.0, 570.0, 22.0),
            );
            let between_btns = sample_region_color_stats(
                rgba,
                width,
                height,
                LogicalRect::new(944.0, 926.0, 40.0, 70.0),
            );
            let cancel_btn = sample_region_color_stats(rgba, width, height, cancel_rect);
            let claim_btn = sample_region_color_stats(rgba, width, height, claim_rect);
            let claim_gold = is_login_bonus_claim_active(rgba, width, height, claim_rect);
            let has_ivory_btn_frame =
                above_btns.mean_luma >= 220.0 && between_btns.mean_luma >= 215.0;
            let is_login_bonus = has_ivory_btn_frame
                && ((claim_gold && cancel_btn.mean_luma <= between_btns.mean_luma - 20.0)
                    || (cancel_btn.mean_luma <= between_btns.mean_luma - 25.0
                        && claim_btn.mean_luma <= between_btns.mean_luma - 25.0
                        && cancel_btn.mean_luma <= 215.0
                        && claim_btn.mean_luma <= 215.0));

            if is_login_bonus {
                MmScreenState::LoginBonusModal
            } else if is_event_signin_popup(rgba, width, height) {
                MmScreenState::EventSignInModal
            } else {
                // Distinguish Missions (left watercolor art panel x=140..660 has richer color & lower luma
                // than Gift Box's uniform bright list rows) vs Gift Box.
                let left_art = sample_region_color_stats(
                    rgba,
                    width,
                    height,
                    LogicalRect::new(140.0, 240.0, 500.0, 520.0),
                );
                let close_x_area = sample_region_color_stats(
                    rgba,
                    width,
                    height,
                    LogicalRect::new(1765.0, 52.0, 70.0, 70.0),
                );
                if left_art.mean_saturation >= 0.16 && close_x_area.mean_luma >= 210.0 {
                    MmScreenState::MissionsModal
                } else {
                    MmScreenState::GiftBoxModal
                }
            }
        }
        _ if center_dimmed_modal => MmScreenState::RewardOrNoticePopup,
        _ if bottom_nav_visible => {
            // Calibrated warm-glow detection on the 4 main hub bottom-nav slots.
            // On real MuMu 12 frames: active Lobby=0.31, Adventure=0.44, Trials=0.58, Guild=0.34;
            // inactive slots stay <=0.07 (Lobby/Adv/Guild) or <=0.21 (Trials).
            let lobby_glow = profile
                .anchors
                .get("nav_lobby")
                .map(|r| nav_slot_warm_glow_ratio(rgba, width, height, *r))
                .unwrap_or(0.0);
            let adv_glow = profile
                .anchors
                .get("nav_adventure")
                .map(|r| nav_slot_warm_glow_ratio(rgba, width, height, *r))
                .unwrap_or(0.0);
            let trials_glow = profile
                .anchors
                .get("nav_trials")
                .map(|r| nav_slot_warm_glow_ratio(rgba, width, height, *r))
                .unwrap_or(0.0);
            let guild_glow = profile
                .anchors
                .get("nav_guild")
                .map(|r| nav_slot_warm_glow_ratio(rgba, width, height, *r))
                .unwrap_or(0.0);

            // Excess glow above each slot's calibrated resting baseline
            let candidates = [
                (lobby_glow - 0.14, MmScreenState::Lobby),
                (adv_glow - 0.18, MmScreenState::Adventure),
                (trials_glow - 0.30, MmScreenState::TrialsHub),
                (guild_glow - 0.14, MmScreenState::GuildHub),
            ];
            let best = candidates
                .iter()
                .copied()
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or((-1.0, MmScreenState::Lobby));

            if best.0 > 0.04 {
                best.1
            } else {
                // Sub-screens with bottom nav visible (Friends / Guild Raid / Fountain of Prayers)
                let left_half = sample_region_color_stats(
                    rgba,
                    width,
                    height,
                    LogicalRect::new(40.0, 220.0, 560.0, 580.0),
                );
                // A page that has not rendered yet is blank cream under the title bar: centre panel
                // luma >= 240 with almost no variation (measured 253 / std 3.2). Real sub-screens such
                // as the friends list sit at luma 191-194 / std 32-38. It is a transition, not a page.
                let blank_loading_page =
                    center_panel.mean_luma >= 240.0 && center_panel.luma_std < 8.0;
                if blank_loading_page {
                    MmScreenState::Unknown
                } else if left_margin.mean_luma >= 225.0 && right_margin.mean_luma >= 225.0 {
                    MmScreenState::FriendsModal
                } else if left_half.mean_b >= left_half.mean_r - 2.0 && left_half.mean_luma >= 145.0
                {
                    MmScreenState::FountainOfPrayers
                } else {
                    MmScreenState::GuildRaid
                }
            }
        }
        _ => MmScreenState::Unknown,
    };

    // On the lobby, the icons the events move around are probed and drawn where their labels are.
    let profile = if read_lobby_labels && screen_state == MmScreenState::Lobby {
        relocate_lobby_anchors(rgba, width, height, profile)
    } else {
        Cow::Borrowed(profile)
    };
    let profile = profile.as_ref();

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
        packs_title_matched: vip_state.packs_title,
        vip_entry_matched: vip_state.vip_entry,
        vip_title_matched: vip_state.vip_title,
        vip_daily_title_matched: vip_state.daily_title,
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

    fn paste_fixture(frame: &mut [u8], png: &[u8], x: u32, y: u32) {
        let (crop, w, h) = decode_fixture(png);
        for row in 0..h {
            let src = (row * w * 4) as usize;
            let dst = (((y + row) * 1920 + x) * 4) as usize;
            frame[dst..dst + (w * 4) as usize].copy_from_slice(&crop[src..src + (w * 4) as usize]);
        }
    }

    fn guild_frame(pieces: &[(&[u8], u32, u32)]) -> Vec<u8> {
        let mut frame = [120u8, 110, 100, 255].repeat(1920 * 1080);
        for (png, x, y) in pieces {
            paste_fixture(&mut frame, png, *x, *y);
        }
        frame
    }

    #[test]
    fn guild_pages_are_identified_by_their_titles() {
        let hub = guild_frame(&[(
            include_bytes!("../assets/mm_scene/guild_hub_title.png"),
            265,
            10,
        )]);
        let raid = guild_frame(&[(
            include_bytes!("../assets/mm_scene/guild_raid_title.png"),
            132,
            12,
        )]);
        let blank = guild_frame(&[]);
        assert_eq!(guild_page(&hub, 1920, 1080), Some(GuildPage::Hub));
        assert_eq!(guild_page(&raid, 1920, 1080), Some(GuildPage::Raid));
        assert_eq!(guild_page(&blank, 1920, 1080), None);
    }

    #[test]
    fn the_raid_battle_result_page_reads_as_a_reward_overlay() {
        // rc.65: the `WIN` / 戰利品 page after a raid sweep (bottom caption 「點擊畫面關閉」, cropped
        // from the real frame at (700,860)) was not recognised, so the next sweep's page wait timed
        // out. It must read as an overlay the runner closes; the bare raid page must not.
        let result = guild_frame(&[
            (
                include_bytes!("../assets/mm_scene/guild_raid_title.png"),
                132,
                12,
            ),
            (
                include_bytes!("../tests/fixtures/guild_raid/battle_result_caption.png"),
                700,
                860,
            ),
        ]);
        assert!(reward_overlay_shown(&result, 1920, 1080));
        let raid = guild_frame(&[
            (
                include_bytes!("../assets/mm_scene/guild_raid_title.png"),
                132,
                12,
            ),
            (
                include_bytes!("../tests/fixtures/guild_raid/sweep_lit.png"),
                1258,
                856,
            ),
        ]);
        assert!(!reward_overlay_shown(&raid, 1920, 1080));
        assert!(!reward_overlay_shown(&guild_frame(&[]), 1920, 1080));
    }

    #[test]
    fn only_badged_mission_chests_are_claimable() {
        // A real mission frame's chest row (cropped at (180,780)): 20/40/60 reached with their
        // claim badge, 80 and 100 not reached yet.
        let profile = MmAnchorProfile::default_global_zh_tw();
        let frame = guild_frame(&[(
            include_bytes!("../tests/fixtures/missions/chest_row_three_claimable.png"),
            180,
            780,
        )]);
        let mut chests: Vec<LogicalRect> = profile
            .anchors
            .iter()
            .filter(|(k, _)| k.starts_with("missions_chest_"))
            .map(|(_, r)| *r)
            .collect();
        chests.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(chests.len(), 5);
        let claimable: Vec<bool> = chests
            .iter()
            .map(|r| mission_chest_claimable(&frame, 1920, 1080, *r))
            .collect();
        assert_eq!(claimable, [true, true, true, false, false]);
        // The bare backdrop has no badge anywhere.
        assert!(!chests
            .iter()
            .any(|r| mission_chest_claimable(&guild_frame(&[]), 1920, 1080, *r)));
    }

    #[test]
    fn a_greyed_raid_sweep_button_is_not_lit() {
        let lit = guild_frame(&[(
            include_bytes!("../tests/fixtures/guild_raid/sweep_lit.png"),
            1258,
            856,
        )]);
        let spent = guild_frame(&[(
            include_bytes!("../tests/fixtures/guild_raid/sweep_spent.png"),
            1258,
            856,
        )]);
        let center = LogicalPoint::new(1389.0, 895.0);
        assert!(raid_sweep_button_lit(&lit, 1920, 1080, center));
        assert!(!raid_sweep_button_lit(&spent, 1920, 1080, center));
    }

    #[test]
    fn the_shop_zone_is_permitted_only_to_the_sweep_on_the_verified_raid_page() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let sweep = LogicalPoint::new(1388.0, 897.0);
        let zone = profile
            .point_in_forbidden_zone(sweep)
            .expect("the raid sweep label sits inside the lobby shop zone");
        assert_eq!(zone.id, "paid_shop_button");
        let raid = Some(GuildPage::Raid);
        assert!(scene_zone_permit("guild_raid_sweep", &zone.id, raid));
        assert!(!scene_zone_permit(
            "guild_raid_sweep",
            &zone.id,
            Some(GuildPage::Hub)
        ));
        assert!(!scene_zone_permit("guild_raid_sweep", &zone.id, None));
        assert!(!scene_zone_permit("lobby_gift_box", &zone.id, raid));
        assert!(!scene_zone_permit(
            "guild_raid_sweep",
            "diamond_topup",
            raid
        ));
    }

    fn decode_fixture(bytes: &[u8]) -> (Vec<u8>, u32, u32) {
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().expect("fixture PNG header");
        let mut decoded = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut decoded).expect("fixture PNG pixels");
        let bytes = &decoded[..info.buffer_size()];
        let pixels = match info.color_type {
            png::ColorType::Rgba => bytes.to_vec(),
            png::ColorType::Rgb => bytes
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            _ => panic!("unsupported fixture color type"),
        };
        (pixels, info.width, info.height)
    }

    #[test]
    fn a_claimable_signin_card_is_found_by_its_tag() {
        let flat = guild_frame(&[]);
        assert_eq!(event_signin_claimable_card(&flat, 1920, 1080), None);
        let tagged = guild_frame(&[(
            include_bytes!("../assets/mm_scene/signin_claimable.png"),
            1049,
            383,
        )]);
        let card = event_signin_claimable_card(&tagged, 1920, 1080).expect("tagged card");
        assert!(
            (card.x - 1066.0).abs() <= 2.0 && (card.y - 446.0).abs() <= 2.0,
            "{card:?}"
        );
    }

    #[test]
    fn lobby_icons_are_located_by_label_not_by_slot() {
        // The same slot holds 「世界獎勵」 on one day and 「活動簽到獎勵」 during an event.
        for (label, x, y, key, other, tap) in [
            (
                include_bytes!("../assets/mm_scene/lobby_event_signin_label.png") as &[u8],
                336,
                244,
                "lobby_event_signin",
                "lobby_world_reward",
                (399.0, 231.0),
            ),
            (
                include_bytes!("../assets/mm_scene/lobby_world_reward_label.png") as &[u8],
                334,
                254,
                "lobby_world_reward",
                "lobby_event_signin",
                (398.0, 222.0),
            ),
        ] {
            let frame = guild_frame(&[(label, x, y)]);
            let found = locate_lobby_icon(&frame, 1920, 1080, key).expect(key);
            assert!(
                (found.x - tap.0).abs() <= 2.0 && (found.y - tap.1).abs() <= 2.0,
                "{key}: {found:?}"
            );
            assert_eq!(
                locate_lobby_icon(&frame, 1920, 1080, other),
                None,
                "{other}"
            );
        }
        // The event label's second line reads 「簽到獎勵」 too; it is not the monthly icon.
        let event_only = guild_frame(&[(
            include_bytes!("../assets/mm_scene/lobby_event_signin_label.png"),
            336,
            244,
        )]);
        assert_eq!(
            locate_lobby_icon(&event_only, 1920, 1080, "lobby_monthly_signin"),
            None
        );
    }

    const RC65_LOBBY_LEFT: &[u8] = include_bytes!("../tests/fixtures/lobby/rc65_left_column.png");
    const PRE_RC65_LOBBY_LOWER: &[u8] =
        include_bytes!("../tests/fixtures/lobby/pre_rc65_left_column_lower.png");

    fn assert_near(p: LogicalPoint, x: f32, y: f32, what: &str) {
        assert!(
            (p.x - x).abs() <= 3.0 && (p.y - y).abs() <= 3.0,
            "{what}: {p:?}, expected ({x}, {y})"
        );
    }

    #[test]
    fn rc65_lobby_icons_are_found_by_their_labels() {
        // rc.65 (x 130..480, y 160..480 of the lobby): 活動簽到獎勵 had taken 世界獎勵's slot,
        // 世界獎勵 was gone, and 簽到獎勵 sat below 精選組合.
        let frame = guild_frame(&[(RC65_LOBBY_LEFT, 130, 160)]);
        let at = |key| locate_lobby_icon_at(&frame, 1920, 1080, key);
        let packs = at("lobby_packs_entry").expect("packs");
        assert_near(packs.tap, 202.0, 231.0, "packs");
        assert_near(
            LogicalPoint::new(packs.rect.x, packs.rect.y),
            140.0,
            175.0,
            "packs rect",
        );
        // 0.97 for the event label's second line as well; the monthly icon is the other match.
        assert_near(
            at("lobby_monthly_signin").expect("monthly").tap,
            202.0,
            377.0,
            "monthly",
        );
        assert_near(
            at("lobby_event_signin").expect("event").tap,
            399.0,
            231.0,
            "event",
        );
        assert_eq!(at("lobby_world_reward"), None);
        // The packs badge (the VIP flow's gate) is read on the located icon.
        assert!(detect_red_dot_in_rect(&frame, 1920, 1080, packs.rect).present);
    }

    #[test]
    fn the_fourth_row_event_label_is_found_and_monthly_skips_its_second_line() {
        // Before rc.65 (x 130..280, y 320..770): 活動簽到獎勵 in the fourth row, label centred at
        // y 722, below the window searched until then. Its second line scores 0.99 against the
        // monthly 「簽到獎勵」.
        let frame = guild_frame(&[(PRE_RC65_LOBBY_LOWER, 130, 320)]);
        let event = locate_lobby_icon_at(&frame, 1920, 1080, "lobby_event_signin").expect("event");
        assert_near(event.tap, 204.0, 672.0, "event");
        let monthly =
            locate_lobby_icon_at(&frame, 1920, 1080, "lobby_monthly_signin").expect("monthly");
        assert_near(monthly.tap, 202.0, 377.0, "monthly");
        // Both badges are on the located icons; the profile slots miss them.
        let profile = MmAnchorProfile::default_global_zh_tw();
        for (key, icon) in [
            ("lobby_event_signin", event),
            ("lobby_monthly_signin", monthly),
        ] {
            assert!(
                detect_red_dot_in_rect(&frame, 1920, 1080, icon.rect).present,
                "{key}"
            );
            assert!(
                !detect_red_dot_in_rect(&frame, 1920, 1080, profile.anchors[key]).present,
                "{key} slot"
            );
        }
        // So the explorer sees them as the stages' own entries, not unknown ones.
        let keys: Vec<_> = scan_for_red_dot_candidates(&frame, 1920, 1080, &profile)
            .into_iter()
            .map(|c| c.anchor_key)
            .collect();
        assert!(keys.contains(&Some("lobby_event_signin")), "{keys:?}");
        assert!(keys.contains(&Some("lobby_monthly_signin")), "{keys:?}");
    }

    #[test]
    fn lobby_anchors_follow_their_labels_and_absent_ones_are_dropped() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let frame = guild_frame(&[(RC65_LOBBY_LEFT, 130, 160)]);
        let moved = relocate_lobby_anchors(&frame, 1920, 1080, &profile);
        let event = locate_lobby_icon_at(&frame, 1920, 1080, "lobby_event_signin").expect("event");
        assert_eq!(moved.anchors["lobby_event_signin"], event.rect);
        assert!(!moved.anchors.contains_key("lobby_world_reward"));
        assert_eq!(
            moved.anchors["lobby_gift_box"],
            profile.anchors["lobby_gift_box"]
        );
        assert_eq!(
            anchor_rect_on_frame(&frame, 1920, 1080, &profile, "lobby_world_reward"),
            None
        );
        // A frame without lobby labels (a transition, a synthetic frame) keeps every slot.
        let blank = guild_frame(&[]);
        assert!(matches!(
            relocate_lobby_anchors(&blank, 1920, 1080, &profile),
            Cow::Borrowed(_)
        ));
        assert_eq!(
            anchor_rect_on_frame(&blank, 1920, 1080, &profile, "lobby_world_reward"),
            profile.anchors.get("lobby_world_reward").copied()
        );
    }

    #[test]
    fn the_slot_an_event_icon_left_is_an_unknown_entry() {
        // rc.65: the event icon moved to the top row; the icon now in its old fourth-row slot
        // (活動) is a different entry for the explorer to check.
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut frame = guild_frame(&[(
            include_bytes!("../assets/mm_scene/lobby_event_signin_label.png"),
            336,
            244,
        )]);
        paint_red_dot(&mut frame, 240, 640);
        let candidates = scan_for_red_dot_candidates(&frame, 1920, 1080, &profile);
        assert_eq!(candidates.len(), 1, "{candidates:?}");
        assert_eq!(candidates[0].anchor_key, None);
        // Without the label the profile slot still owns that spot.
        let mut slot_only = guild_frame(&[]);
        paint_red_dot(&mut slot_only, 240, 640);
        let candidates = scan_for_red_dot_candidates(&slot_only, 1920, 1080, &profile);
        assert_eq!(candidates[0].anchor_key, Some("lobby_event_signin"));
    }

    /// Paints a crimson notification badge (saturating the cluster size) centred at `(cx, cy)`.
    fn paint_red_dot(frame: &mut [u8], cx: u32, cy: u32) {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let x = cx as i32 + dx;
                let y = cy as i32 + dy;
                if x < 0 || y < 0 || x >= 1920 || y >= 1080 {
                    continue;
                }
                let i = ((y * 1920 + x) * 4) as usize;
                frame[i] = 220;
                frame[i + 1] = 40;
                frame[i + 2] = 45;
            }
        }
    }

    #[test]
    fn red_dot_candidates_are_clustered_and_classified() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        // One unknown badge in the left column (no catalog anchor there), one on the gift box's
        // calibrated slot.
        let mut frame = guild_frame(&[]);
        paint_red_dot(&mut frame, 260, 400);
        let gift = profile
            .anchor_center("lobby_gift_box")
            .expect("gift anchor");
        paint_red_dot(&mut frame, gift.x as u32, gift.y as u32);
        let candidates = scan_for_red_dot_candidates(&frame, 1920, 1080, &profile);
        assert_eq!(candidates.len(), 2, "{candidates:?}");
        let unknown = candidates
            .iter()
            .find(|c| c.anchor_key.is_none())
            .expect("unknown candidate");
        assert!((unknown.point.x - 260.0).abs() <= 45.0 && (unknown.point.y - 400.0).abs() <= 45.0);
        let known = candidates
            .iter()
            .find(|c| c.anchor_key == Some("lobby_gift_box"))
            .expect("gift-box candidate");
        assert!((known.point.x - gift.x).abs() <= 45.0 && (known.point.y - gift.y).abs() <= 45.0);

        // A badge on a tile edge (x 270 / y 600 are edges of the 90px grid) is reported once,
        // not once per overlapping tile.
        let mut wide = guild_frame(&[]);
        paint_red_dot(&mut wide, 270, 600);
        let singles = scan_for_red_dot_candidates(&wide, 1920, 1080, &profile);
        assert_eq!(singles.len(), 1, "{singles:?}");
        // A clean frame reports nothing.
        assert!(scan_for_red_dot_candidates(&guild_frame(&[]), 1920, 1080, &profile).is_empty());
        // The skip list covers every dedicated-stage entry including the paid shop entrance.
        assert!(RED_DOT_EXPLORE_SKIP_KEYS.contains(&"lobby_packs_entry"));
    }

    #[test]
    fn real_vip_frames_identify_pages_and_the_claimable_badge() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        for (bytes, expected, claimable) in [
            (
                include_bytes!("../tests/fixtures/vip_daily_gift/shop.png") as &[u8],
                MmScreenState::PacksShop,
                false,
            ),
            (
                include_bytes!("../tests/fixtures/vip_daily_gift/claimable.png") as &[u8],
                MmScreenState::VipPrivileges,
                true,
            ),
            (
                include_bytes!("../tests/fixtures/vip_daily_gift/claimed.png") as &[u8],
                MmScreenState::VipPrivileges,
                false,
            ),
            (
                include_bytes!("../tests/fixtures/vip_daily_gift/reward.png") as &[u8],
                MmScreenState::RewardOrNoticePopup,
                false,
            ),
        ] {
            let (rgba, w, h) = decode_fixture(bytes);
            let diag = inspect_mm_frame(&rgba, w, h, &profile);
            assert_eq!(diag.screen_state, expected);
            assert_eq!(
                diag.active_red_dot_keys
                    .contains(&"vip_daily_gift_badge".to_owned()),
                claimable
            );
        }
    }

    #[test]
    fn vip_entry_template_matches_a_button_that_has_a_level_number_and_badge() {
        // The embedded template is cropped to the `VIP` glyphs only (no level digit, no red dot).
        // The shop fixture's button reads `VIP 2` and carries a red badge; a match here proves the
        // level number and badge do not participate in the match, so any VIP level still resolves.
        let (rgba, w, h) =
            decode_fixture(include_bytes!("../tests/fixtures/vip_daily_gift/shop.png"));
        let m = mm_scene_template(
            &rgba,
            w,
            h,
            "vip_entry",
            LogicalRect::new(740.0, 620.0, 200.0, 120.0),
        );
        assert!(
            m.is_some(),
            "VIP glyph template must match the VIP-entry button regardless of its level/badge"
        );
        // The match centre lands on the VIP label (left part of the button), not on the digit.
        let c = m.unwrap().center;
        assert!(
            (790.0..=900.0).contains(&c.x) && (640.0..=710.0).contains(&c.y),
            "unexpected match centre {c:?}"
        );
    }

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
                profile.point_in_forbidden_zone(center).is_none()
                    || navigation_zone_permit(
                        key,
                        &profile
                            .point_in_forbidden_zone(center)
                            .expect("checked above")
                            .id
                    ),
                "anchor `{key}` center {center:?} overlaps a forbidden zone without a navigation permit"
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
    fn retain_current_screen_drops_boxes_and_red_dots_that_belong_to_other_pages() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let frame = vec![128u8; (w as usize) * (h as usize) * 4];
        let mut diag = inspect_mm_frame(&frame, w, h, &profile);
        diag.screen_state = MmScreenState::Lobby;
        diag.bottom_nav_visible = true;
        diag.modal_backdrop_dark = false;
        diag.active_red_dot_keys = vec!["nav_guild".into(), "cave_skip".into()];
        diag.retain_current_screen(&profile);

        assert_eq!(diag.active_red_dot_keys, vec!["nav_guild".to_owned()]);
        assert!(diag.anchor_probes.iter().any(|p| p.key == "lobby_gift_box"));
        assert!(diag.anchor_probes.iter().all(|p| p.key != "cave_skip"));
        // The VIP gift anchor is not part of the harvest flow and its rect overlaps the monthly
        // sign-in icon, so it is not drawn on the lobby.
        assert!(diag.anchor_probes.iter().all(|p| p.key != "lobby_vip_free"));
        // Lobby: summon, shop, gem plus and paid bundle; not the sub-page plus or the stage popup.
        assert_eq!(diag.overlays.len(), diag.anchor_probes.len() + 4);
        assert!(diag.overlays.iter().all(|o| !o.label.contains("關卡彈窗")));
    }

    /// A dark frame that `inspect_mm_frame` reads as the lobby: a textured bottom nav bar with the
    /// lobby slot lit.
    fn painted_lobby_frame(profile: &MmAnchorProfile) -> Vec<u8> {
        let (w, h) = (1920u32, 1080u32);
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
        frame
    }

    #[test]
    fn the_lobby_preview_draws_moved_icons_where_their_labels_are() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut frame = painted_lobby_frame(&profile);
        paste_fixture(&mut frame, RC65_LOBBY_LEFT, 130, 160);
        let event = locate_lobby_icon_at(&frame, 1920, 1080, "lobby_event_signin").expect("event");

        let mut diag = inspect_mm_frame_with_lobby_labels(&frame, 1920, 1080, &profile);
        assert_eq!(diag.screen_state, MmScreenState::Lobby);
        let rect_of = |diag: &MmFrameDiagnostic, key: &str| {
            diag.anchor_probes
                .iter()
                .find(|p| p.key == key)
                .map(|p| p.rect)
        };
        assert_eq!(rect_of(&diag, "lobby_event_signin"), Some(event.rect));
        // 世界獎勵 is not on today's lobby: no box, no red dot for it.
        assert_eq!(rect_of(&diag, "lobby_world_reward"), None);
        assert!(diag
            .active_red_dot_keys
            .contains(&"lobby_packs_entry".to_owned()));
        // The preview keeps one box per probe plus the zones.
        diag.retain_current_screen(&profile);
        assert_eq!(rect_of(&diag, "lobby_event_signin"), Some(event.rect));
        assert_eq!(diag.overlays.len(), diag.anchor_probes.len() + 4);

        // The plain inspection, used by the settle loops, keeps the profile slots.
        let plain = inspect_mm_frame(&frame, 1920, 1080, &profile);
        assert_eq!(
            rect_of(&plain, "lobby_event_signin"),
            profile.anchors.get("lobby_event_signin").copied()
        );
    }

    #[test]
    fn inspect_mm_frame_detects_lobby_red_dots_and_modal_dimming() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut frame = painted_lobby_frame(&profile);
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

    #[test]
    fn inspect_mm_frame_detects_login_bonus_modal_with_gold_and_muted_claim() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let make_frame = |claim_rgb: [u8; 4]| {
            let mut frame = vec![0u8; (w as usize) * (h as usize) * 4];
            // Dimmed outer backdrop
            for px in frame.as_chunks_mut::<4>().0.iter_mut() {
                *px = [108, 105, 103, 255];
            }
            // Dark bottom edge strip
            for y in 1045..1080 {
                let row = (y as usize) * (w as usize) * 4;
                for x in 0..1920 {
                    let idx = row + (x as usize) * 4;
                    frame[idx..idx + 4].copy_from_slice(&[32, 29, 28, 255]);
                }
            }
            // Bright ivory login-bonus parchment card (x=60..1860, y=36..1030)
            for y in 36..1030 {
                let row = (y as usize) * (w as usize) * 4;
                for x in 60..1860 {
                    let idx = row + (x as usize) * 4;
                    frame[idx..idx + 4].copy_from_slice(&[250, 248, 245, 255]);
                }
            }
            // Left character art panel
            for y in 240..760 {
                let row = (y as usize) * (w as usize) * 4;
                for x in 140..640 {
                    let idx = row + (x as usize) * 4;
                    frame[idx..idx + 4].copy_from_slice(&[196, 176, 169, 255]);
                }
            }
            // Bottom-center 取消 button (stone grey)
            let cancel = profile.anchors["login_bonus_cancel"];
            for y in (cancel.y as u32)..((cancel.y + cancel.height) as u32) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (cancel.x as u32)..((cancel.x + cancel.width) as u32) {
                    let idx = row + (x as usize) * 4;
                    frame[idx..idx + 4].copy_from_slice(&[198, 194, 191, 255]);
                }
            }
            // Bottom-center 領取 button
            let claim = profile.anchors["login_bonus_claim"];
            for y in (claim.y as u32)..((claim.y + claim.height) as u32) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (claim.x as u32)..((claim.x + claim.width) as u32) {
                    let idx = row + (x as usize) * 4;
                    frame[idx..idx + 4].copy_from_slice(&claim_rgb);
                }
            }
            frame
        };

        // Case 1: Active unclaimed gold 領取 button
        let gold_frame = make_frame([188, 151, 108, 255]);
        let diag_gold = inspect_mm_frame(&gold_frame, w, h, &profile);
        assert_eq!(diag_gold.screen_state, MmScreenState::LoginBonusModal);
        assert!(!diag_gold.bottom_nav_visible);
        assert!(diag_gold.modal_backdrop_dark);
        assert!(is_login_bonus_claim_active(
            &gold_frame,
            w,
            h,
            profile.anchors["login_bonus_claim"]
        ));

        // Case 2: Already-claimed greyed-out 領取 button
        let muted_frame = make_frame([178, 176, 174, 255]);
        let diag_muted = inspect_mm_frame(&muted_frame, w, h, &profile);
        assert_eq!(diag_muted.screen_state, MmScreenState::LoginBonusModal);
        assert!(!is_login_bonus_claim_active(
            &muted_frame,
            w,
            h,
            profile.anchors["login_bonus_claim"]
        ));

        // Navigation graph knows how to leave LoginBonusModal via login_bonus_cancel
        let nav = shortest_mm_nav_path(MmScreenState::LoginBonusModal, MmScreenState::Lobby)
            .expect("login bonus -> lobby path must exist");
        assert_eq!(
            nav.iter().map(|s| s.anchor_key).collect::<Vec<_>>(),
            vec!["login_bonus_cancel"]
        );
    }

    /// Full-screen ivory popup card over a dimmed backdrop, like the real pages. `title_ink` paints
    /// the big dark heading the event sign-in popup has over its right panel; `left_art` paints
    /// the saturated watercolour panel the missions page has; `claim` paints a button rect.
    fn ivory_popup_frame(
        title_ink: bool,
        left_art: Option<[u8; 4]>,
        claim: Option<(LogicalRect, [u8; 4])>,
    ) -> Vec<u8> {
        let (w, h) = (1920usize, 1080usize);
        let mut frame = vec![0u8; w * h * 4];
        for px in frame.as_chunks_mut::<4>().0.iter_mut() {
            *px = [108, 105, 103, 255];
        }
        let fill = |frame: &mut Vec<u8>, x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 4]| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let idx = (y * w + x) * 4;
                    frame[idx..idx + 4].copy_from_slice(&c);
                }
            }
        };
        fill(&mut frame, 0, 1045, w, h, [32, 29, 28, 255]);
        fill(&mut frame, 60, 36, 1860, 1030, [250, 248, 245, 255]);
        if let Some(c) = left_art {
            fill(&mut frame, 140, 240, 640, 760, c);
        }
        if title_ink {
            // Alternating dark/light columns across the title band: mean luma ~145, std ~105.
            for x in (1080..1480).step_by(2) {
                fill(&mut frame, x, 100, x + 1, 180, [40, 38, 36, 255]);
            }
        }
        if let Some((rect, c)) = claim {
            fill(
                &mut frame,
                rect.x as usize,
                rect.y as usize,
                (rect.x + rect.width) as usize,
                (rect.y + rect.height) as usize,
                c,
            );
        }
        frame
    }

    #[test]
    fn inspect_mm_frame_tells_the_event_signin_popup_from_missions_and_gift_box() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let claim_rect = profile.anchors["event_signin_claim"];
        let gold = [188, 151, 108, 255];

        // Real page: dark title, gold 領取 bottom-right -> event sign-in popup, claim active.
        let event = ivory_popup_frame(true, Some([196, 176, 169, 255]), Some((claim_rect, gold)));
        let diag = inspect_mm_frame(&event, w, h, &profile);
        assert_eq!(diag.screen_state, MmScreenState::EventSignInModal);
        assert!(diag.modal_backdrop_dark && !diag.bottom_nav_visible);
        assert!(is_login_bonus_claim_active(&event, w, h, claim_rect));

        // The same popup once everything is claimed: button greyed, still recognised, not active.
        let claimed = ivory_popup_frame(
            true,
            Some([196, 176, 169, 255]),
            Some((claim_rect, [178, 176, 174, 255])),
        );
        let diag = inspect_mm_frame(&claimed, w, h, &profile);
        assert_eq!(diag.screen_state, MmScreenState::EventSignInModal);
        assert!(!is_login_bonus_claim_active(&claimed, w, h, claim_rect));

        // Missions (saturated left art, light title) and gift box (plain) keep their own states.
        let missions = ivory_popup_frame(false, Some([200, 150, 120, 255]), None);
        assert_eq!(
            inspect_mm_frame(&missions, w, h, &profile).screen_state,
            MmScreenState::MissionsModal
        );
        let gift = ivory_popup_frame(false, None, None);
        assert_eq!(
            inspect_mm_frame(&gift, w, h, &profile).screen_state,
            MmScreenState::GiftBoxModal
        );

        // The popup closes with the shared top-right X.
        let nav = shortest_mm_nav_path(MmScreenState::EventSignInModal, MmScreenState::Lobby)
            .expect("event sign-in -> lobby path must exist");
        assert_eq!(
            nav.iter().map(|s| s.anchor_key).collect::<Vec<_>>(),
            vec!["modal_close"]
        );
        // The measured anchors: claim button centre on the gold button, X anchor centred on the X.
        let c = profile.anchor_center("event_signin_claim").unwrap();
        assert!((c.x - 1655.0).abs() < 1.0 && (c.y - 916.0).abs() < 1.0);
        let x = profile.anchor_center("modal_close").unwrap();
        assert!((1774.0..=1839.0).contains(&x.x) && (40.0..=115.0).contains(&x.y));
    }

    #[test]
    fn the_gold_probe_tells_a_claimable_gift_button_from_a_spent_one() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let rect = profile.anchors["gift_claim_all"];
        let paint = |rgb: [u8; 4]| -> Vec<u8> {
            let mut f = vec![0u8; (w * h * 4) as usize];
            for px in f.as_chunks_mut::<4>().0.iter_mut() {
                *px = [250, 248, 245, 255];
            }
            for y in (rect.y as u32)..((rect.y + rect.height) as u32) {
                for x in (rect.x as u32)..((rect.x + rect.width) as u32) {
                    let i = ((y * w + x) * 4) as usize;
                    f[i..i + 4].copy_from_slice(&rgb);
                }
            }
            f
        };
        // Bright gold = a gift can be claimed (real frame: sat 0.37 / warm 0.78 / luma 156).
        assert!(is_gold_button_active(
            &paint([212, 178, 92, 255]),
            w,
            h,
            rect
        ));
        // The spent button is a dim brown (real frame: warm 0.35 / luma 82): not claimable, and it
        // sits only a few luma units under the loose probe's floor, hence the stricter gate.
        assert!(!is_gold_button_active(
            &paint([100, 76, 56, 255]),
            w,
            h,
            rect
        ));
        // A flat grey stone button and the ivory page behind are not gold either.
        assert!(!is_gold_button_active(
            &paint([150, 148, 146, 255]),
            w,
            h,
            rect
        ));
        assert!(!is_gold_button_active(
            &paint([250, 248, 245, 255]),
            w,
            h,
            rect
        ));
    }

    #[test]
    fn the_gift_box_is_left_by_its_bottom_close_not_the_help_icon() {
        // Its top-right icon is the 「？」 help button; `modal_close` there opens the 指南 page.
        let nav = shortest_mm_nav_path(MmScreenState::GiftBoxModal, MmScreenState::Lobby)
            .expect("gift box -> lobby path must exist");
        assert_eq!(
            nav.iter().map(|s| s.anchor_key).collect::<Vec<_>>(),
            vec!["dialog_close"]
        );
        let profile = MmAnchorProfile::default_global_zh_tw();
        let c = profile.anchor_center("dialog_close").unwrap();
        // Real 關閉 button: x 830-1090, y 921-999 on 1920x1080.
        assert!((830.0..=1090.0).contains(&c.x) && (921.0..=999.0).contains(&c.y));
    }

    /// A non-modal sub-screen: cream page with a dark textured bottom nav bar. `centre_ink` paints
    /// list-like content (alternating bands) over the centre panel; without it the page is blank.
    fn sub_screen_frame(centre_ink: bool) -> Vec<u8> {
        let (w, h) = (1920usize, 1080usize);
        let mut frame = vec![0u8; w * h * 4];
        for px in frame.as_chunks_mut::<4>().0.iter_mut() {
            *px = [252, 250, 246, 255];
        }
        for y in 975..1075 {
            for x in 80..1840 {
                let idx = (y * w + x) * 4;
                let shade = if (x / 10) % 2 == 0 { 92 } else { 40 };
                frame[idx..idx + 4].copy_from_slice(&[shade, shade, shade + 10, 255]);
            }
        }
        if centre_ink {
            for y in (240..800).step_by(2) {
                for x in 600..1320 {
                    let idx = (y * w + x) * 4;
                    frame[idx..idx + 4].copy_from_slice(&[150, 146, 140, 255]);
                }
            }
        }
        frame
    }

    #[test]
    fn a_blank_loading_page_is_a_transition_not_the_friends_list() {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        // The tower page that had not rendered yet (real run, rc.49) was taken for the friends list
        // because its side margins are bright.
        let blank = sub_screen_frame(false);
        let diag = inspect_mm_frame(&blank, w, h, &profile);
        assert!(diag.bottom_nav_visible);
        assert_eq!(diag.screen_state, MmScreenState::Unknown);
        // A page with list content between bright margins is still the friends list.
        let friends = sub_screen_frame(true);
        assert_eq!(
            inspect_mm_frame(&friends, w, h, &profile).screen_state,
            MmScreenState::FriendsModal
        );
    }
}
