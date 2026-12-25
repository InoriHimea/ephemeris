//! Declarative Automation Task Script model, static safety validator, and built-in presets
//! (`FEAT-CORE-07`, `docs/specs/automation-script-spec.md`).

use serde::{Deserialize, Serialize};

/// Canonical schema version for declarative Ephemeris automation task scripts.
pub const SCRIPT_SCHEMA_VERSION: &str = "ephemeris.script.v1";
/// Extended schema version supporting cropped visual element assets, `if_condition`, `priority_loop`, and `ui_action`.
pub const SCRIPT_SCHEMA_VERSION_V2: &str = "ephemeris.script.v2";
/// Maximum number of top-level steps permitted in a single task script.
pub const MAX_SCRIPT_STEPS: usize = 64;
/// Maximum total AST step nodes permitted across nested `if_condition` / `priority_loop` blocks.
pub const MAX_TOTAL_SCRIPT_NODES: usize = 128;
/// Maximum control-flow nesting depth (`if_condition` / `priority_loop`).
pub const MAX_CONTROL_FLOW_DEPTH: usize = 3;
/// Hard upper bound on rounds in a single `priority_loop` step (prevents infinite loops).
pub const MAX_PRIORITY_LOOP_ROUNDS: u32 = 25;
/// Maximum conditions in one `if_condition` or `priority_loop` rule.
pub const MAX_CONDITIONS_PER_GROUP: usize = 8;
/// Maximum bounded wait duration per `wait` step (`30 seconds`).
pub const MAX_WAIT_STEP_MS: u64 = 30_000;
/// Hard upper bound on lock writes allowed in a single `auto_lock` step.
pub const MAX_LOCKS_PER_STEP: u32 = 100;

fn default_schema_version() -> String {
    SCRIPT_SCHEMA_VERSION.to_owned()
}
fn default_version() -> String {
    "1.0.0".to_owned()
}
fn default_game_id() -> String {
    "game-fgo-cn".to_owned()
}
fn default_true() -> bool {
    true
}
fn default_keep_five() -> u32 {
    5
}
fn default_keep_one() -> u32 {
    1
}
fn default_max_locks() -> u32 {
    30
}
fn default_auto_lock_pages() -> u32 {
    60
}
fn default_max_present_claims() -> u32 {
    50
}
fn default_max_fp_rolls() -> u32 {
    50
}
fn default_max_lottery_boxes() -> u32 {
    20
}
fn default_currency_per_box() -> u64 {
    600
}
fn default_max_battle_runs() -> u32 {
    5
}
fn default_ap_cost() -> u32 {
    40
}
fn default_min_score() -> f32 {
    0.62
}
fn default_tap_element_action() -> String {
    "tap_element".to_owned()
}
fn default_wait_appear_ms() -> u64 {
    3_000
}
fn default_post_delay_ms() -> u64 {
    850
}
fn default_max_loop_rounds() -> u32 {
    6
}
fn default_round_settle_ms() -> u64 {
    600
}
fn default_region_active_mode() -> String {
    "gold".to_owned()
}
fn default_ai_decision_mode() -> String {
    "branch".to_owned()
}
fn default_ai_on_unavailable() -> String {
    "abort".to_owned()
}

/// Serializable `1920x1080` logical rectangle for cropped script element assets & search windows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScriptRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ScriptRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_valid_1080p(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.x >= 0.0
            && self.y >= 0.0
            && self.width >= 8.0
            && self.height >= 8.0
            && (self.x + self.width) <= 1920.5
            && (self.y + self.height) <= 1080.5
    }
}

/// Cropped UI element asset metadata (and optional inline Base64 PNG for single-file sharing).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptElementAsset {
    pub id: String,
    pub name: String,
    #[serde(default = "default_game_id")]
    pub game_id: String,
    /// `"button"` | `"title_header"` | `"badge_indicator"` | `"price_guard"`
    pub kind: String,
    pub rect: ScriptRect,
    pub search_rect: ScriptRect,
    #[serde(default = "default_min_score")]
    pub min_score: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative_png_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_png_base64: Option<String>,
    #[serde(default)]
    pub in_forbidden_zone: bool,
    #[serde(default)]
    pub updated_at_ms: i64,
}

/// Boolean aggregation mode for a group of `VisualCondition`s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConditionMatchMode {
    #[default]
    All,
    Any,
}

/// Declarative visual judgment predicate evaluated against a normalized `1920x1080` game frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VisualCondition {
    /// Checks whether a cropped `GlyphTemplate` matches inside its search window.
    ElementPresent {
        element_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_score: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search_rect: Option<ScriptRect>,
        #[serde(default)]
        require_active_gold: bool,
        #[serde(default)]
        require_enabled: bool,
        #[serde(default)]
        negate: bool,
    },
    /// Checks whether a bright red notification badge is present in the element's or explicit rect.
    RedDotPresent {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<ScriptRect>,
        #[serde(default)]
        negate: bool,
    },
    /// Fail-Closed paid-currency check: `true` only when NO diamond price icon / paid gem cost row is detected.
    NoPaidDiamond {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<ScriptRect>,
    },
    /// Checks color/brightness state (`"gold"` | `"enabled"` | `"bright"` | `"dark"`) of a region.
    RegionActive {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<ScriptRect>,
        #[serde(default = "default_region_active_mode")]
        mode: String,
        #[serde(default)]
        negate: bool,
    },
    /// Multimodal VLM boolean judgment over the live `1920x1080` screen (and optional cropped element ROI).
    AiJudge {
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<String>,
        #[serde(default)]
        negate: bool,
    },
}

/// Ordered rule inside a bounded `PriorityLoop` block (e.g. `Claim -> Claimable Card -> Close X`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriorityRule {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub match_mode: ConditionMatchMode,
    pub conditions: Vec<VisualCondition>,
    pub steps: Vec<ScriptStep>,
    /// If `true`, exits the enclosing `PriorityLoop` right after executing `steps` once.
    #[serde(default)]
    pub break_after: bool,
}

/// Top-level versioned declarative automation task script (`FEAT-CORE-07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskScript {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    pub id: String,
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default = "default_game_id")]
    pub game_id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<ScriptElementAsset>,
    pub steps: Vec<ScriptStep>,
}

