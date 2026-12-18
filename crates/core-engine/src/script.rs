//! Declarative Automation Task Script model, static safety validator, and built-in presets
//! (`FEAT-CORE-07`, `docs/specs/automation-script-spec.md`).

use serde::{Deserialize, Serialize};

/// Canonical schema version for declarative Ephemeris automation task scripts.
pub const SCRIPT_SCHEMA_VERSION: &str = "ephemeris.script.v1";
/// Maximum number of steps permitted in a single task script.
pub const MAX_SCRIPT_STEPS: usize = 64;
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

/// Top-level versioned declarative automation task script (`FEAT-CORE-07`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    pub steps: Vec<ScriptStep>,
}

/// Typed, safety-bounded step primitives executable by `ephemerisd`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
            | Self::Note { label, .. } => label,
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
            | Self::Note { enabled, .. } => *enabled,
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

/// Validates a `TaskScript` for syntax, bounds, path safety, and Ephemeris security guardrails.
pub fn validate_script(script: &TaskScript) -> ScriptValidationReport {
    let mut issues = Vec::new();
    let mut requires_write_confirmation = false;

    if script.schema_version != SCRIPT_SCHEMA_VERSION {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "INVALID_SCHEMA_VERSION".into(),
            message: format!(
                "不支持的 schema_version `{}`，应为 `{SCRIPT_SCHEMA_VERSION}`",
                script.schema_version
            ),
        });
    }

    let id_ok = !script.id.is_empty()
        && script.id.len() <= 64
        && script
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !id_ok {
        issues.push(ScriptValidationIssue {
            severity: ValidationSeverity::Error,
            step_index: None,
            code: "INVALID_SCRIPT_ID".into(),
            message: "脚本 id 必须为 1..=64 位小写字母、数字、`-` 或 `_`".into(),
        });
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

    let valid_container = |c: &str| matches!(c, "inventory" | "second_archive" | "all");
    let valid_category =
        |c: &str| matches!(c, "servant" | "craft_essence" | "command_code" | "all");

    for (idx, step) in script.steps.iter().enumerate() {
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
                enabled,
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
                        message: format!(
                            "max_locks_per_run 必须在 1..={MAX_LOCKS_PER_STEP} 范围内"
                        ),
                    });
                }
                if *enabled && !*dry_run {
                    requires_write_confirmation = true;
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
                enabled,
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
                if *enabled && !*dry_run {
                    requires_write_confirmation = true;
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Warning,
                        step_index: Some(idx),
                        code: "MM_LIVE_HARVEST_REQUIRES_CONFIRMATION".into(),
                        message: "該步驟將在 MuMu 12 上執行 MementoMori 實機收菜點擊（零花鑽護欄已強制開啟）".into(),
                    });
                }
            }
            ScriptStep::PresentBoxClaim {
                dry_run,
                enabled,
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
                if *enabled && !*protect_saint_quartz_and_tickets {
                    issues.push(ScriptValidationIssue {
                        severity: ValidationSeverity::Warning,
                        step_index: Some(idx),
                        code: "PRESENT_BOX_QUARTZ_UNPROTECTED".into(),
                        message: "已关闭圣晶石/呼符留存保护，礼物箱中的圣晶石与呼符可能被一并领取"
                            .into(),
                    });
                }
                if *enabled && !*dry_run {
                    requires_write_confirmation = true;
                }
            }
            ScriptStep::FpGachaPipeline {
                dry_run,
                enabled,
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
                if *enabled && !*dry_run {
                    requires_write_confirmation = true;
                }
            }
            ScriptStep::LotteryOpen {
                dry_run,
                enabled,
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
                if *enabled && !*dry_run {
                    requires_write_confirmation = true;
                }
            }
            ScriptStep::BattleLoop {
                dry_run,
                enabled,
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
                if *enabled && !*dry_run {
                    requires_write_confirmation = true;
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
        }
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
}
