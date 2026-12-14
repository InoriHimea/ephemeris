//! FGO CN (Simplified Chinese) game base plugin (`T2-12`, `vision-fgo-cn.md` §2).
//!
//! Provides canonical `1920x1080` logical UI anchors, screen state classification,
//! shortest-path menu navigation graph, NP-level display switcher, and Bilibili CN
//! floating-ball / network-retry / SDK-popup watchdog hooks.

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext,
    LogicalPoint, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

pub const GAME_ID: &str = "game-fgo-cn";

/// Canonical `1920x1080` FGO CN logical UI anchors (`vision-fgo-cn.md` §2.1).
pub mod anchors {
    use ephemeris_plugin_sdk::{LogicalPoint, LogicalRect};

    pub const TOP_TITLE_BAR: LogicalRect = LogicalRect::new(110.0, 12.0, 420.0, 68.0);
    pub const GRID_VIEWPORT: LogicalRect = LogicalRect::new(76.0, 224.0, 1696.0, 770.0);
    pub const DISPLAY_MODE_TOGGLE: LogicalRect = LogicalRect::new(120.0, 995.0, 230.0, 68.0);
    pub const RIGHT_SCROLLBAR_TRACK: LogicalRect = LogicalRect::new(1836.0, 238.0, 34.0, 730.0);
    pub const DECIDE_BUTTON: LogicalRect = LogicalRect::new(1560.0, 960.0, 310.0, 96.0);
    pub const CONFIRM_DIALOG_THUMBS: LogicalRect = LogicalRect::new(360.0, 300.0, 1200.0, 380.0);
    pub const CONFIRM_DIALOG_EXECUTE: LogicalRect = LogicalRect::new(1030.0, 815.0, 340.0, 86.0);
    pub const BACK_BUTTON: LogicalPoint = LogicalPoint::new(140.0, 58.0);
    /// Safe left-edge dead zone where the Bilibili floating ball is parked (`vision-fgo-cn.md` §2.2).
    pub const BILIBILI_BALL_SAFE_PARK: LogicalPoint = LogicalPoint::new(18.0, 540.0);
}

/// Logical screens in FGO CN menu navigation graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FgoScreen {
    Terminal,
    MenuDrawer,
    FormationMenu,
    EnhanceMenu,
    ShopMenu,
    Inventory,
    SecondArchive,
    BurnShop,
    ServantEnhance,
    CeEnhance,
    NpUpgrade,
    Ascension,
    ConfirmDialog,
    NetworkRetryDialog,
    SdkOrResetPopup,
    Unknown,
}

/// Directed navigation edge between FGO CN screens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NavStep {
    pub from: FgoScreen,
    pub to: FgoScreen,
    pub tap_point: LogicalPoint,
    pub label: &'static str,
}

/// Classifies the active FGO CN screen from the top title bar OCR text.
pub fn classify_screen_from_title(title_text: &str) -> FgoScreen {
    let t = title_text.trim();
    if t.contains("灵基保管室") {
        FgoScreen::SecondArchive
    } else if t.contains("灵基一览") {
        FgoScreen::Inventory
    } else if t.contains("灵基变还") {
        FgoScreen::BurnShop
    } else if t.contains("从者强化") {
        FgoScreen::ServantEnhance
    } else if t.contains("概念礼装强化") {
        FgoScreen::CeEnhance
    } else if t.contains("宝具强化") {
        FgoScreen::NpUpgrade
    } else if t.contains("灵基再临") {
        FgoScreen::Ascension
    } else if t.contains("强化") {
        FgoScreen::EnhanceMenu
    } else if t.contains("达·芬奇") || t.contains("商店") {
        FgoScreen::ShopMenu
    } else if t.contains("编队") {
        FgoScreen::FormationMenu
    } else {
        FgoScreen::Unknown
    }
}