/// Typed, safety-bounded step primitives executable by `ephemerisd`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScriptStep {
    Navigate {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        container_id: String,
        asset_category: String,
    },
    ScanInventory {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        container_id: String,
        asset_category: String,
        #[serde(default = "default_true")]
        scroll: bool,
        #[serde(default = "default_true")]
        skip_materials: bool,
        #[serde(default = "default_true")]
        auto_navigate: bool,
        #[serde(default)]
        apply_in_game_filter: bool,
        /// `0` means dynamic capacity detection (`compute_dynamic_scan_max_pages`).
        #[serde(default)]
        max_pages: u32,
    },
    ComputeDuplicateStats {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_keep_five")]
        servant_keep_target: u32,
        #[serde(default = "default_keep_five")]
        ce_keep_target: u32,
        #[serde(default = "default_keep_one")]
        cc_keep_target: u32,
        #[serde(default)]
        categories: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_json_path: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output_csv_path: Option<String>,
    },
    PlanMaintenance {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        include_enhancer: bool,
        #[serde(default = "default_true")]
        include_seller: bool,
        #[serde(default = "default_true")]
        enqueue_high_tier: bool,
    },
    AutoLock {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        container_id: String,
        asset_category: String,
        #[serde(default = "default_keep_five")]
        servant_keep_target: u32,
        #[serde(default = "default_keep_five")]
        ce_keep_target: u32,
        /// Defaults to `true` (safe dry-run). Live write requires explicit confirmation.
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default = "default_max_locks")]
        max_locks_per_run: u32,
        #[serde(default = "default_auto_lock_pages")]
        max_pages: u32,
        #[serde(default = "default_true")]
        auto_navigate: bool,
        #[serde(default)]
        asset_ids_filter: Vec<String>,
    },
    MmDailyHarvest {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        /// Empty = all 9 Tier-1 daily harvest modules.
        #[serde(default)]
        tasks: Vec<String>,
        /// Defaults to `true` (safe trial-run dry preview).
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default)]
        only_when_red_dot_present: bool,
        #[serde(default = "default_keep_one")]
        max_fast_battle_runs: u32,
        #[serde(default)]
        max_tower_sweeps: u32,
        #[serde(default)]
        max_arena_battles: u32,
    },
    PresentBoxClaim {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default = "default_true")]
        claim_exp: bool,
        #[serde(default = "default_keep_five")]
        max_exp_stack_size: u32,
        #[serde(default = "default_true")]
        protect_saint_quartz_and_tickets: bool,
        #[serde(default = "default_max_present_claims")]
        max_claims_per_run: u32,
    },
    FpGachaPipeline {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default = "default_max_fp_rolls")]
        max_ten_rolls: u32,
        #[serde(default)]
        min_fp_reserve: u64,
        /// One of: `stop_only`, `ce_bomb_then_resume`, `burn_low_star_then_resume`, `ce_bomb_and_burn_then_resume`.
        #[serde(default)]
        overflow_handler: String,
        #[serde(default = "default_keep_five")]
        max_cleanup_cycles: u32,
    },
    LotteryOpen {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default = "default_currency_per_box")]
        currency_per_box: u64,
        #[serde(default = "default_keep_one")]
        current_box_index: u32,
        #[serde(default = "default_max_lottery_boxes")]
        max_boxes_per_run: u32,
        #[serde(default)]
        available_currency: u64,
    },
    BattleLoop {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default)]
        script_name: String,
        #[serde(default = "default_max_battle_runs")]
        max_runs: u32,
        #[serde(default = "default_ap_cost")]
        ap_cost_per_run: u32,
        /// Hard safety lock: MUST stay `false` (Saint Quartz AP refill is forbidden).
        #[serde(default)]
        allow_saint_quartz_refill: bool,
        /// One of: `none_natural_ap_only`, `cobalt_sapling`, `bronze_apple`, `silver_apple`, `gold_apple`.
        #[serde(default)]
        apple_kind: String,
        #[serde(default)]
        max_apples_per_run: u32,
    },
    Wait {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        ms: u64,
    },
    Note {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        message: String,
    },
    /// Visual element-driven UI action (`tap_element`, `tap_element_center`, `wait_element`, `tap_outside_dismiss`),
    /// strictly guarded by game forbidden zones and zero-paid-currency protection.
    UiAction {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default = "default_tap_element_action")]
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search_rect: Option<ScriptRect>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_score: Option<f32>,
        #[serde(default = "default_wait_appear_ms")]
        wait_appear_ms: u64,
        #[serde(default = "default_post_delay_ms")]
        post_delay_ms: u64,
        #[serde(default = "default_true")]
        optional: bool,
        #[serde(default)]
        require_enabled: bool,
        #[serde(default)]
        require_active_gold: bool,
        #[serde(default = "default_true")]
        protect_paid_currency: bool,
        /// When `true` and AI error-recovery is enabled in `ai_config.json`, consults the bounded
        /// AI advisor if the target element cannot be matched (e.g. unexpected popup obstruction).
        #[serde(default = "default_true")]
        ai_fallback_on_fail: bool,
    },
    /// Visual conditional branch (`if` / `else`) evaluated on a live normalized `1920x1080` frame.
    IfCondition {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default)]
        match_mode: ConditionMatchMode,
        conditions: Vec<VisualCondition>,
        #[serde(default)]
        then_steps: Vec<ScriptStep>,
        #[serde(default)]
        else_steps: Vec<ScriptStep>,
    },
    /// Bounded priority loop evaluating ordered rules each round (up to `max_rounds`) until a `break_after`
    /// rule fires or no rule matches (ideal for multi-day sign-in claim -> close X, row claims, etc.).
    PriorityLoop {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_max_loop_rounds")]
        max_rounds: u32,
        #[serde(default = "default_round_settle_ms")]
        round_settle_ms: u64,
        rules: Vec<PriorityRule>,
        /// When `true` and AI error-recovery is enabled, requests a bounded AI judgment if no rule
        /// matches on screen (e.g. dismissing an unfamiliar popup or confirming clean completion).
        #[serde(default = "default_true")]
        ai_fallback_when_stuck: bool,
    },
    /// Dynamic multimodal AI judgment / recovery node (`mode = "branch" | "assist_action"`).
    /// Every AI-suggested tap is gated by hard Rust forbidden-zone and zero-paid-currency guardrails.
    AiDecision {
        #[serde(default)]
        label: String,
        #[serde(default = "default_true")]
        enabled: bool,
        #[serde(default = "default_true")]
        dry_run: bool,
        #[serde(default = "default_ai_decision_mode")]
        mode: String,
        prompt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element_id: Option<String>,
        /// Fallback policy when AI is unconfigured/unreachable: `"abort"` (Fail-Closed) | `"no_branch"` | `"skip"`.
        #[serde(default = "default_ai_on_unavailable")]
        on_unavailable: String,
        #[serde(default)]
        yes_steps: Vec<ScriptStep>,
        #[serde(default)]
        no_steps: Vec<ScriptStep>,
        #[serde(default = "default_true")]
        protect_paid_currency: bool,
    },
}

impl TaskScript {
    /// Collects all unique `element_id` slugs referenced anywhere in `steps` (including nested blocks).
    pub fn referenced_element_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for step in &self.steps {
            collect_step_element_ids(step, &mut ids);
        }
        ids.sort();
        ids.dedup();
        ids
    }
}

fn collect_condition_element_id(cond: &VisualCondition, out: &mut Vec<String>) {
    match cond {
        VisualCondition::ElementPresent { element_id, .. } if !element_id.trim().is_empty() => {
            out.push(element_id.clone());
        }
        VisualCondition::RedDotPresent {
            element_id: Some(eid),
            ..
        }
        | VisualCondition::NoPaidDiamond {
            element_id: Some(eid),
            ..
        }
        | VisualCondition::RegionActive {
            element_id: Some(eid),
            ..
        }
        | VisualCondition::AiJudge {
            element_id: Some(eid),
            ..
        } if !eid.trim().is_empty() => {
            out.push(eid.clone());
        }
        _ => {}
    }
}

fn collect_step_element_ids(step: &ScriptStep, out: &mut Vec<String>) {
    match step {
        ScriptStep::UiAction {
            element_id: Some(eid),
            ..
        } if !eid.trim().is_empty() => {
            out.push(eid.clone());
        }
        ScriptStep::IfCondition {
            conditions,
            then_steps,
            else_steps,
            ..
        } => {
            for c in conditions {
                collect_condition_element_id(c, out);
            }
            for s in then_steps {
                collect_step_element_ids(s, out);
            }
            for s in else_steps {
                collect_step_element_ids(s, out);
            }
        }
        ScriptStep::PriorityLoop { rules, .. } => {
            for rule in rules {
                for c in &rule.conditions {
                    collect_condition_element_id(c, out);
                }
                for s in &rule.steps {
                    collect_step_element_ids(s, out);
                }
            }
        }
        ScriptStep::AiDecision {
            element_id,
            yes_steps,
            no_steps,
            ..
        } => {
            if let Some(eid) = element_id.as_deref().filter(|s| !s.trim().is_empty()) {
                out.push(eid.to_owned());
            }
            for s in yes_steps {
                collect_step_element_ids(s, out);
            }
            for s in no_steps {
                collect_step_element_ids(s, out);
            }
        }
        _ => {}
    }
}

