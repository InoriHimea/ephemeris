//! Minimal community plugin template using `ephemeris-plugin-sdk` (`MIT OR Apache-2.0`).

use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext, LowTierPlan,
    PlannedStep, PluginError, PluginKind, PluginManifest, PluginPermissions, PluginRuntimeConfig,
    StepOutcome,
};
use serde_json::json;

pub struct SampleDailyCheckPlugin {
    manifest: PluginManifest,
}

impl Default for SampleDailyCheckPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl SampleDailyCheckPlugin {
    pub fn new() -> Self {
        Self {
            manifest: PluginManifest {
                schema_version: 1,
                plugin_id: "sample-daily-check".into(),
                name: "示例：只读日常巡检插件".into(),
                version: "0.1.0".into(),
                kind: PluginKind::Feature,
                game_id: "game-example".into(),
                min_core_version: "0.5.0".into(),
                requires: vec![],
                author: "Community Developer".into(),
                license: "MIT OR Apache-2.0".into(),
                runtime: PluginRuntimeConfig {
                    entry_wasm: "logic.wasm".into(),
                    memory_limit_mb: 32,
                    fuel_per_tick: 1_000_000,
                },
                permissions: PluginPermissions {
                    vision_read: true,
                    ledger_read: true,
                    ledger_submit_pending: false,
                    hal_guarded_input: false,
                },
            },
        }
    }
}

impl EphemerisPlugin for SampleDailyCheckPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }

    fn validate_config(&self, _config: &serde_json::Value) -> Result<(), PluginError> {
        Ok(())
    }

    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError> {
        let assets = ctx.query_latest_assets("inventory")?;
        Ok(ExecutionPlan {
            low_tier: LowTierPlan {
                steps: vec![PlannedStep {
                    step_id: "report_count".into(),
                    description: format!("统计库存总数（当前 {} 条）", assets.len()),
                    payload: json!({ "count": assets.len() }),
                }],
            },
            pending_high_tier: vec![],
        })
    }

    fn execute_step(
        &self,
        _ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError> {
        let count = step
            .step
            .payload
            .get("count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        Ok(StepOutcome::Completed {
            summary: format!("示例巡检完成，共统计 {count} 项资产"),
            processed_count: count,
        })
    }
}