/// Builds the FGO CN menu navigation graph and computes the shortest click path from `start` to `goal`.
pub fn shortest_navigation_path(start: FgoScreen, goal: FgoScreen) -> Option<Vec<NavStep>> {
    if start == goal {
        return Some(Vec::new());
    }

    let edges = vec![
        NavStep {
            from: FgoScreen::Terminal,
            to: FgoScreen::MenuDrawer,
            tap_point: LogicalPoint::new(1780.0, 995.0),
            label: "打开菜单",
        },
        NavStep {
            from: FgoScreen::MenuDrawer,
            to: FgoScreen::FormationMenu,
            tap_point: LogicalPoint::new(420.0, 960.0),
            label: "编队",
        },
        NavStep {
            from: FgoScreen::MenuDrawer,
            to: FgoScreen::EnhanceMenu,
            tap_point: LogicalPoint::new(660.0, 960.0),
            label: "强化",
        },
        NavStep {
            from: FgoScreen::MenuDrawer,
            to: FgoScreen::ShopMenu,
            tap_point: LogicalPoint::new(1180.0, 960.0),
            label: "商店",
        },
        NavStep {
            from: FgoScreen::FormationMenu,
            to: FgoScreen::Inventory,
            tap_point: LogicalPoint::new(1400.0, 709.0),
            label: "灵基一览",
        },
        NavStep {
            from: FgoScreen::FormationMenu,
            to: FgoScreen::SecondArchive,
            tap_point: LogicalPoint::new(1380.0, 934.0),
            label: "灵基保管室",
        },
        NavStep {
            from: FgoScreen::ShopMenu,
            to: FgoScreen::BurnShop,
            tap_point: LogicalPoint::new(1240.0, 420.0),
            label: "灵基变还",
        },
        NavStep {
            from: FgoScreen::EnhanceMenu,
            to: FgoScreen::ServantEnhance,
            tap_point: LogicalPoint::new(1220.0, 300.0),
            label: "从者强化",
        },
        NavStep {
            from: FgoScreen::EnhanceMenu,
            to: FgoScreen::Ascension,
            tap_point: LogicalPoint::new(1220.0, 460.0),
            label: "灵基再临",
        },
        NavStep {
            from: FgoScreen::EnhanceMenu,
            to: FgoScreen::NpUpgrade,
            tap_point: LogicalPoint::new(1220.0, 620.0),
            label: "宝具强化",
        },
        NavStep {
            from: FgoScreen::EnhanceMenu,
            to: FgoScreen::CeEnhance,
            tap_point: LogicalPoint::new(1220.0, 780.0),
            label: "概念礼装强化",
        },
        // Universal back edges to Terminal/MenuDrawer
        NavStep {
            from: FgoScreen::Inventory,
            to: FgoScreen::FormationMenu,
            tap_point: anchors::BACK_BUTTON,
            label: "返回编队",
        },
        NavStep {
            from: FgoScreen::SecondArchive,
            to: FgoScreen::FormationMenu,
            tap_point: anchors::BACK_BUTTON,
            label: "返回编队",
        },
        NavStep {
            from: FgoScreen::FormationMenu,
            to: FgoScreen::Terminal,
            tap_point: anchors::BACK_BUTTON,
            label: "返回主页",
        },
        NavStep {
            from: FgoScreen::EnhanceMenu,
            to: FgoScreen::Terminal,
            tap_point: anchors::BACK_BUTTON,
            label: "返回主页",
        },
        NavStep {
            from: FgoScreen::ShopMenu,
            to: FgoScreen::Terminal,
            tap_point: anchors::BACK_BUTTON,
            label: "返回主页",
        },
        NavStep {
            from: FgoScreen::BurnShop,
            to: FgoScreen::ShopMenu,
            tap_point: anchors::BACK_BUTTON,
            label: "返回商店",
        },
        NavStep {
            from: FgoScreen::ServantEnhance,
            to: FgoScreen::EnhanceMenu,
            tap_point: anchors::BACK_BUTTON,
            label: "返回强化",
        },
        NavStep {
            from: FgoScreen::CeEnhance,
            to: FgoScreen::EnhanceMenu,
            tap_point: anchors::BACK_BUTTON,
            label: "返回强化",
        },
    ];

    let mut adj: HashMap<FgoScreen, Vec<&NavStep>> = HashMap::new();
    for edge in &edges {
        adj.entry(edge.from).or_default().push(edge);
    }

    let mut queue = VecDeque::new();
    let mut visited = HashMap::<FgoScreen, (FgoScreen, NavStep)>::new();
    queue.push_back(start);

    while let Some(cur) = queue.pop_front() {
        if cur == goal {
            let mut path = Vec::new();
            let mut node = goal;
            while node != start {
                let (prev, step) = visited.get(&node)?;
                path.push(step.clone());
                node = *prev;
            }
            path.reverse();
            return Some(path);
        }
        if let Some(next_edges) = adj.get(&cur) {
            for edge in next_edges {
                if edge.to != start && !visited.contains_key(&edge.to) {
                    visited.insert(edge.to, (cur, (*edge).clone()));
                    queue.push_back(edge.to);
                }
            }
        }
    }
    None
}

/// Watchdog decision emitted before each automation step (`vision-fgo-cn.md` §2.2).
#[derive(Debug, Clone, PartialEq)]
pub enum WatchdogAction {
    Clear,
    MoveFloatingBall {
        from: LogicalPoint,
        to: LogicalPoint,
    },
    RetryNetwork {
        attempt: u32,
        backoff_ms: u64,
    },
    AbortAndRevokeTokens {
        reason: String,
    },
}