impl ScriptStep {
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Navigate { .. } => "navigate",
            Self::ScanInventory { .. } => "scan_inventory",
            Self::ComputeDuplicateStats { .. } => "compute_duplicate_stats",
            Self::PlanMaintenance { .. } => "plan_maintenance",
            Self::AutoLock { .. } => "auto_lock",
            Self::MmDailyHarvest { .. } => "mm_daily_harvest",
            Self::PresentBoxClaim { .. } => "present_box_claim",
            Self::FpGachaPipeline { .. } => "fp_gacha_pipeline",
            Self::LotteryOpen { .. } => "lottery_open",
            Self::BattleLoop { .. } => "battle_loop",
            Self::Wait { .. } => "wait",
            Self::Note { .. } => "note",
            Self::UiAction { .. } => "ui_action",
            Self::IfCondition { .. } => "if_condition",
            Self::PriorityLoop { .. } => "priority_loop",
            Self::AiDecision { .. } => "ai_decision",
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Navigate { label, .. }
            | Self::ScanInventory { label, .. }
            | Self::ComputeDuplicateStats { label, .. }
            | Self::PlanMaintenance { label, .. }
            | Self::AutoLock { label, .. }
            | Self::MmDailyHarvest { label, .. }
            | Self::PresentBoxClaim { label, .. }
            | Self::FpGachaPipeline { label, .. }
            | Self::LotteryOpen { label, .. }
            | Self::BattleLoop { label, .. }
            | Self::Wait { label, .. }
            | Self::Note { label, .. }
            | Self::UiAction { label, .. }
            | Self::IfCondition { label, .. }
            | Self::PriorityLoop { label, .. }
            | Self::AiDecision { label, .. } => label,
        }
    }

    pub fn is_enabled(&self) -> bool {
        match self {
            Self::Navigate { enabled, .. }
            | Self::ScanInventory { enabled, .. }
            | Self::ComputeDuplicateStats { enabled, .. }
            | Self::PlanMaintenance { enabled, .. }
            | Self::AutoLock { enabled, .. }
            | Self::MmDailyHarvest { enabled, .. }
            | Self::PresentBoxClaim { enabled, .. }
            | Self::FpGachaPipeline { enabled, .. }
            | Self::LotteryOpen { enabled, .. }
            | Self::BattleLoop { enabled, .. }
            | Self::Wait { enabled, .. }
            | Self::Note { enabled, .. }
            | Self::UiAction { enabled, .. }
            | Self::IfCondition { enabled, .. }
            | Self::PriorityLoop { enabled, .. }
            | Self::AiDecision { enabled, .. } => *enabled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ValidationSeverity {
    Error,
    Warning,
}

impl ValidationSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptValidationIssue {
    pub severity: ValidationSeverity,
    pub step_index: Option<usize>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptValidationReport {
    pub valid: bool,
    pub schema_version: String,
    pub step_count: usize,
    pub requires_write_confirmation: bool,
    pub issues: Vec<ScriptValidationIssue>,
}

fn is_safe_slug(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn validate_condition(
    cond: &VisualCondition,
    step_idx: usize,
    issues: &mut Vec<ScriptValidationIssue>,
) {
    match cond {
        VisualCondition::ElementPresent {
            element_id,
            min_score,
            search_rect,
            ..
        } => {
            if !is_safe_slug(element_id) {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(step_idx),
                    code: "INVALID_ELEMENT_ID".into(),
                    message: format!("if 条件引用的 element_id `{element_id}` 非法"),
                });
            }
            if let Some(score) = min_score {
                if !(*score >= 0.40 && *score <= 0.99) {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_MIN_SCORE".into(),
                        message: format!("min_score={score} 必须在 0.40..=0.99 范围内"),
                    });
                }
            }
            if let Some(sr) = search_rect {
                if !sr.is_valid_1080p() {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_SEARCH_RECT".into(),
                        message: "search_rect 超出 1920x1080 逻辑视口或尺寸过小 (<8px)".into(),
                    });
                }
            }
        }
        VisualCondition::RedDotPresent {
            element_id, rect, ..
        }
        | VisualCondition::NoPaidDiamond {
            element_id, rect, ..
        } => {
            let has_elem = element_id.as_deref().is_some_and(|s| !s.trim().is_empty());
            if let Some(eid) = element_id {
                if !eid.trim().is_empty() && !is_safe_slug(eid) {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_ELEMENT_ID".into(),
                        message: format!("条件引用的 element_id `{eid}` 非法"),
                    });
                }
            }
            if let Some(r) = rect {
                if !r.is_valid_1080p() {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_CONDITION_RECT".into(),
                        message: "条件区域 rect 超出 1920x1080 逻辑视口或尺寸过小".into(),
                    });
                }
            }
            if matches!(cond, VisualCondition::RedDotPresent { .. }) && !has_elem && rect.is_none()
            {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(step_idx),
                    code: "MISSING_CONDITION_TARGET".into(),
                    message: "red_dot_present 条件必须指定 element_id 或 rect".into(),
                });
            }
        }
        VisualCondition::RegionActive {
            element_id,
            rect,
            mode,
            ..
        } => {
            let has_elem = element_id.as_deref().is_some_and(|s| !s.trim().is_empty());
            if let Some(eid) = element_id {
                if !eid.trim().is_empty() && !is_safe_slug(eid) {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_ELEMENT_ID".into(),
                        message: format!("region_active 引用的 element_id `{eid}` 非法"),
                    });
                }
            }
            if let Some(r) = rect {
                if !r.is_valid_1080p() {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_CONDITION_RECT".into(),
                        message: "region_active 区域 rect 超出 1920x1080 逻辑视口或尺寸过小".into(),
                    });
                }
            }
            if !has_elem && rect.is_none() {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(step_idx),
                    code: "MISSING_CONDITION_TARGET".into(),
                    message: "region_active 条件必须指定 element_id 或 rect".into(),
                });
            }
            if !matches!(mode.as_str(), "gold" | "enabled" | "bright" | "dark") {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(step_idx),
                    code: "INVALID_REGION_MODE".into(),
                    message: format!("region_active 不支持的判定模式 `{mode}`"),
                });
            }
        }
        VisualCondition::AiJudge {
            prompt, element_id, ..
        } => {
            if prompt.trim().is_empty() || prompt.chars().count() > 600 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(step_idx),
                    code: "INVALID_AI_PROMPT".into(),
                    message: "ai_judge 的判断提示词长度须在 1..=600 字之间".into(),
                });
            }
            if let Some(eid) = element_id.as_deref().filter(|s| !s.trim().is_empty()) {
                if !is_safe_slug(eid) {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(step_idx),
                        code: "INVALID_ELEMENT_ID".into(),
                        message: format!("ai_judge 引用的 element_id `{eid}` 非法"),
                    });
                }
            }
        }
    }
}

