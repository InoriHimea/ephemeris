//! Cross-platform foundational types shared across core crates and plugins.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Canonical logical canvas width (`16:9` reference space).
pub const LOGICAL_WIDTH: f32 = 1920.0;
/// Canonical logical canvas height (`16:9` reference space).
pub const LOGICAL_HEIGHT: f32 = 1080.0;
/// Fail-Closed sentinel asset ID assigned to any low-confidence or unrecognized slot.
pub const UNKNOWN_ASSET_ID: &str = "__unknown__";
/// Minimum cosine similarity required before an asset recognition can enter a write plan.
pub const FAIL_CLOSED_MIN_CONFIDENCE: f32 = 0.995;

/// A point in the canonical `1920x1080` logical coordinate space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LogicalPoint {
    pub x: f32,
    pub y: f32,
}

impl LogicalPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Returns `true` if the point falls within `[0, 1920] x [0, 1080]`.
    pub fn is_in_bounds(self) -> bool {
        (0.0..=LOGICAL_WIDTH).contains(&self.x) && (0.0..=LOGICAL_HEIGHT).contains(&self.y)
    }

    /// Clamps coordinates to the canonical `1920x1080` canvas.
    pub fn clamp(self) -> Self {
        Self {
            x: self.x.clamp(0.0, LOGICAL_WIDTH),
            y: self.y.clamp(0.0, LOGICAL_HEIGHT),
        }
    }
}

/// A rectangle in the canonical `1920x1080` logical coordinate space.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LogicalRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn center(self) -> LogicalPoint {
        LogicalPoint::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn contains(self, pt: LogicalPoint) -> bool {
        pt.x >= self.x && pt.x <= self.right() && pt.y >= self.y && pt.y <= self.bottom()
    }

    /// Returns the centered sub-rectangle occupying `fraction` (e.g. `0.40`) of width & height.
    /// Useful for restricting tap jitter strictly inside the safe center of a grid cell.
    pub fn centered_subrect(self, fraction: f32) -> Self {
        let f = fraction.clamp(0.0, 1.0);
        let sub_w = self.width * f;
        let sub_h = self.height * f;
        Self {
            x: self.x + (self.width - sub_w) * 0.5,
            y: self.y + (self.height - sub_h) * 0.5,
            width: sub_w,
            height: sub_h,
        }
    }
}

/// A point in physical device pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalPoint {
    pub x: u32,
    pub y: u32,
}

impl PhysicalPoint {
    pub const fn new(x: u32, y: u32) -> Self {
        Self { x, y }
    }
}

/// Physical pixel dimensions of a captured device frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalSize {
    pub width: u32,
    pub height: u32,
}

impl PhysicalSize {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

/// Bidirectional affine mapping between physical device pixels (including `20:9`, `21:9`,
/// or `4:3` letterboxing/pillarboxing) and the canonical `1920x1080` logical `16:9` viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewportTransform {
    pub physical_width: u32,
    pub physical_height: u32,
    pub offset_x: u32,
    pub offset_y: u32,
    pub effective_width: u32,
    pub effective_height: u32,
}

impl ViewportTransform {
    /// Creates an identity `1920x1080` viewport transform.
    pub const fn identity_1080p() -> Self {
        Self {
            physical_width: 1920,
            physical_height: 1080,
            offset_x: 0,
            offset_y: 0,
            effective_width: 1920,
            effective_height: 1080,
        }
    }

    /// Maps a canonical `1920x1080` logical point to physical device pixel coordinates.
    pub fn logical_to_physical(&self, pt: LogicalPoint) -> PhysicalPoint {
        let clamped = pt.clamp();
        let px = self.offset_x as f32 + (clamped.x / LOGICAL_WIDTH) * self.effective_width as f32;
        let py = self.offset_y as f32 + (clamped.y / LOGICAL_HEIGHT) * self.effective_height as f32;
        let max_x = self.physical_width.saturating_sub(1);
        let max_y = self.physical_height.saturating_sub(1);
        PhysicalPoint::new(
            (px.round().max(0.0) as u32).min(max_x),
            (py.round().max(0.0) as u32).min(max_y),
        )
    }

