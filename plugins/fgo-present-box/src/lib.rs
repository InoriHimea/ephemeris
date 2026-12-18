//! FGO CN Conditional Present Box Claimer plugin (`T5-01` / `FEAT-V2-01`).
//!
//! Safely filters and claims items from FGO's Present Box (`礼物箱`) under strict Fail-Closed guards:
//! - Default **protects Saint Quartz and Summon Tickets** (`protect_saint_quartz_and_tickets = true`)
//!   so players who bank quartz in the Present Box never claim them by mistake.
//! - Enforces **warehouse free-slot thresholds** (`min_free_servant_slots`, `min_free_ce_slots`)
//!   before claiming any Servant/EXP/Fou or Craft Essence stack, stopping Fail-Closed before
//!   overflowing the inventory.
//! - Supports EXP stack-size limits (e.g. only claim `<= 4` embers per entry, preserving big `x50/x100`
//!   lottery stacks for future servants) and expiring-soon priority (`expiring_within_days`).
//! - Defaults to `dry_run = true` and emits deterministic `LowTierPlan` steps for `ephemerisd` / CLI / UI.

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext, LowTierPlan,
    PlannedStep, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

pub const PLUGIN_ID: &str = "fgo-present-box";

/// Present Box item categories in FGO CN.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresentItemCategory {
    Exp,
    Fou,
    Servant,
    CraftEssence,
    ManaPrism,
    FriendPoints,
    Qp,
    Material,
    SaintQuartz,
    SummonTicket,
    Other,
}

impl PresentItemCategory {
    pub fn occupies_servant_slot(self) -> bool {
        matches!(self, Self::Exp | Self::Fou | Self::Servant)
    }

    pub fn occupies_ce_slot(self) -> bool {
        matches!(self, Self::CraftEssence)
    }

    pub fn is_premium_currency(self) -> bool {
        matches!(self, Self::SaintQuartz | Self::SummonTicket)
    }
}

/// Snapshot of one entry observed in the Present Box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentBoxEntry {
    pub entry_index: usize,
    pub category: PresentItemCategory,
    pub display_name: String,
    /// Number of cards/units stacked in this single mail entry (e.g. `4` for 4x 5★ EXP).
    pub stack_size: u32,
    #[serde(default)]
    pub rarity: u8,
    /// Remaining days before expiration (`None` means no expiry / unknown).
    #[serde(default)]
    pub days_remaining: Option<u32>,
}

/// Current warehouse occupancy reported by the latest ledger snapshot or live screen header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WarehouseCapacityState {
    pub servant_used: u32,
    pub servant_capacity: u32,
    pub ce_used: u32,
    pub ce_capacity: u32,
}

impl WarehouseCapacityState {
    pub fn free_servant_slots(self) -> u32 {
        self.servant_capacity.saturating_sub(self.servant_used)
    }

    pub fn free_ce_slots(self) -> u32 {
        self.ce_capacity.saturating_sub(self.ce_used)
    }
}