/// Validates a `TaskScript` for syntax, bounds, path safety, and Ephemeris security guardrails.
pub fn validate_script(script: &TaskScript) -> ScriptValidationReport {
    let mut issues = Vec::new();
    let mut requires_write_confirmation = false;

    if script.schema_version != SCRIPT_SCHEMA_VERSION
        && script.schema_version != SCRIPT_SCHEMA_VERSION_V2
    {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "INVALID_SCHEMA_VERSION".into(),
            message: format!(
                "不支持的 schema_version `{}`，应为 `{SCRIPT_SCHEMA_VERSION}` 或 `{SCRIPT_SCHEMA_VERSION_V2}`",
                script.schema_version
            ),
        });
    }

    if !is_safe_slug(&script.id) {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "INVALID_SCRIPT_ID".into(),
            message: "脚本 id 必须为 1..=64 位小写字母、数字、`-` 或 `_`".into(),
        });
    }

    for elem in &script.elements {
        if !is_safe_slug(&elem.id) {
            issues.push(ScriptValidationIssue {
                severity: ValidationSeverity::Error,
                step_index: None,
                code: "INVALID_ELEMENT_ASSET_ID".into(),
                message: format!("素材元素 id `{}` 非法（仅允许小写字母/数字/-/_）", elem.id),
            });
        }
        if !matches!(
            elem.kind.as_str(),
            "button" | "title_header" | "badge_indicator" | "price_guard"
        ) {
            issues.push(ScriptValidationIssue {
                severity: ValidationSeverity::Error,
                step_index: None,
                code: "INVALID_ELEMENT_KIND".into(),
                message: format!("素材元素 `{}` 的类型 `{}` 不受支持", elem.id, elem.kind),
            });
        }
        if !elem.rect.is_valid_1080p() || !elem.search_rect.is_valid_1080p() {
            issues.push(ScriptValidationIssue {
                severity: ValidationSeverity::Error,
                step_index: None,
                code: "INVALID_ELEMENT_RECT".into(),
                message: format!("素材元素 `{}` 的裁剪框超出 1920x1080 或尺寸过小", elem.id),
            });
        }
        if !(0.40..=0.99).contains(&elem.min_score) {
            issues.push(ScriptValidationIssue {
                severity: ValidationSeverity::Error,
                step_index: None,
                code: "INVALID_ELEMENT_MIN_SCORE".into(),
                message: format!("素材元素 `{}` 的 min_score 须在 0.40..=0.99 之间", elem.id),
            });
        }
        if let Some(rel) = &elem.relative_png_path {
            if rel.contains("..")
                || rel.starts_with('/')
                || rel.starts_with('\\')
                || rel.contains(':')
            {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: None,
                    code: "UNSAFE_ELEMENT_PATH".into(),
                    message: format!("素材元素 `{}` 包含不安全的相对路径 `{rel}`", elem.id),
                });
            }
        }
        if let Some(b64) = &elem.inline_png_base64 {
            if b64.len() > 512 * 1024 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: None,
                    code: "ELEMENT_PAYLOAD_TOO_LARGE".into(),
                    message: format!("素材元素 `{}` 内嵌 PNG Base64 超过 512KB 上限", elem.id),
                });
            }
        }
    }

    if script.name.trim().is_empty() {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "EMPTY_SCRIPT_NAME".into(),
            message: "脚本名称不能为空".into(),
        });
    }

    if script.steps.is_empty() {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "EMPTY_STEPS".into(),
            message: "脚本至少需要包含 1 个步骤".into(),
        });
    } else if script.steps.len() > MAX_SCRIPT_STEPS {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "TOO_MANY_STEPS".into(),
            message: format!(
                "脚本步骤数 {} 超过上限 {MAX_SCRIPT_STEPS}",
                script.steps.len()
            ),
        });
    }

    let mut total_nodes = 0usize;
    for (idx, step) in script.steps.iter().enumerate() {
        validate_step_node(
            script,
            step,
            idx,
            0,
            true,
            &mut total_nodes,
            &mut requires_write_confirmation,
            &mut issues,
        );
    }
    if total_nodes > MAX_TOTAL_SCRIPT_NODES {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "TOO_MANY_TOTAL_NODES".into(),
            message: format!(
                "包含嵌套分支/循环后的总步骤节点数 {total_nodes} 超过上限 {MAX_TOTAL_SCRIPT_NODES}"
            ),
        });
    }

    let valid = !issues
        .iter()
        .any(|i| i.severity == ValidationSeverity::Error);

    ScriptValidationReport {
        valid,
        schema_version: script.schema_version.clone(),
        step_count: script.steps.len(),
        requires_write_confirmation,
        issues,
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_step_node(
    script: &TaskScript,
    step: &ScriptStep,
    idx: usize,
    depth: usize,
    parent_enabled: bool,
    total_nodes: &mut usize,
    requires_write_confirmation: &mut bool,
    issues: &mut Vec<ScriptValidationIssue>,
) {
    *total_nodes += 1;
    if depth > MAX_CONTROL_FLOW_DEPTH {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: Some(idx),
            code: "CONTROL_FLOW_DEPTH_EXCEEDED".into(),
            message: format!("If / 优先级循环嵌套深度超过安全上限 {MAX_CONTROL_FLOW_DEPTH}"),
        });
        return;
    }

    let valid_container = |c: &str| matches!(c, "inventory" | "second_archive" | "all");
    let valid_category =
        |c: &str| matches!(c, "servant" | "craft_essence" | "command_code" | "all");
    let eff_enabled = parent_enabled && step.is_enabled();

    match step {
        ScriptStep::Navigate {
            container_id,
            asset_category,
            ..
        } => {
            if !matches!(container_id.as_str(), "inventory" | "second_archive") {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CONTAINER".into(),
                    message: format!("navigate 不支持的容器 `{container_id}`"),
                });
            }
            if !matches!(
                asset_category.as_str(),
                "servant" | "craft_essence" | "command_code"
            ) {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CATEGORY".into(),
                    message: format!("navigate 不支持的分类 `{asset_category}`"),
                });
            }
            if container_id == "second_archive" && asset_category == "command_code" {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_SECOND_ARCHIVE_TAB".into(),
                    message: "灵基保管室不存在「指令纹章」页签".into(),
                });
            }
        }
        ScriptStep::ScanInventory {
            container_id,
            asset_category,
            max_pages,
            ..
        } => {
            if !valid_container(container_id) {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CONTAINER".into(),
                    message: format!("scan_inventory 不支持的容器 `{container_id}`"),
                });
            }
            if !valid_category(asset_category) {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CATEGORY".into(),
                    message: format!("scan_inventory 不支持的分类 `{asset_category}`"),
                });
            }
            if *max_pages > 2000 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "MAX_PAGES_EXCEEDED".into(),
                    message: format!("max_pages={} 超过安全上限 2000", max_pages),
                });
            }
        }
        ScriptStep::ComputeDuplicateStats {
            servant_keep_target,
            ce_keep_target,
            cc_keep_target,
            ..
        } => {
            if *servant_keep_target == 0 || *ce_keep_target == 0 || *cc_keep_target == 0 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_KEEP_TARGET".into(),
                    message: "保留水位必须 ≥ 1".into(),
                });
            }
        }
        ScriptStep::PlanMaintenance { .. } => {}
        ScriptStep::AutoLock {
            container_id,
            asset_category,
            dry_run,
            max_locks_per_run,
            ..
        } => {
            if !matches!(container_id.as_str(), "inventory" | "second_archive") {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CONTAINER".into(),
                    message: format!("auto_lock 必须指定明确容器，不支持 `{container_id}`"),
                });
            }
            if !matches!(asset_category.as_str(), "servant" | "craft_essence") {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CATEGORY".into(),
                    message: format!(
                        "auto_lock 当前仅支持 `servant` 或 `craft_essence`，不支持 `{asset_category}`"
                    ),
                });
            }
            if *max_locks_per_run == 0 || *max_locks_per_run > MAX_LOCKS_PER_STEP {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_MAX_LOCKS".into(),
                    message: format!("max_locks_per_run 必须在 1..={MAX_LOCKS_PER_STEP} 范围内"),
                });
            }
            if eff_enabled && !*dry_run {
                *requires_write_confirmation = true;
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Warning,
                    step_index: Some(idx),
                    code: "WRITE_ACTION_REQUIRES_CONFIRMATION".into(),
                    message: "该步骤将执行实机按需加锁（只加锁绝不解锁），执行前须二次确认并强制走 0.995/0.015 与卡框存在护栏".into(),
                });
            }
        }
        ScriptStep::MmDailyHarvest {
            dry_run,
            max_fast_battle_runs,
            max_tower_sweeps,
            max_arena_battles,
            ..
        } => {
            if *max_fast_battle_runs > 1 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "MM_FAST_BATTLE_EXCEEDS_FREE_CAP".into(),
                    message: "MementoMori 免費高速戰鬥上限為 1（嚴禁自動消耗鑽石）".into(),
                });
            }
            if *max_tower_sweeps > 3 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "MM_TOWER_SWEEP_CAP_EXCEEDED".into(),
                    message: "無窮之塔每日免費掃蕩次數上限為 3".into(),
                });
            }
            if *max_arena_battles > 5 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "MM_ARENA_BATTLE_CAP_EXCEEDED".into(),
                    message: "競技場每日免費挑戰次數上限為 5".into(),
                });
            }
            if eff_enabled && !*dry_run {
                *requires_write_confirmation = true;
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Warning,
                    step_index: Some(idx),
                    code: "MM_LIVE_HARVEST_REQUIRES_CONFIRMATION".into(),
                    message:
                        "該步驟將在 MuMu 12 上執行 MementoMori 實機收菜點擊（零花鑽護欄已強制開啟）"
                            .into(),
                });
            }
        }
        ScriptStep::PresentBoxClaim {
            dry_run,
            max_claims_per_run,
            protect_saint_quartz_and_tickets,
            ..
        } => {
            if *max_claims_per_run == 0 || *max_claims_per_run > 200 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_PRESENT_BOX_CLAIMS".into(),
                    message: "present_box_claim 的 max_claims_per_run 须在 1..=200 之间".into(),
                });
            }
            if eff_enabled && !*protect_saint_quartz_and_tickets {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Warning,
                    step_index: Some(idx),
                    code: "PRESENT_BOX_QUARTZ_UNPROTECTED".into(),
                    message: "已关闭圣晶石/呼符留存保护，礼物箱中的圣晶石与呼符可能被一并领取"
                        .into(),
                });
            }
            if eff_enabled && !*dry_run {
                *requires_write_confirmation = true;
            }
        }
        ScriptStep::FpGachaPipeline {
            dry_run,
            max_ten_rolls,
            max_cleanup_cycles,
            ..
        } => {
            if *max_ten_rolls == 0 || *max_ten_rolls > 500 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_FP_TEN_ROLLS".into(),
                    message: "fp_gacha_pipeline 的 max_ten_rolls 须在 1..=500 之间".into(),
                });
            }
            if *max_cleanup_cycles > 25 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CLEANUP_CYCLES".into(),
                    message: "fp_gacha_pipeline 的 max_cleanup_cycles 上限为 25".into(),
                });
            }
            if eff_enabled && !*dry_run {
                *requires_write_confirmation = true;
            }
        }
        ScriptStep::LotteryOpen {
            dry_run,
            currency_per_box,
            max_boxes_per_run,
            ..
        } => {
            if *currency_per_box < 100 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_LOTTERY_CURRENCY".into(),
                    message: "lottery_open 的 currency_per_box 不能小于 100".into(),
                });
            }
            if *max_boxes_per_run == 0 || *max_boxes_per_run > 200 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_LOTTERY_BOXES".into(),
                    message: "lottery_open 的 max_boxes_per_run 须在 1..=200 之间".into(),
                });
            }
            if eff_enabled && !*dry_run {
                *requires_write_confirmation = true;
            }
        }
        ScriptStep::BattleLoop {
            dry_run,
            max_runs,
            ap_cost_per_run,
            allow_saint_quartz_refill,
            max_apples_per_run,
            ..
        } => {
            if *allow_saint_quartz_refill {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "QUARTZ_AP_REFILL_FORBIDDEN".into(),
                    message: "安全拦截：battle_loop 严禁启用圣晶石回体（allow_saint_quartz_refill 必须为 false）".into(),
                });
            }
            if *max_runs == 0 || *max_runs > 100 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_BATTLE_RUNS".into(),
                    message: "battle_loop 的 max_runs 须在 1..=100 之间".into(),
                });
            }
            if *ap_cost_per_run == 0 || *ap_cost_per_run > 120 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_BATTLE_AP_COST".into(),
                    message: "battle_loop 的 ap_cost_per_run 须在 1..=120 之间".into(),
                });
            }
            if *max_apples_per_run > 50 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_APPLE_QUOTA".into(),
                    message: "battle_loop 的 max_apples_per_run 上限为 50".into(),
                });
            }
            if eff_enabled && !*dry_run {
                *requires_write_confirmation = true;
            }
        }
        ScriptStep::Wait { ms, .. } => {
            if *ms > MAX_WAIT_STEP_MS {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "WAIT_TOO_LONG".into(),
                    message: format!("wait 步长 {ms}ms 超过上限 {MAX_WAIT_STEP_MS}ms"),
                });
            }
        }
        ScriptStep::Note { .. } => {}
        ScriptStep::UiAction {
            dry_run,
            action,
            element_id,
            search_rect,
            min_score,
            wait_appear_ms,
            post_delay_ms,
            protect_paid_currency,
            ..
        } => {
            if !*protect_paid_currency {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "PAID_CURRENCY_GUARD_REQUIRED".into(),
                    message: "安全拦截：ui_action 严禁关闭付费货币/钻石护栏（protect_paid_currency 必须为 true）".into(),
                });
            }
            if !matches!(
                action.as_str(),
                "tap_element" | "tap_element_center" | "wait_element" | "tap_outside_dismiss"
            ) {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_UI_ACTION".into(),
                    message: format!("不支持的 ui_action 动作 `{action}`"),
                });
            }
            if matches!(
                action.as_str(),
                "tap_element" | "tap_element_center" | "wait_element"
            ) {
                match element_id.as_deref() {
                    Some(eid) if is_safe_slug(eid) => {
                        if matches!(action.as_str(), "tap_element" | "tap_element_center")
                            && script
                                .elements
                                .iter()
                                .any(|e| e.id == eid && e.in_forbidden_zone)
                        {
                            issues.push(ScriptValidationIssue {
                                severity: ValidationSeverity::Error,
                                step_index: Some(idx),
                                code: "FORBIDDEN_ZONE_ELEMENT_TAP".into(),
                                message: format!(
                                    "安全拦截：元素 `{eid}` 位于游戏付费/抽卡/解锁禁区内，禁止用于点击动作"
                                ),
                            });
                        }
                    }
                    _ => {
                        issues.push(ScriptValidationIssue {
                            severity: ValidationSeverity::Error,
                            step_index: Some(idx),
                            code: "MISSING_OR_INVALID_ELEMENT_ID".into(),
                            message: format!(
                                "ui_action `{action}` 必须关联有效的裁剪元素 element_id"
                            ),
                        });
                    }
                }
            }
            if let Some(sr) = search_rect {
                if !sr.is_valid_1080p() {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(idx),
                        code: "INVALID_SEARCH_RECT".into(),
                        message: "ui_action 的 search_rect 超出 1920x1080 或尺寸过小".into(),
                    });
                }
            }
            if let Some(score) = min_score {
                if !(*score >= 0.40 && *score <= 0.99) {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(idx),
                        code: "INVALID_MIN_SCORE".into(),
                        message: format!("ui_action 的 min_score={score} 必须在 0.40..=0.99 之间"),
                    });
                }
            }
            if *wait_appear_ms > 15_000 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "WAIT_APPEAR_TOO_LONG".into(),
                    message: format!("wait_appear_ms={wait_appear_ms} 超过上限 15000ms"),
                });
            }
            if *post_delay_ms > 10_000 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "POST_DELAY_TOO_LONG".into(),
                    message: format!("post_delay_ms={post_delay_ms} 超过上限 10000ms"),
                });
            }
            if eff_enabled && !*dry_run && action != "wait_element" {
                *requires_write_confirmation = true;
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Warning,
                    step_index: Some(idx),
                    code: "UI_ACTION_LIVE_TAP_CONFIRMATION".into(),
                    message:
                        "该步骤将在实机上执行受禁区与零花钻护栏保护的元素点击，执行前需二次确认"
                            .into(),
                });
            }
        }
        ScriptStep::IfCondition {
            conditions,
            then_steps,
            else_steps,
            ..
        } => {
            if conditions.is_empty() || conditions.len() > MAX_CONDITIONS_PER_GROUP {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_CONDITION_COUNT".into(),
                    message: format!(
                        "if_condition 的条件数量须在 1..={MAX_CONDITIONS_PER_GROUP} 之间"
                    ),
                });
            }
            for c in conditions {
                validate_condition(c, idx, issues);
            }
            if then_steps.is_empty() && else_steps.is_empty() {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "EMPTY_IF_BRANCHES".into(),
                    message: "if_condition 的 then_steps 与 else_steps 不能同时为空".into(),
                });
            }
            for sub in then_steps {
                validate_step_node(
                    script,
                    sub,
                    idx,
                    depth + 1,
                    eff_enabled,
                    total_nodes,
                    requires_write_confirmation,
                    issues,
                );
            }
            for sub in else_steps {
                validate_step_node(
                    script,
                    sub,
                    idx,
                    depth + 1,
                    eff_enabled,
                    total_nodes,
                    requires_write_confirmation,
                    issues,
                );
            }
        }
        ScriptStep::PriorityLoop {
            max_rounds,
            round_settle_ms,
            rules,
            ..
        } => {
            if *max_rounds == 0 || *max_rounds > MAX_PRIORITY_LOOP_ROUNDS {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_PRIORITY_LOOP_ROUNDS".into(),
                    message: format!(
                        "priority_loop 的 max_rounds 须在 1..={MAX_PRIORITY_LOOP_ROUNDS} 之间（防死循环硬上限）"
                    ),
                });
            }
            if !(100..=5_000).contains(round_settle_ms) {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_ROUND_SETTLE_MS".into(),
                    message: "priority_loop 的 round_settle_ms 须在 100..=5000ms 之间".into(),
                });
            }
            if rules.is_empty() || rules.len() > 8 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_PRIORITY_RULE_COUNT".into(),
                    message: "priority_loop 的优先级规则数须在 1..=8 之间".into(),
                });
            }
            for rule in rules {
                if rule.conditions.is_empty() || rule.conditions.len() > MAX_CONDITIONS_PER_GROUP {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(idx),
                        code: "INVALID_CONDITION_COUNT".into(),
                        message: format!(
                            "优先级规则的条件数量须在 1..={MAX_CONDITIONS_PER_GROUP} 之间"
                        ),
                    });
                }
                for c in &rule.conditions {
                    validate_condition(c, idx, issues);
                }
                if rule.steps.is_empty() || rule.steps.len() > 16 {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(idx),
                        code: "INVALID_RULE_STEPS".into(),
                        message: "优先级规则的子动作数须在 1..=16 之间".into(),
                    });
                }
                for sub in &rule.steps {
                    validate_step_node(
                        script,
                        sub,
                        idx,
                        depth + 1,
                        eff_enabled,
                        total_nodes,
                        requires_write_confirmation,
                        issues,
                    );
                }
            }
        }
        ScriptStep::AiDecision {
            dry_run,
            mode,
            prompt,
            element_id,
            on_unavailable,
            yes_steps,
            no_steps,
            protect_paid_currency,
            ..
        } => {
            if !*protect_paid_currency {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "PAID_CURRENCY_GUARD_REQUIRED".into(),
                    message: "安全拦截：ai_decision 严禁关闭付费货币护栏（protect_paid_currency 必须为 true）".into(),
                });
            }
            if !matches!(mode.as_str(), "branch" | "assist_action") {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_AI_DECISION_MODE".into(),
                    message: format!(
                        "ai_decision 不支持的模式 `{mode}`（仅支持 branch / assist_action）"
                    ),
                });
            }
            if prompt.trim().is_empty() || prompt.chars().count() > 600 {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_AI_PROMPT".into(),
                    message: "ai_decision 的判断提示词长度须在 1..=600 字之间".into(),
                });
            }
            if let Some(eid) = element_id.as_deref().filter(|s| !s.trim().is_empty()) {
                if !is_safe_slug(eid) {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Error,
                        step_index: Some(idx),
                        code: "INVALID_ELEMENT_ID".into(),
                        message: format!("ai_decision 引用的 element_id `{eid}` 非法"),
                    });
                }
            }
            if !matches!(on_unavailable.as_str(), "abort" | "no_branch" | "skip") {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "INVALID_AI_FALLBACK_POLICY".into(),
                    message: format!("ai_decision 不支持的降级策略 `{on_unavailable}`"),
                });
            }
            if mode == "branch" && yes_steps.is_empty() && no_steps.is_empty() {
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Error,
                    step_index: Some(idx),
                    code: "EMPTY_AI_DECISION_BRANCHES".into(),
                    message: "ai_decision (branch 模式) 的 yes_steps 与 no_steps 不能同时为空"
                        .into(),
                });
            }
            if eff_enabled && mode == "assist_action" && !*dry_run {
                *requires_write_confirmation = true;
                issues.push(ScriptValidationIssue {
                    severity: ValidationSeverity::Warning,
                    step_index: Some(idx),
                    code: "AI_ASSIST_ACTION_CONFIRMATION".into(),
                    message: "该 AI 动态节点将在实机上执行受禁区与零花钻护栏把关的单步解困动作，执行前需二次确认".into(),
                });
            }
            for sub in yes_steps {
                validate_step_node(
                    script,
                    sub,
                    idx,
                    depth + 1,
                    eff_enabled,
                    total_nodes,
                    requires_write_confirmation,
                    issues,
                );
            }
            for sub in no_steps {
                validate_step_node(
                    script,
                    sub,
                    idx,
                    depth + 1,
                    eff_enabled,
                    total_nodes,
                    requires_write_confirmation,
                    issues,
                );
            }
        }
    }
}