    /// Maps a physical device pixel point back into the canonical `1920x1080` logical space.
    /// Returns `None` if the physical point lies inside the decorative pillarbox/letterbox border
    /// or if the effective viewport dimensions are zero.
    pub fn physical_to_logical(&self, pt: PhysicalPoint) -> Option<LogicalPoint> {
        if self.effective_width == 0 || self.effective_height == 0 {
            return None;
        }
        let x_end = self.offset_x.saturating_add(self.effective_width);
        let y_end = self.offset_y.saturating_add(self.effective_height);
        if pt.x < self.offset_x || pt.x > x_end || pt.y < self.offset_y || pt.y > y_end {
            return None;
        }
        let lx = ((pt.x - self.offset_x) as f32 / self.effective_width as f32) * LOGICAL_WIDTH;
        let ly = ((pt.y - self.offset_y) as f32 / self.effective_height as f32) * LOGICAL_HEIGHT;
        Some(LogicalPoint::new(lx, ly).clamp())
    }

    /// Maps a logical rectangle into physical pixel `(x, y, width, height)`.
    pub fn logical_rect_to_physical(&self, rect: LogicalRect) -> (u32, u32, u32, u32) {
        let tl = self.logical_to_physical(LogicalPoint::new(rect.x, rect.y));
        let br = self.logical_to_physical(LogicalPoint::new(rect.right(), rect.bottom()));
        (
            tl.x,
            tl.y,
            br.x.saturating_sub(tl.x).max(1),
            br.y.saturating_sub(tl.y).max(1),
        )
    }
}

macro_rules! define_id_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

define_id_type!(
    SessionId,
    "Unique identifier for an active multi-instance automation session."
);
define_id_type!(
    AccountProfileId,
    "Unique identifier isolating a game account profile in core-ledger."
);
define_id_type!(
    QuotaTokenId,
    "Unique identifier for a single-use Quota Token."
);
define_id_type!(
    ActionId,
    "Unique identifier for a pending high-tier confirmation action."
);

/// Game-agnostic instance record stored in `core-ledger`'s `assets` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetRecord {
    pub instance_uid: String,
    pub snapshot_id: String,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub container_id: String,
    pub asset_id: String,
    pub asset_category: String,
    pub rarity: u8,
    pub is_locked: bool,
    pub confidence: f32,
    pub grid_order_index: u32,
    pub attrs_json: serde_json::Value,
    pub captured_at: i64,
}

impl AssetRecord {
    /// Fail-Closed invariant: any locked, unknown, or low-confidence (`< 0.995`) asset
    /// MUST be treated as protected and excluded from destructive write plans.
    pub fn is_fail_closed_protected(&self) -> bool {
        self.is_locked
            || self.asset_id == UNKNOWN_ASSET_ID
            || self.confidence < FAIL_CLOSED_MIN_CONFIDENCE
    }
}

/// Static catalog metadata entry shared across accounts (from `asset_catalog`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub game_id: String,
    pub asset_id: String,
    pub asset_category: String,
    pub rarity: u8,
    pub display_name: String,
    pub icon_hash: String,
    pub hard_protected: bool,
    pub protection_reason: Option<String>,
    pub meta_json: serde_json::Value,
    pub pack_version: String,
}

/// Kind of plugin inside an `.epkg` package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    GameBase,
    Feature,
}

/// Wasmtime sandbox runtime limits declared in `manifest.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRuntimeConfig {
    pub entry_wasm: String,
    pub memory_limit_mb: u32,
    pub fuel_per_tick: u64,
}

/// Capability-based plugin permission declarations.
///
/// By constitutional design (`ipc-and-plugin-abi.md`), there is NO `unlock_asset`,
/// `raw_filesystem`, or `raw_network` capability in this struct.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPermissions {
    #[serde(default)]
    pub vision_read: bool,
    #[serde(default)]
    pub ledger_read: bool,
    #[serde(default)]
    pub ledger_submit_pending: bool,
    #[serde(default)]
    pub hal_guarded_input: bool,
}