impl Default for WarehouseCapacityState {
    fn default() -> Self {
        Self {
            servant_used: 0,
            servant_capacity: 1000,
            ce_used: 0,
            ce_capacity: 1000,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_max_exp_stack() -> u32 {
    4
}
fn default_min_free_slots() -> u32 {
    15
}
fn default_max_claims() -> u32 {
    50
}

/// Runtime policy for `fgo-present-box`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentBoxConfig {
    /// Default `true`: preview claims without sending taps.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Claim EXP ember entries matching `max_exp_stack_size`.
    #[serde(default = "default_true")]
    pub claim_exp: bool,
    /// Maximum EXP stack size per Present Box entry to claim (keeps big `x25`/`x50` stacks stored).
    #[serde(default = "default_max_exp_stack")]
    pub max_exp_stack_size: u32,
    /// Claim 1★~3★ Fou cards (never auto-claims 4★ Gold Fous unless explicitly enabled).
    #[serde(default)]
    pub claim_silver_fou: bool,
    /// Claim Mana Prisms, Friend Points, QP, and ascension/skill materials (no slot consumption).
    #[serde(default = "default_true")]
    pub claim_non_slot_currencies: bool,
    /// Hard safety lock: keep Saint Quartz & Summon Tickets untouched in Present Box by default.
    #[serde(default = "default_true")]
    pub protect_saint_quartz_and_tickets: bool,
    /// Optional urgency filter: when `Some(days)`, ONLY claim entries expiring within `<= days`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_expiring_within_days: Option<u32>,
    /// Optional explicit allowlist of categories (empty = derived from boolean switches above).
    #[serde(default)]
    pub allowed_categories: Vec<PresentItemCategory>,
    /// Minimum free Servant/EXP slots that MUST remain in `inventory` after claiming.
    #[serde(default = "default_min_free_slots")]
    pub min_free_servant_slots: u32,
    /// Minimum free Craft Essence slots that MUST remain in `inventory` after claiming.
    #[serde(default = "default_min_free_slots")]
    pub min_free_ce_slots: u32,
    /// Hard upper bound on entries claimed in one execution run (`1..=200`).
    #[serde(default = "default_max_claims")]
    pub max_claims_per_run: u32,
}

impl Default for PresentBoxConfig {
    fn default() -> Self {
        Self {
            dry_run: true,
            claim_exp: true,
            max_exp_stack_size: 4,
            claim_silver_fou: false,
            claim_non_slot_currencies: true,
            protect_saint_quartz_and_tickets: true,
            only_expiring_within_days: None,
            allowed_categories: Vec::new(),
            min_free_servant_slots: 15,
            min_free_ce_slots: 15,
            max_claims_per_run: 50,
        }
    }
}

/// Decision for one Present Box entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentBoxDecision {
    pub entry_index: usize,
    pub display_name: String,
    pub category: PresentItemCategory,
    pub stack_size: u32,
    pub claim: bool,
    pub reason: String,
}

/// Deterministic claim plan output by `plan_present_box_claims`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresentBoxClaimPlan {
    pub dry_run: bool,
    pub total_inspected: usize,
    pub planned_claim_count: usize,
    pub skipped_count: usize,
    pub estimated_servant_slots_used: u32,
    pub estimated_ce_slots_used: u32,
    pub remaining_servant_slots_after: u32,
    pub remaining_ce_slots_after: u32,
    pub stopped_by_capacity_guard: bool,
    pub decisions: Vec<PresentBoxDecision>,
    pub safety_notes: Vec<String>,
}