/// Bilibili CN server interrupt watchdog (floating ball, network retry, SDK/daily reset).
#[derive(Debug, Default)]
pub struct BilibiliWatchdog {
    pub network_retry_count: u32,
    pub max_network_retries: u32,
}

impl BilibiliWatchdog {
    pub fn new() -> Self {
        Self {
            network_retry_count: 0,
            max_network_retries: 3,
        }
    }

    /// Evaluates detected Bilibili CN interrupt signals and outputs the mandatory safe action.
    pub fn evaluate(
        &mut self,
        floating_ball_pos: Option<LogicalPoint>,
        network_retry_visible: bool,
        sdk_or_daily_reset_visible: bool,
    ) -> WatchdogAction {
        if sdk_or_daily_reset_visible {
            return WatchdogAction::AbortAndRevokeTokens {
                reason: "Bilibili SDK popup or daily login reset detected; aborting safely".into(),
            };
        }

        if network_retry_visible {
            if self.network_retry_count >= self.max_network_retries {
                return WatchdogAction::AbortAndRevokeTokens {
                    reason: format!(
                        "network retry dialog exceeded max retries ({})",
                        self.max_network_retries
                    ),
                };
            }
            self.network_retry_count += 1;
            let backoff_ms = 1000u64 << (self.network_retry_count - 1);
            return WatchdogAction::RetryNetwork {
                attempt: self.network_retry_count,
                backoff_ms,
            };
        }
        self.network_retry_count = 0;

        if let Some(pos) = floating_ball_pos {
            if anchors::GRID_VIEWPORT.contains(pos) || anchors::RIGHT_SCROLLBAR_TRACK.contains(pos)
            {
                return WatchdogAction::MoveFloatingBall {
                    from: pos,
                    to: anchors::BILIBILI_BALL_SAFE_PARK,
                };
            }
        }

        WatchdogAction::Clear
    }
}

/// Static Rust Trait implementation of `game-fgo-cn` base plugin.
pub struct GameFgoCnPlugin {
    manifest: PluginManifest,
}

impl Default for GameFgoCnPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl GameFgoCnPlugin {
    pub fn new() -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: GAME_ID.into(),
                name: "FGO 国服（简中）游戏底座".into(),
                version: "1.0.0".into(),
                kind: PluginKind::GameBase,
                game_id: GAME_ID.into(),
                min_core_version: "0.1.0".into(),
                requires: vec![],
                author: "Ephemeris Official".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
                    memory_limit_mb: 32,
                    fuel_per_tick: 2_000_000,
                },
                permissions: PluginPermissions {
                    vision_read: true,
                    ledger_read: false,
                    ledger_submit_pending: false,
                    hal_guarded_input: true,
                },
            },
        }
    }
}

impl EphemerisPlugin for GameFgoCnPlugin {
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
        ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError> {
        let pipeline = step
            .step
            .payload
            .get("pipeline_id")
            .and_then(|v| v.as_str())
            .unwrap_or("fgo_cn_switch_np_view");
        ctx.navigate_pipeline(pipeline)?;
        Ok(StepOutcome::Completed {
            summary: format!("navigated pipeline {pipeline}"),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_navigation_path_between_inventory_and_second_archive() {
        let path =
            shortest_navigation_path(FgoScreen::Inventory, FgoScreen::SecondArchive).unwrap();
        assert_eq!(path.len(), 2);
        assert_eq!(path[0].to, FgoScreen::FormationMenu);
        assert_eq!(path[1].to, FgoScreen::SecondArchive);
    }

    #[test]
    fn watchdog_moves_floating_ball_retries_3_times_and_aborts_on_sdk_popup() {
        let mut wd = BilibiliWatchdog::new();
        assert_eq!(
            wd.evaluate(Some(LogicalPoint::new(1850.0, 500.0)), false, false),
            WatchdogAction::MoveFloatingBall {
                from: LogicalPoint::new(1850.0, 500.0),
                to: anchors::BILIBILI_BALL_SAFE_PARK,
            }
        );
        assert_eq!(
            wd.evaluate(None, true, false),
            WatchdogAction::RetryNetwork {
                attempt: 1,
                backoff_ms: 1000
            }
        );
        assert_eq!(
            wd.evaluate(None, true, false),
            WatchdogAction::RetryNetwork {
                attempt: 2,
                backoff_ms: 2000
            }
        );
        assert_eq!(
            wd.evaluate(None, true, false),
            WatchdogAction::RetryNetwork {
                attempt: 3,
                backoff_ms: 4000
            }
        );
        assert!(matches!(
            wd.evaluate(None, true, false),
            WatchdogAction::AbortAndRevokeTokens { .. }
        ));
        assert!(matches!(
            wd.evaluate(None, false, true),
            WatchdogAction::AbortAndRevokeTokens { .. }
        ));
    }
}