/// Parsed representation of `.epkg`'s `manifest.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub schema_version: u32,
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub game_id: String,
    pub min_core_version: String,
    #[serde(default)]
    pub requires: Vec<String>,
    pub author: String,
    pub license: String,
    pub runtime: PluginRuntimeConfig,
    pub permissions: PluginPermissions,
}

/// Debug / inspection overlay box emitted alongside `event.frame_ready`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoiOverlayBox {
    pub rect: LogicalRect,
    pub label: String,
    pub color_rgba: u32,
    pub confidence: Option<f32>,
}

/// Visual recognition output for a single normalized grid cell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridCellSnapshot {
    pub cell_index: usize,
    pub row: usize,
    pub col: usize,
    pub bounds: LogicalRect,
    pub asset_id: String,
    pub rarity: u8,
    pub is_locked: bool,
    pub is_dimmed: bool,
    pub is_selected: bool,
    pub selection_order: Option<u32>,
    pub confidence: f32,
    pub attrs: serde_json::Value,
}

impl GridCellSnapshot {
    /// Fail-Closed constructor for an unrecognized or low-confidence cell.
    pub fn unknown(
        cell_index: usize,
        row: usize,
        col: usize,
        bounds: LogicalRect,
        confidence: f32,
    ) -> Self {
        Self {
            cell_index,
            row,
            col,
            bounds,
            asset_id: UNKNOWN_ASSET_ID.to_owned(),
            rarity: 0,
            is_locked: true,
            is_dimmed: false,
            is_selected: false,
            selection_order: None,
            confidence,
            attrs: serde_json::Value::Object(Default::default()),
        }
    }

    pub fn is_unknown(&self) -> bool {
        self.asset_id == UNKNOWN_ASSET_ID || self.confidence < FAIL_CLOSED_MIN_CONFIDENCE
    }
}

/// Full grid snapshot returned by `HostReadContext::capture_and_scan_grid`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridSnapshot {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<GridCellSnapshot>,
}

/// High-tier action category requiring explicit user confirmation on the dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum HighTierActionType {
    HighStarNpUpgrade,
    HighStarCeMlb,
    HighStarBurnOverflow,
    RareMaterialUse,
}

/// Pending high-tier action submitted by a plugin during read-only planning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingHighTierAction {
    pub action_id: Option<ActionId>,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub plugin_id: String,
    pub action_type: HighTierActionType,
    pub asset_id: String,
    pub planned_qty: u32,
    pub evidence_json: serde_json::Value,
    pub snapshot_guard_ids: Vec<String>,
}

/// Expected `(asset_id, qty)` item for Two-Stage Commit confirmation dialog 1:1 verification.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExpectedItem {
    pub asset_id: String,
    pub qty: u32,
}

/// Single step in a low-tier automatic execution plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedStep {
    pub step_id: String,
    pub description: String,
    pub payload: serde_json::Value,
}

/// Low-tier automatic plan output by `EphemerisPlugin::plan`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LowTierPlan {
    pub steps: Vec<PlannedStep>,
}

/// Combined read-only plan returned by `EphemerisPlugin::plan`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub low_tier: LowTierPlan,
    pub pending_high_tier: Vec<PendingHighTierAction>,
}

/// An approved step dispatched to `EphemerisPlugin::execute_step`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovedStep {
    pub step: PlannedStep,
    /// Present for high-tier confirmed actions and quota-guarded consumption steps.
    pub quota_token_id: Option<QuotaTokenId>,
    pub dry_run: bool,
}

/// Execution outcome of a single plugin step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StepOutcome {
    Completed {
        summary: String,
        processed_count: u32,
    },
    Skipped {
        reason: String,
    },
    PausedForManualConfirm {
        summary: String,
    },
}