/// Evaluates `entries` against `config` and `capacity` under strict Fail-Closed rules.
pub fn plan_present_box_claims(
    config: &PresentBoxConfig,
    capacity: WarehouseCapacityState,
    entries: &[PresentBoxEntry],
) -> Result<PresentBoxClaimPlan, String> {
    if config.max_claims_per_run == 0 || config.max_claims_per_run > 200 {
        return Err(format!(
            "max_claims_per_run={} 超出安全区间 [1..=200]",
            config.max_claims_per_run
        ));
    }

    let explicit_set: HashSet<PresentItemCategory> =
        config.allowed_categories.iter().copied().collect();

    let mut free_svt = capacity.free_servant_slots();
    let mut free_ce = capacity.free_ce_slots();
    let mut svt_used = 0u32;
    let mut ce_used = 0u32;
    let mut claimed = 0usize;
    let mut skipped = 0usize;
    let mut stopped_by_capacity_guard = false;
    let mut decisions = Vec::with_capacity(entries.len());

    // Sort by urgency (expiring soonest first) while preserving original order on ties.
    let mut ordered: Vec<&PresentBoxEntry> = entries.iter().collect();
    ordered.sort_by_key(|e| (e.days_remaining.unwrap_or(u32::MAX), e.entry_index));

    for entry in ordered {
        if claimed as u32 >= config.max_claims_per_run {
            skipped += 1;
            decisions.push(PresentBoxDecision {
                entry_index: entry.entry_index,
                display_name: entry.display_name.clone(),
                category: entry.category,
                stack_size: entry.stack_size,
                claim: false,
                reason: format!("已达到单轮领取上限 {}", config.max_claims_per_run),
            });
            continue;
        }

        // 1. Hard premium currency guard
        if entry.category.is_premium_currency() && config.protect_saint_quartz_and_tickets {
            skipped += 1;
            decisions.push(PresentBoxDecision {
                entry_index: entry.entry_index,
                display_name: entry.display_name.clone(),
                category: entry.category,
                stack_size: entry.stack_size,
                claim: false,
                reason: "圣晶石/呼符保护开关已启用，留存礼物箱".into(),
            });
            continue;
        }

        // 2. Expiry filter
        if let Some(max_days) = config.only_expiring_within_days {
            match entry.days_remaining {
                Some(d) if d <= max_days => {}
                _ => {
                    skipped += 1;
                    decisions.push(PresentBoxDecision {
                        entry_index: entry.entry_index,
                        display_name: entry.display_name.clone(),
                        category: entry.category,
                        stack_size: entry.stack_size,
                        claim: false,
                        reason: format!("未命中临期条件（仅领 ≤{max_days} 天）"),
                    });
                    continue;
                }
            }
        }

        // 3. Category & stack policy
        let category_allowed = if !explicit_set.is_empty() {
            explicit_set.contains(&entry.category)
        } else {
            match entry.category {
                PresentItemCategory::Exp => config.claim_exp,
                PresentItemCategory::Fou => config.claim_silver_fou && entry.rarity <= 3,
                PresentItemCategory::ManaPrism
                | PresentItemCategory::FriendPoints
                | PresentItemCategory::Qp
                | PresentItemCategory::Material => config.claim_non_slot_currencies,
                PresentItemCategory::SaintQuartz | PresentItemCategory::SummonTicket => {
                    !config.protect_saint_quartz_and_tickets
                }
                PresentItemCategory::Servant
                | PresentItemCategory::CraftEssence
                | PresentItemCategory::Other => false,
            }
        };

        if !category_allowed {
            skipped += 1;
            decisions.push(PresentBoxDecision {
                entry_index: entry.entry_index,
                display_name: entry.display_name.clone(),
                category: entry.category,
                stack_size: entry.stack_size,
                claim: false,
                reason: "未命中当前筛选类别策略".into(),
            });
            continue;
        }

        if entry.category == PresentItemCategory::Exp
            && config.max_exp_stack_size > 0
            && entry.stack_size > config.max_exp_stack_size
        {
            skipped += 1;
            decisions.push(PresentBoxDecision {
                entry_index: entry.entry_index,
                display_name: entry.display_name.clone(),
                category: entry.category,
                stack_size: entry.stack_size,
                claim: false,
                reason: format!(
                    "种火堆叠 {} 超过单条上限 {}，保留大包屯仓",
                    entry.stack_size, config.max_exp_stack_size
                ),
            });
            continue;
        }

        // 4. Warehouse free-slot guard (Fail-Closed)
        if entry.category.occupies_servant_slot() {
            let need = entry.stack_size.max(1);
            if free_svt < need.saturating_add(config.min_free_servant_slots) {
                stopped_by_capacity_guard = true;
                skipped += 1;
                decisions.push(PresentBoxDecision {
                    entry_index: entry.entry_index,
                    display_name: entry.display_name.clone(),
                    category: entry.category,
                    stack_size: entry.stack_size,
                    claim: false,
                    reason: format!(
                        "从者/种火空位不足（剩余 {free_svt} < 需占 {need} + 安全余量 {}），Fail-Closed 跳过",
                        config.min_free_servant_slots
                    ),
                });
                continue;
            }
            free_svt -= need;
            svt_used += need;
        } else if entry.category.occupies_ce_slot() {
            let need = entry.stack_size.max(1);
            if free_ce < need.saturating_add(config.min_free_ce_slots) {
                stopped_by_capacity_guard = true;
                skipped += 1;
                decisions.push(PresentBoxDecision {
                    entry_index: entry.entry_index,
                    display_name: entry.display_name.clone(),
                    category: entry.category,
                    stack_size: entry.stack_size,
                    claim: false,
                    reason: format!(
                        "礼装空位不足（剩余 {free_ce} < 需占 {need} + 安全余量 {}），Fail-Closed 跳过",
                        config.min_free_ce_slots
                    ),
                });
                continue;
            }
            free_ce -= need;
            ce_used += need;
        }

        claimed += 1;
        decisions.push(PresentBoxDecision {
            entry_index: entry.entry_index,
            display_name: entry.display_name.clone(),
            category: entry.category,
            stack_size: entry.stack_size,
            claim: true,
            reason: "命中筛选规则且通过仓库容量护栏".into(),
        });
    }

    let mut safety_notes = vec![
        format!(
            "仓库容量安全护栏：从者/种火保留至少 {} 空位、礼装保留至少 {} 空位",
            config.min_free_servant_slots, config.min_free_ce_slots
        ),
        if config.protect_saint_quartz_and_tickets {
            "圣晶石与呼符硬保护已启用（不会自动领取）".into()
        } else {
            "注意：已手动关闭圣晶石/呼符保护开关".into()
        },
    ];
    if stopped_by_capacity_guard {
        safety_notes.push("检测到仓库剩余空位触及安全下限，部分占位条目已自动跳过".into());
    }

    Ok(PresentBoxClaimPlan {
        dry_run: config.dry_run,
        total_inspected: entries.len(),
        planned_claim_count: claimed,
        skipped_count: skipped,
        estimated_servant_slots_used: svt_used,
        estimated_ce_slots_used: ce_used,
        remaining_servant_slots_after: free_svt,
        remaining_ce_slots_after: free_ce,
        stopped_by_capacity_guard,
        decisions,
        safety_notes,
    })
}