/// Returns built-in official FGO CN automation task scripts seeded into `~/.ephemeris/scripts/`.
pub fn builtin_fgo_cn_scripts() -> Vec<TaskScript> {
    vec![
        TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION.to_owned(),
            id: "fgo-cn-full-audit".to_owned(),
            name: "FGO 国服全仓盘点 + 重复统计".to_owned(),
            version: "1.0.0".to_owned(),
            game_id: "game-fgo-cn".to_owned(),
            description: "依次执行现行所持（从者/礼装/纹章）与灵基保管室（从者/礼装）5 阶段只读盘点，并在最后生成 FEAT-FGO-15 重复数量与未锁异常报告。".to_owned(),
            builtin: true,
            elements: vec![],
            steps: vec![
                ScriptStep::ScanInventory {
                    label: "现行所持 · 仅从者".to_owned(),
                    enabled: true,
                    container_id: "inventory".to_owned(),
                    asset_category: "servant".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: true,
                    max_pages: 0,
                },
                ScriptStep::ScanInventory {
                    label: "现行所持 · 概念礼装".to_owned(),
                    enabled: true,
                    container_id: "inventory".to_owned(),
                    asset_category: "craft_essence".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: false,
                    max_pages: 0,
                },
                ScriptStep::ScanInventory {
                    label: "现行所持 · 指令纹章".to_owned(),
                    enabled: true,
                    container_id: "inventory".to_owned(),
                    asset_category: "command_code".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: false,
                    max_pages: 0,
                },
                ScriptStep::ScanInventory {
                    label: "灵基保管室 · 仅从者".to_owned(),
                    enabled: true,
                    container_id: "second_archive".to_owned(),
                    asset_category: "servant".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: true,
                    max_pages: 0,
                },
                ScriptStep::ScanInventory {
                    label: "灵基保管室 · 概念礼装".to_owned(),
                    enabled: true,
                    container_id: "second_archive".to_owned(),
                    asset_category: "craft_essence".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: false,
                    max_pages: 0,
                },
                ScriptStep::ComputeDuplicateStats {
                    label: "生成双仓重复统计与未锁异常清单".to_owned(),
                    enabled: true,
                    servant_keep_target: 5,
                    ce_keep_target: 5,
                    cc_keep_target: 1,
                    categories: vec!["servant".to_owned(), "craft_essence".to_owned()],
                    output_json_path: None,
                    output_csv_path: None,
                },
            ],
        },
        TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION.to_owned(),
            id: "fgo-cn-servants-only-scan".to_owned(),
            name: "FGO 双仓仅从者快速盘点".to_owned(),
            version: "1.0.0".to_owned(),
            game_id: "game-fgo-cn".to_owned(),
            description: "启用游戏内「仅从者」筛选，快速盘点现行所持与灵基保管室从者并核对未锁异常。".to_owned(),
            builtin: true,
            elements: vec![],
            steps: vec![
                ScriptStep::ScanInventory {
                    label: "现行所持 · 仅从者".to_owned(),
                    enabled: true,
                    container_id: "inventory".to_owned(),
                    asset_category: "servant".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: true,
                    max_pages: 0,
                },
                ScriptStep::ScanInventory {
                    label: "灵基保管室 · 仅从者".to_owned(),
                    enabled: true,
                    container_id: "second_archive".to_owned(),
                    asset_category: "servant".to_owned(),
                    scroll: true,
                    skip_materials: true,
                    auto_navigate: true,
                    apply_in_game_filter: true,
                    max_pages: 0,
                },
                ScriptStep::ComputeDuplicateStats {
                    label: "从者重复统计与未锁检查".to_owned(),
                    enabled: true,
                    servant_keep_target: 5,
                    ce_keep_target: 5,
                    cc_keep_target: 1,
                    categories: vec!["servant".to_owned()],
                    output_json_path: None,
                    output_csv_path: None,
                },
            ],
        },
        TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION.to_owned(),
            id: "fgo-cn-safe-lock-dryrun".to_owned(),
            name: "按需加锁安全演练（Dry-Run）".to_owned(),
            version: "1.0.0".to_owned(),
            game_id: "game-fgo-cn".to_owned(),
            description: "基于当前双仓账本计算应保留但未锁定的从者，并在现行所持执行 Dry-Run 加锁演练（零写入触控、生成带框选证据截图与审计日志）。".to_owned(),
            builtin: true,
            elements: vec![],
            steps: vec![
                ScriptStep::ComputeDuplicateStats {
                    label: "核算应补锁候选".to_owned(),
                    enabled: true,
                    servant_keep_target: 5,
                    ce_keep_target: 5,
                    cc_keep_target: 1,
                    categories: vec!["servant".to_owned()],
                    output_json_path: None,
                    output_csv_path: None,
                },
                ScriptStep::AutoLock {
                    label: "现行所持从者 · Dry-Run 按需加锁".to_owned(),
                    enabled: true,
                    container_id: "inventory".to_owned(),
                    asset_category: "servant".to_owned(),
                    servant_keep_target: 5,
                    ce_keep_target: 5,
                    dry_run: true,
                    max_locks_per_run: 30,
                    max_pages: 60,
                    auto_navigate: true,
                    asset_ids_filter: vec![],
                },
            ],
        },
        TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION.to_owned(),
            id: "fgo-cn-fp-gacha-cleanup-dryrun".to_owned(),
            name: "FGO 友情池连抽 + 满仓搓丸子/变还一条龙（Dry-Run）".to_owned(),
            version: "1.0.0".to_owned(),
            game_id: "game-fgo-cn".to_owned(),
            description: "先规划友情池连续 10 连与满仓搓丸子/一级低星变还循环（硬锁定友情池、硬保护友情稀有从者），随后衔接双仓维护计划核算。".to_owned(),
            builtin: true,
            elements: vec![],
            steps: vec![
                ScriptStep::FpGachaPipeline {
                    label: "友情池 50 次 10 连 + 满仓搓丸子/变还规划（Dry-Run）".to_owned(),
                    enabled: true,
                    dry_run: true,
                    max_ten_rolls: 50,
                    min_fp_reserve: 0,
                    overflow_handler: "ce_bomb_and_burn_then_resume".to_owned(),
                    max_cleanup_cycles: 5,
                },
                ScriptStep::PlanMaintenance {
                    label: "衔接核算一级自动强化/变还与二级高阶待办".to_owned(),
                    enabled: true,
                    include_enhancer: true,
                    include_seller: true,
                    enqueue_high_tier: false,
                },
            ],
        },
        TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION.to_owned(),
            id: "fgo-cn-lottery-and-present-box-dryrun".to_owned(),
            name: "FGO 无限池抽箱 + 礼物箱条件清理 + 3T 周回演练（Dry-Run）".to_owned(),
            version: "1.0.0".to_owned(),
            game_id: "game-fgo-cn".to_owned(),
            description: "演练 3T 周回战斗脚本（严禁圣晶石回体）、无限池自动抽箱（礼物箱水位护栏）与礼物箱条件领取（保护圣晶石与大包种火）。".to_owned(),
            builtin: true,
            elements: vec![],
            steps: vec![
                ScriptStep::BattleLoop {
                    label: "标准 3T 周回战斗脚本预演（仅自然体力）".to_owned(),
                    enabled: true,
                    dry_run: true,
                    script_name: "标准 3T 周回模板".to_owned(),
                    max_runs: 3,
                    ap_cost_per_run: 40,
                    allow_saint_quartz_refill: false,
                    apple_kind: "none_natural_ap_only".to_owned(),
                    max_apples_per_run: 0,
                },
                ScriptStep::LotteryOpen {
                    label: "无限池自动抽箱规划（第 1~10 箱）".to_owned(),
                    enabled: true,
                    dry_run: true,
                    currency_per_box: 600,
                    current_box_index: 1,
                    max_boxes_per_run: 10,
                    available_currency: 6_000,
                },
                ScriptStep::PresentBoxClaim {
                    label: "礼物箱条件领取（种火≤4、保护圣晶石/呼符）".to_owned(),
                    enabled: true,
                    dry_run: true,
                    claim_exp: true,
                    max_exp_stack_size: 4,
                    protect_saint_quartz_and_tickets: true,
                    max_claims_per_run: 50,
                },
            ],
        },
        TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION.to_owned(),
            id: "mm-global-tw-daily-harvest-dryrun".to_owned(),
            name: "MementoMori（國際服・繁中）每日收菜試運行".to_owned(),
            version: "1.0.0".to_owned(),
            game_id: "game-mementomori".to_owned(),
            description: "在 MuMu 12 橫屏 1920x1080 上預演 MementoMori 9 項無損日常收菜（自動戰鬥領獎、免費高速戰鬥、禮物箱、好友點、公會簽到與討伐、祈願之泉、無窮之塔、競技場與每日任務），嚴禁花鑽與抽卡誤觸。".to_owned(),
            builtin: true,
            elements: vec![],
            steps: vec![
                ScriptStep::MmDailyHarvest {
                    label: "MementoMori 全套日常收菜（Dry-Run 試運行）".to_owned(),
                    enabled: true,
                    tasks: vec![],
                    dry_run: true,
                    only_when_red_dot_present: false,
                    max_fast_battle_runs: 1,
                    max_tower_sweeps: 3,
                    max_arena_battles: 5,
                },
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_scripts_pass_validation_without_write_confirmation() {
        for script in builtin_fgo_cn_scripts() {
            let report = validate_script(&script);
            assert!(
                report.valid,
                "builtin script {} failed validation: {:?}",
                script.id, report.issues
            );
            assert!(
                !report.requires_write_confirmation,
                "builtin script {} should default to safe read-only / dry-run",
                script.id
            );
        }
    }

    #[test]
    fn validator_enforces_guardrails_and_flags_live_auto_lock_confirmation() {
        let mut s = builtin_fgo_cn_scripts().pop().unwrap();
        s.id = "../escape".into();
        let bad_id = validate_script(&s);
        assert!(!bad_id.valid);
        assert!(bad_id.issues.iter().any(|i| i.code == "INVALID_SCRIPT_ID"));

        s.id = "custom-live-lock".into();
        s.steps = vec![ScriptStep::AutoLock {
            label: "live lock".into(),
            enabled: true,
            container_id: "inventory".into(),
            asset_category: "servant".into(),
            servant_keep_target: 5,
            ce_keep_target: 5,
            dry_run: false,
            max_locks_per_run: 20,
            max_pages: 40,
            auto_navigate: true,
            asset_ids_filter: vec![],
        }];
        let live_report = validate_script(&s);
        assert!(live_report.valid);
        assert!(live_report.requires_write_confirmation);

        // Exceeding MAX_LOCKS_PER_STEP must fail validation
        if let ScriptStep::AutoLock {
            max_locks_per_run, ..
        } = &mut s.steps[0]
        {
            *max_locks_per_run = 999;
        }
        let overflow = validate_script(&s);
        assert!(!overflow.valid);
        assert!(overflow
            .issues
            .iter()
            .any(|i| i.code == "INVALID_MAX_LOCKS"));
    }

    #[test]
    fn validator_checks_v2_if_condition_priority_loop_and_forbidden_zone_ui_action() {
        let claim_elem = ScriptElementAsset {
            id: "mm_signin_claim".into(),
            name: "活动签到领取".into(),
            game_id: "game-mementomori".into(),
            kind: "button".into(),
            rect: ScriptRect::new(1525.0, 877.0, 260.0, 78.0),
            search_rect: ScriptRect::new(1485.0, 847.0, 340.0, 138.0),
            min_score: 0.62,
            relative_png_path: Some("elements/game-mementomori/mm_signin_claim.png".into()),
            inline_png_base64: None,
            in_forbidden_zone: false,
            updated_at_ms: 0,
        };
        let close_elem = ScriptElementAsset {
            id: "mm_modal_close".into(),
            name: "右上关闭 X".into(),
            game_id: "game-mementomori".into(),
            kind: "button".into(),
            rect: ScriptRect::new(1772.0, 58.0, 56.0, 56.0),
            search_rect: ScriptRect::new(1736.0, 30.0, 128.0, 112.0),
            min_score: 0.62,
            relative_png_path: None,
            inline_png_base64: None,
            in_forbidden_zone: false,
            updated_at_ms: 0,
        };
        let mut script = TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION_V2.into(),
            id: "mm-event-signin-block".into(),
            name: "活动签到优先级块".into(),
            version: "1.0.0".into(),
            game_id: "game-mementomori".into(),
            description: "优先点金色领取，否则点 X 关闭退出".into(),
            builtin: false,
            elements: vec![claim_elem, close_elem],
            steps: vec![ScriptStep::PriorityLoop {
                label: "活动签到循环".into(),
                enabled: true,
                max_rounds: 6,
                round_settle_ms: 600,
                rules: vec![
                    PriorityRule {
                        label: "有金色领取且无花钻".into(),
                        match_mode: ConditionMatchMode::All,
                        conditions: vec![
                            VisualCondition::ElementPresent {
                                element_id: "mm_signin_claim".into(),
                                min_score: Some(0.62),
                                search_rect: None,
                                require_active_gold: true,
                                require_enabled: false,
                                negate: false,
                            },
                            VisualCondition::NoPaidDiamond {
                                element_id: Some("mm_signin_claim".into()),
                                rect: None,
                            },
                        ],
                        steps: vec![ScriptStep::UiAction {
                            label: "点击领取".into(),
                            enabled: true,
                            dry_run: false,
                            action: "tap_element".into(),
                            element_id: Some("mm_signin_claim".into()),
                            search_rect: None,
                            min_score: None,
                            wait_appear_ms: 2000,
                            post_delay_ms: 850,
                            optional: true,
                            require_enabled: false,
                            require_active_gold: true,
                            protect_paid_currency: true,
                            ai_fallback_on_fail: true,
                        }],
                        break_after: false,
                    },
                    PriorityRule {
                        label: "否则点 X 关闭退出".into(),
                        match_mode: ConditionMatchMode::All,
                        conditions: vec![VisualCondition::ElementPresent {
                            element_id: "mm_modal_close".into(),
                            min_score: None,
                            search_rect: None,
                            require_active_gold: false,
                            require_enabled: false,
                            negate: false,
                        }],
                        steps: vec![ScriptStep::UiAction {
                            label: "点击右上 X".into(),
                            enabled: true,
                            dry_run: false,
                            action: "tap_element".into(),
                            element_id: Some("mm_modal_close".into()),
                            search_rect: None,
                            min_score: None,
                            wait_appear_ms: 1500,
                            post_delay_ms: 650,
                            optional: true,
                            require_enabled: false,
                            require_active_gold: false,
                            protect_paid_currency: true,
                            ai_fallback_on_fail: true,
                        }],
                        break_after: true,
                    },
                ],
                ai_fallback_when_stuck: true,
            }],
        };

        let ok_report = validate_script(&script);
        assert!(ok_report.valid, "issues: {:?}", ok_report.issues);
        assert!(ok_report.requires_write_confirmation);
        assert_eq!(
            script.referenced_element_ids(),
            vec!["mm_modal_close".to_owned(), "mm_signin_claim".to_owned()]
        );

        // Marking an element as `in_forbidden_zone = true` must reject tapping it!
        script.elements[0].in_forbidden_zone = true;
        let forbidden_report = validate_script(&script);
        assert!(!forbidden_report.valid);
        assert!(forbidden_report
            .issues
            .iter()
            .any(|i| i.code == "FORBIDDEN_ZONE_ELEMENT_TAP"));

        // Verify `AiDecision` and `AiJudge` validation
        script.elements[0].in_forbidden_zone = false;
        script.steps.push(ScriptStep::AiDecision {
            label: "AI 动态判断剩余次数".into(),
            enabled: true,
            dry_run: true,
            mode: "branch".into(),
            prompt: "判断按钮旁剩余次数是否大于 0 且无需消耗钻石".into(),
            element_id: Some("mm_signin_claim".into()),
            on_unavailable: "abort".into(),
            yes_steps: vec![ScriptStep::Note {
                label: "可继续".into(),
                enabled: true,
                message: "AI 判断为是".into(),
            }],
            no_steps: vec![],
            protect_paid_currency: true,
        });
        let ai_report = validate_script(&script);
        assert!(ai_report.valid, "ai issues: {:?}", ai_report.issues);
    }
}