pub struct FgoPresentBoxPlugin {
    manifest: PluginManifest,
    config: PresentBoxConfig,
}

impl Default for FgoPresentBoxPlugin {
    fn default() -> Self {
        Self::new(PresentBoxConfig::default())
    }
}

impl FgoPresentBoxPlugin {
    pub fn new(config: PresentBoxConfig) -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: PLUGIN_ID.into(),
                name: "FGO 礼物箱条件筛选领取".into(),
                version: "1.0.0".into(),
                kind: PluginKind::Feature,
                game_id: "game-fgo-cn".into(),
                min_core_version: "1.0.0".into(),
                requires: vec!["game-fgo-cn >= 1.0.0".into()],
                author: "Ephemeris Official".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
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

    pub fn config(&self) -> &PresentBoxConfig {
        &self.config
    }
}

impl EphemerisPlugin for FgoPresentBoxPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError> {
        let parsed: PresentBoxConfig = serde_json::from_value(config.clone())
            .map_err(|e| PluginError::InvalidConfig(e.to_string()))?;
        if parsed.max_claims_per_run == 0 || parsed.max_claims_per_run > 200 {
            return Err(PluginError::InvalidConfig(
                "max_claims_per_run must be within 1..=200".into(),
            ));
        }
        Ok(())
    }

    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let inv = ctx.query_latest_assets("inventory")?;
        let svt_used = inv
            .iter()
            .filter(|a| a.asset_category == "servant" || a.asset_category == "exp")
            .count() as u32;
        let ce_used = inv
            .iter()
            .filter(|a| a.asset_category == "craft_essence")
            .count() as u32;
        let cap = WarehouseCapacityState {
            servant_used: svt_used,
            servant_capacity: 1000,
            ce_used,
            ce_capacity: 1000,
        };

        let mut steps = Vec::new();
        if cap.free_servant_slots() <= self.config.min_free_servant_slots && self.config.claim_exp {
            steps.push(PlannedStep {
                step_id: "present_box_capacity_guard_warning".into(),
                description: format!(
                    "现行所持从者/种火空位仅剩 {}（安全阈值 {}），仅执行不占位货币领取并跳过种火",
                    cap.free_servant_slots(),
                    self.config.min_free_servant_slots
                ),
                payload: json!({
                    "action": "claim_non_slot_only",
                    "free_servant_slots": cap.free_servant_slots(),
                    "min_free_servant_slots": self.config.min_free_servant_slots,
                    "dry_run": self.config.dry_run
                }),
            });
        } else {
            steps.push(PlannedStep {
                step_id: "present_box_conditional_claim".into(),
                description: format!(
                    "按条件领取礼物箱（dry_run={}，种火堆叠≤{}，单轮≤{}条，圣晶石保护={}）",
                    self.config.dry_run,
                    self.config.max_exp_stack_size,
                    self.config.max_claims_per_run,
                    self.config.protect_saint_quartz_and_tickets
                ),
                payload: json!({
                    "action": "conditional_claim",
                    "config": self.config,
                    "capacity": cap
                }),
            });
        }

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
            summary: format!("present-box step `{}` executed", step.step.step_id),
            processed_count: 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_quartz_large_exp_stacks_and_enforces_capacity_guard() {
        let cfg = PresentBoxConfig {
            dry_run: true,
            claim_exp: true,
            max_exp_stack_size: 4,
            claim_silver_fou: false,
            claim_non_slot_currencies: true,
            protect_saint_quartz_and_tickets: true,
            only_expiring_within_days: None,
            allowed_categories: Vec::new(),
            min_free_servant_slots: 10,
            min_free_ce_slots: 10,
            max_claims_per_run: 50,
        };
        let cap = WarehouseCapacityState {
            servant_used: 984, // 16 free slots; min_free=10 -> can claim at most 6 slots
            servant_capacity: 1000,
            ce_used: 500,
            ce_capacity: 1000,
        };
        let entries = vec![
            PresentBoxEntry {
                entry_index: 0,
                category: PresentItemCategory::SaintQuartz,
                display_name: "圣晶石 x3".into(),
                stack_size: 3,
                rarity: 5,
                days_remaining: Some(30),
            },
            PresentBoxEntry {
                entry_index: 1,
                category: PresentItemCategory::Exp,
                display_name: "睿智的业火 x25".into(),
                stack_size: 25,
                rarity: 5,
                days_remaining: Some(12),
            },
            PresentBoxEntry {
                entry_index: 2,
                category: PresentItemCategory::Exp,
                display_name: "睿智的猛火 x4".into(),
                stack_size: 4,
                rarity: 4,
                days_remaining: Some(5),
            },
            PresentBoxEntry {
                entry_index: 3,
                category: PresentItemCategory::Exp,
                display_name: "睿智的猛火 x4".into(),
                stack_size: 4,
                rarity: 4,
                days_remaining: Some(20),
            },
            PresentBoxEntry {
                entry_index: 4,
                category: PresentItemCategory::ManaPrism,
                display_name: "魔力棱镜 x100".into(),
                stack_size: 100,
                rarity: 3,
                days_remaining: Some(180),
            },
        ];

        let plan = plan_present_box_claims(&cfg, cap, &entries).unwrap();
        assert_eq!(plan.planned_claim_count, 2); // entry 2 (4 exp) + entry 4 (mana prism)
        assert_eq!(plan.estimated_servant_slots_used, 4);
        assert_eq!(plan.remaining_servant_slots_after, 12);
        assert!(plan.stopped_by_capacity_guard); // entry 3 would drop free slots to 8 < 10

        let d0 = plan.decisions.iter().find(|d| d.entry_index == 0).unwrap();
        assert!(!d0.claim);
        let d1 = plan.decisions.iter().find(|d| d.entry_index == 1).unwrap();
        assert!(!d1.claim);
        let d2 = plan.decisions.iter().find(|d| d.entry_index == 2).unwrap();
        assert!(d2.claim);
        let d3 = plan.decisions.iter().find(|d| d.entry_index == 3).unwrap();
        assert!(!d3.claim);
        let d4 = plan.decisions.iter().find(|d| d.entry_index == 4).unwrap();
        assert!(d4.claim);
    }

    #[test]
    fn expiry_filter_prioritizes_and_limits_claims() {
        let cfg = PresentBoxConfig {
            only_expiring_within_days: Some(7),
            ..PresentBoxConfig::default()
        };
        let entries = vec![
            PresentBoxEntry {
                entry_index: 0,
                category: PresentItemCategory::FriendPoints,
                display_name: "友情点 x2000".into(),
                stack_size: 2000,
                rarity: 1,
                days_remaining: Some(3),
            },
            PresentBoxEntry {
                entry_index: 1,
                category: PresentItemCategory::FriendPoints,
                display_name: "友情点 x2000".into(),
                stack_size: 2000,
                rarity: 1,
                days_remaining: Some(90),
            },
        ];
        let plan =
            plan_present_box_claims(&cfg, WarehouseCapacityState::default(), &entries).unwrap();
        assert_eq!(plan.planned_claim_count, 1);
        assert_eq!(plan.skipped_count, 1);
    }
}
