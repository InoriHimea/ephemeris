//! Persistent `~/.ephemeris/scripts/` storage, validation, and step-by-step execution engine
//! for declarative automation task scripts (`FEAT-CORE-07`).

use crate::ai_assistant::{
    configured_ai_recovery_budget, consult_script_ai_action, evaluate_ai_boolean_judgment,
    is_ai_enabled_and_ready, load_ai_config, ScriptAiVerdict,
};
use crate::auto_lock::run_live_auto_lock;
use crate::fgo_planner::run_fgo_maintenance_planner;
use crate::fgo_v2::{
    run_fgo_battle_loop_planner, run_fgo_fp_gacha_planner, run_fgo_lottery_planner,
    run_fgo_present_box_planner,
};
use crate::live_runner::{
    auto_discover_default_ephpack, compute_and_export_duplicate_stats,
    ensure_target_container_and_tab, scan_live_inventory, LoadedFeaturePack, NavOutcome,
};
use crate::mm_runner::run_live_mm_daily_harvest;
use crate::runtime_log::{log_error, log_info, log_warn};
use crate::script_elements::{
    capture_normalized_1080p, crop_focus_element_frame, evaluate_condition_group,
    execute_ui_action_on_driver, forbidden_zones_for_game, open_driver_for_game,
    resolve_runtime_element, sleep_cancelable, try_consume_atomic_budget,
    verify_point_zero_paid_currency,
};
use anyhow::{Context, Result};
use core_engine::{
    builtin_fgo_cn_scripts, validate_script, ScriptStep, TaskScript, ValidationSeverity,
    MAX_PRIORITY_LOOP_ROUNDS,
};
use core_hal::{open_live_driver, DeviceDriver};
use core_ipc::{
    FgoBattleLoopPlanParams, FgoFpGachaPlanParams, FgoLotteryPlanParams, FgoPlanMaintenanceParams,
    FgoPresentBoxPlanParams, InventoryAutoLockParams, InventoryScanParams,
    LedgerDuplicateStatsParams, MmDailyHarvestParams, ScriptListResult, ScriptRunParams,
    ScriptRunResult, ScriptStepOutcomeDto, ScriptSummaryDto, ScriptValidateResult,
    ScriptValidationIssueDto,
};
use core_ledger::LedgerStore;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::sync::watch;

/// Returns `<data_root>/scripts` and seeds built-in FGO CN preset scripts once if missing.
pub fn ensure_scripts_dir(data_root: &Path) -> Result<PathBuf> {
    let dir = data_root.join("scripts");
    std::fs::create_dir_all(&dir)?;
    for builtin in builtin_fgo_cn_scripts() {
        let p = dir.join(format!("{}.json", builtin.id));
        if !p.exists() {
            let pretty = serde_json::to_string_pretty(&builtin)?;
            let _ = std::fs::write(&p, pretty);
        }
    }
    Ok(dir)
}

fn safe_script_path(dir: &Path, script_id: &str) -> Result<PathBuf> {
    let ok = !script_id.is_empty()
        && script_id.len() <= 64
        && script_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        anyhow::bail!("非法的脚本 ID `{script_id}`（仅允许小写字母、数字、`-`、`_`）");
    }
    Ok(dir.join(format!("{script_id}.json")))
}

/// Lists all persisted & built-in scripts inside `<data_root>/scripts/`.
pub fn list_scripts(data_root: &Path) -> Result<ScriptListResult> {
    let dir = ensure_scripts_dir(data_root)?;
    let mut scripts = Vec::new();

    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<TaskScript>(&raw) else {
            continue;
        };
        let updated_at_ms = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        scripts.push(ScriptSummaryDto {
            id: parsed.id,
            name: parsed.name,
            version: parsed.version,
            game_id: parsed.game_id,
            description: parsed.description,
            step_count: parsed.steps.len(),
            builtin: parsed.builtin,
            updated_at_ms,
            file_path: path.to_string_lossy().into_owned(),
        });
    }

    scripts.sort_by(|a, b| b.builtin.cmp(&a.builtin).then_with(|| a.id.cmp(&b.id)));

    Ok(ScriptListResult {
        scripts_dir: dir.to_string_lossy().into_owned(),
        scripts,
    })
}

/// Loads one script JSON by ID from `<data_root>/scripts/<id>.json`.
pub fn load_script(data_root: &Path, script_id: &str) -> Result<TaskScript> {
    let dir = ensure_scripts_dir(data_root)?;
    let path = safe_script_path(&dir, script_id)?;
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("读取脚本失败: {}", path.display()))?;
    let script: TaskScript = serde_json::from_str(&raw)
        .with_context(|| format!("解析脚本 JSON 失败: {}", path.display()))?;
    Ok(script)
}

/// Validates arbitrary raw JSON against `TaskScript` + `validate_script` safety guardrails.
pub fn validate_script_json(raw_json: &Value) -> ScriptValidateResult {
    match serde_json::from_value::<TaskScript>(raw_json.clone()) {
        Ok(parsed) => {
            let report = validate_script(&parsed);
            ScriptValidateResult {
                valid: report.valid,
                schema_version: report.schema_version,
                step_count: report.step_count,
                requires_write_confirmation: report.requires_write_confirmation,
                issues: report
                    .issues
                    .into_iter()
                    .map(|i| ScriptValidationIssueDto {
                        severity: i.severity.as_str().to_owned(),
                        step_index: i.step_index,
                        code: i.code,
                        message: i.message,
                    })
                    .collect(),
            }
        }
        Err(err) => ScriptValidateResult {
            valid: false,
            schema_version: String::new(),
            step_count: 0,
            requires_write_confirmation: false,
            issues: vec![ScriptValidationIssueDto {
                severity: ValidationSeverity::Error.as_str().to_owned(),
                step_index: None,
                code: "JSON_SCHEMA_PARSE_ERROR".into(),
                message: format!("脚本 JSON 结构错误: {err}"),
            }],
        },
    }
}

/// Validates and persists a script JSON to `<data_root>/scripts/<id>.json`.
pub fn save_script_json(data_root: &Path, raw_json: &Value) -> Result<ScriptSummaryDto> {
    let validation = validate_script_json(raw_json);
    if !validation.valid {
        let errs: Vec<String> = validation
            .issues
            .iter()
            .filter(|i| i.severity == "error")
            .map(|i| format!("[{}] {}", i.code, i.message))
            .collect();
        anyhow::bail!("脚本校验未通过：{}", errs.join("；"));
    }
    let script: TaskScript = serde_json::from_value(raw_json.clone())?;
    let dir = ensure_scripts_dir(data_root)?;
    let path = safe_script_path(&dir, &script.id)?;
    let pretty = serde_json::to_string_pretty(&script)?;
    std::fs::write(&path, pretty)?;
    let updated_at_ms = core_ledger::now_epoch_ms();
    log_info(
        "script",
        format!(
            "已保存自动化任务脚本 `{}` ({} · {} 步) -> {}",
            script.id,
            script.name,
            script.steps.len(),
            path.display()
        ),
    );
    Ok(ScriptSummaryDto {
        id: script.id,
        name: script.name,
        version: script.version,
        game_id: script.game_id,
        description: script.description,
        step_count: script.steps.len(),
        builtin: script.builtin,
        updated_at_ms,
        file_path: path.to_string_lossy().into_owned(),
    })
}

/// Deletes a user script from `<data_root>/scripts/<id>.json` (refuses to delete built-ins).
pub fn delete_script(data_root: &Path, script_id: &str) -> Result<bool> {
    let dir = ensure_scripts_dir(data_root)?;
    let path = safe_script_path(&dir, script_id)?;
    if !path.is_file() {
        return Ok(false);
    }
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(parsed) = serde_json::from_str::<TaskScript>(&raw) {
            if parsed.builtin {
                anyhow::bail!("内置模板脚本 `{script_id}` 不可删除（可另存为新 ID 后自定义修改）");
            }
        }
    }
    std::fs::remove_file(&path)?;
    log_info("script", format!("已删除用户任务脚本 `{script_id}`"));
    Ok(true)
}

/// Runs a validated `TaskScript` in either `dry_run` preview mode (zero device mutation) or
/// live execution mode over `live_runner` / `auto_lock` / `core-ledger`.
pub async fn run_task_script<F>(
    params: &ScriptRunParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut on_progress: F,
) -> Result<ScriptRunResult>
where
    F: FnMut(String, u8),
{
    let t0 = Instant::now();
    let script: TaskScript = match (&params.script_json, &params.script_id) {
        (Some(val), _) => {
            let v = validate_script_json(val);
            if !v.valid {
                let msg = v
                    .issues
                    .iter()
                    .map(|i| format!("[{}] {}", i.code, i.message))
                    .collect::<Vec<_>>()
                    .join("；");
                anyhow::bail!("脚本校验失败：{msg}");
            }
            serde_json::from_value(val.clone())?
        }
        (None, Some(sid)) => load_script(ledger.data_root(), sid)?,
        (None, None) => anyhow::bail!("script.run 需要提供 script_id 或 script_json"),
    };

    let report = validate_script(&script);
    if !report.valid {
        anyhow::bail!("脚本 `{}` 存在校验错误，已阻止执行", script.id);
    }

    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let total_steps = script.steps.len().max(1);
    let mut outcomes = Vec::with_capacity(script.steps.len());
    let mut succeeded = true;

    log_info(
        "script",
        format!(
            "开始执行脚本 `{}` ({}) [mode={} · {} 步]",
            script.id,
            script.name,
            if params.dry_run {
                "Dry-Run预览"
            } else {
                "实机执行"
            },
            script.steps.len()
        ),
    );

    let loaded_pack = auto_discover_default_ephpack()
        .as_deref()
        .and_then(|p| LoadedFeaturePack::load_cached(p).ok());
    let ai_recovery_budget = AtomicU32::new(configured_ai_recovery_budget(ledger.data_root()));
    let explicit_ai_budget = AtomicU32::new(10);

    for (idx, step) in script.steps.iter().enumerate() {
        let step_t0 = Instant::now();
        let kind = step.kind_name().to_owned();
        let label = if step.label().is_empty() {
            format!("步骤 #{} ({kind})", idx + 1)
        } else {
            step.label().to_owned()
        };

        if is_cancelled() {
            outcomes.push(ScriptStepOutcomeDto {
                step_index: idx,
                step_kind: kind,
                label,
                status: "CANCELLED".into(),
                detail: "收到急停/取消信号，已中止后续步骤".into(),
                elapsed_ms: 0,
            });
            succeeded = false;
            break;
        }

        if !step.is_enabled() {
            outcomes.push(ScriptStepOutcomeDto {
                step_index: idx,
                step_kind: kind,
                label,
                status: "SKIPPED".into(),
                detail: "步骤已禁用".into(),
                elapsed_ms: 0,
            });
            continue;
        }

        let pct = (((idx + 1) * 95) / total_steps).min(95) as u8;
        on_progress(format!("script:{}:{}:{}", script.id, idx + 1, kind), pct);

        if params.dry_run {
            let detail = match step {
                ScriptStep::Navigate {
                    container_id,
                    asset_category,
                    ..
                } => format!("[Dry-Run] 计划自动导航至 {container_id}/{asset_category}"),
                ScriptStep::ScanInventory {
                    container_id,
                    asset_category,
                    scroll,
                    apply_in_game_filter,
                    ..
                } => format!(
                    "[Dry-Run] 计划只读盘点 {container_id}/{asset_category} (scroll={scroll}, filter={apply_in_game_filter})"
                ),
                ScriptStep::ComputeDuplicateStats {
                    servant_keep_target,
                    ce_keep_target,
                    cc_keep_target,
                    categories,
                    ..
                } => {
                    // Read-only ledger computation is 100% safe to preview live!
                    let preview = compute_and_export_duplicate_stats(
                        &LedgerDuplicateStatsParams {
                            account_profile_id: params.account_profile_id.clone(),
                            game_id: script.game_id.clone(),
                            servant_keep_target: *servant_keep_target,
                            ce_keep_target: *ce_keep_target,
                            cc_keep_target: *cc_keep_target,
                            categories: categories.clone(),
                            output_json_path: None,
                            output_csv_path: None,
                        },
                        ledger,
                        loaded_pack.as_deref(),
                    );
                    match preview {
                        Ok(r) => format!(
                            "[Dry-Run] 账本预览：{} 种 / {} 张，可加锁候选 {}，可售出候选 {}，异常(持有<保留且未锁) {}",
                            r.total_unique_assets,
                            r.total_cards_counted,
                            r.total_lock_candidates,
                            r.total_sell_candidates,
                            r.anomaly_below_target_count
                        ),
                        Err(err) => format!("[Dry-Run] 重复统计预览失败: {err}"),
                    }
                }
                ScriptStep::PlanMaintenance {
                    include_enhancer,
                    include_seller,
                    ..
                } => {
                    let preview = run_fgo_maintenance_planner(
                        &FgoPlanMaintenanceParams {
                            account_profile_id: params.account_profile_id.clone(),
                            game_id: script.game_id.clone(),
                            include_enhancer: *include_enhancer,
                            include_seller: *include_seller,
                            enqueue_high_tier: false,
                        },
                        ledger,
                    )
                    .await;
                    match preview {
                        Ok(r) => format!(
                            "[Dry-Run] 维护计划预览：双仓新鲜={} · 一级自动 {} 项 · 二级高阶待办 {} 项",
                            r.dual_container_fresh,
                            r.low_tier_steps.len(),
                            r.proposed_high_tier_count
                        ),
                        Err(err) => format!("[Dry-Run] 维护计划预览失败: {err}"),
                    }
                }
                ScriptStep::AutoLock {
                    container_id,
                    asset_category,
                    dry_run,
                    max_locks_per_run,
                    ..
                } => format!(
                    "[Dry-Run] 计划按需加锁 {container_id}/{asset_category} (step.dry_run={dry_run}, 上限={max_locks_per_run}；强制卡框+0.995/0.015+只加锁绝不解锁护栏)"
                ),
                ScriptStep::MmDailyHarvest {
                    tasks,
                    dry_run,
                    only_when_red_dot_present,
                    max_fast_battle_runs,
                    max_tower_sweeps,
                    max_arena_battles,
                    ..
                } => format!(
                    "[Dry-Run] 計劃執行 MementoMori 收菜（mode={}, tasks={}, red_dot_only={}, fast={}, tower={}, arena={}，零花鑽護欄已鎖定）",
                    if *dry_run { "Dry-Run" } else { "實機" },
                    if tasks.is_empty() { "全部9項".to_owned() } else { tasks.join(",") },
                    only_when_red_dot_present,
                    max_fast_battle_runs,
                    if *max_tower_sweeps == 0 { 3 } else { *max_tower_sweeps },
                    if *max_arena_battles == 0 { 5 } else { *max_arena_battles },
                ),
                ScriptStep::PresentBoxClaim {
                    claim_exp,
                    max_exp_stack_size,
                    protect_saint_quartz_and_tickets,
                    max_claims_per_run,
                    ..
                } => {
                    let preview = run_fgo_present_box_planner(
                        &FgoPresentBoxPlanParams {
                            account_profile_id: params.account_profile_id.clone(),
                            game_id: script.game_id.clone(),
                            config_override: Some(serde_json::json!({
                                "dry_run": true,
                                "claim_exp": claim_exp,
                                "max_exp_stack_size": max_exp_stack_size,
                                "protect_saint_quartz_and_tickets": protect_saint_quartz_and_tickets,
                                "max_claims_per_run": max_claims_per_run
                            })),
                            sample_entries: vec![],
                            dry_run: true,
                        },
                        ledger,
                    );
                    match preview {
                        Ok(r) => format!(
                            "[Dry-Run] 礼物箱领取预览：计划领取 {} 条 · 跳过 {} 条（空位 从者={}, 礼装={}）",
                            r.planned_claim_count, r.skipped_count, r.free_servant_slots, r.free_ce_slots
                        ),
                        Err(err) => format!("[Dry-Run] 礼物箱规划失败: {err}"),
                    }
                }
                ScriptStep::FpGachaPipeline {
                    max_ten_rolls,
                    min_fp_reserve,
                    overflow_handler,
                    max_cleanup_cycles,
                    ..
                } => {
                    let handler = if overflow_handler.trim().is_empty() {
                        "ce_bomb_and_burn_then_resume"
                    } else {
                        overflow_handler.as_str()
                    };
                    let preview = run_fgo_fp_gacha_planner(
                        &FgoFpGachaPlanParams {
                            account_profile_id: params.account_profile_id.clone(),
                            game_id: script.game_id.clone(),
                            current_fp: None,
                            daily_free_roll_available: None,
                            config_override: Some(serde_json::json!({
                                "dry_run": true,
                                "allow_paid_banner": false,
                                "max_ten_rolls": max_ten_rolls,
                                "min_fp_reserve": min_fp_reserve,
                                "overflow_handler": handler,
                                "max_cleanup_cycles": max_cleanup_cycles
                            })),
                            dry_run: true,
                        },
                        ledger,
                    );
                    match preview {
                        Ok(r) => format!(
                            "[Dry-Run] 友情池流水线预览：锁定 {} · 计划 {} 次 10 连 · 消耗 {} FP · 满仓清理 {} 轮",
                            r.banner_locked_to, r.planned_ten_rolls, r.total_fp_cost, r.planned_cleanup_cycles
                        ),
                        Err(err) => format!("[Dry-Run] 友情池规划失败: {err}"),
                    }
                }
                ScriptStep::LotteryOpen {
                    currency_per_box,
                    current_box_index,
                    max_boxes_per_run,
                    available_currency,
                    ..
                } => {
                    let preview = run_fgo_lottery_planner(
                        &FgoLotteryPlanParams {
                            account_profile_id: params.account_profile_id.clone(),
                            game_id: script.game_id.clone(),
                            available_currency: (*available_currency > 0).then_some(*available_currency),
                            current_present_box_entries: None,
                            config_override: Some(serde_json::json!({
                                "dry_run": true,
                                "currency_per_box": currency_per_box,
                                "current_box_index": current_box_index,
                                "max_boxes_per_run": max_boxes_per_run
                            })),
                            dry_run: true,
                        },
                        ledger,
                    );
                    match preview {
                        Ok(r) => format!(
                            "[Dry-Run] 无限池抽箱预览：第 {}~{} 箱（共 {} 箱 · 消耗 {} 代币 · 预估绿方 {} / FP {}）",
                            r.start_box, r.end_box, r.planned_boxes, r.total_currency_cost, r.estimated_mana_prisms, r.estimated_friend_points
                        ),
                        Err(err) => format!("[Dry-Run] 无限池规划失败: {err}"),
                    }
                }
                ScriptStep::BattleLoop {
                    script_name,
                    max_runs,
                    ap_cost_per_run,
                    allow_saint_quartz_refill,
                    apple_kind,
                    max_apples_per_run,
                    ..
                } => {
                    let apple = if apple_kind.trim().is_empty() {
                        "none_natural_ap_only"
                    } else {
                        apple_kind.as_str()
                    };
                    let preview = run_fgo_battle_loop_planner(
                        &FgoBattleLoopPlanParams {
                            account_profile_id: params.account_profile_id.clone(),
                            game_id: script.game_id.clone(),
                            current_ap: 140,
                            max_ap_pool: 140,
                            config_override: Some(serde_json::json!({
                                "dry_run": true,
                                "script_name": if script_name.trim().is_empty() { "标准 3T 周回模板" } else { script_name.as_str() },
                                "max_runs": max_runs,
                                "ap_cost_per_run": ap_cost_per_run,
                                "ap_refill": {
                                    "allow_saint_quartz_refill": allow_saint_quartz_refill,
                                    "apple_kind": apple,
                                    "max_apples_per_run": max_apples_per_run
                                }
                            })),
                            dry_run: true,
                        },
                        ledger,
                    );
                    match preview {
                        Ok(r) => format!(
                            "[Dry-Run] 周回战斗预览：「{}」{} 轮 · {} Wave · 需 {} AP（预估苹果 {} 颗，零圣晶石回体）",
                            r.script_name, r.planned_runs, r.wave_count, r.total_ap_required, r.estimated_apples_needed
                        ),
                        Err(err) => format!("[Dry-Run] 周回战斗规划失败: {err}"),
                    }
                }
                ScriptStep::Wait { ms, .. } => format!("[Dry-Run] 计划等待 {ms}ms"),
                ScriptStep::Note { message, .. } => format!("[Dry-Run] 备注：{message}"),
                ScriptStep::UiAction {
                    action,
                    element_id,
                    dry_run: step_dry,
                    optional,
                    ..
                } => preview_ui_action_dry_run(
                    params.device_uri.as_deref(),
                    ledger.data_root(),
                    &script,
                    action,
                    element_id.as_deref(),
                    *step_dry,
                    *optional,
                )
                .await,
                ScriptStep::IfCondition {
                    match_mode,
                    conditions,
                    then_steps,
                    else_steps,
                    ..
                } => preview_if_condition_dry_run(
                    params.device_uri.as_deref(),
                    ledger.data_root(),
                    &script,
                    *match_mode,
                    conditions,
                    then_steps.len(),
                    else_steps.len(),
                )
                .await,
                ScriptStep::PriorityLoop {
                    max_rounds, rules, ..
                } => preview_priority_loop_dry_run(
                    params.device_uri.as_deref(),
                    ledger.data_root(),
                    &script,
                    *max_rounds,
                    rules,
                )
                .await,
                ScriptStep::AiDecision {
                    mode,
                    prompt,
                    element_id,
                    on_unavailable,
                    yes_steps,
                    no_steps,
                    ..
                } => preview_ai_decision_dry_run(
                    params.device_uri.as_deref(),
                    ledger.data_root(),
                    &script,
                    mode,
                    prompt,
                    element_id.as_deref(),
                    on_unavailable,
                    yes_steps.len(),
                    no_steps.len(),
                )
                .await,
            };
            outcomes.push(ScriptStepOutcomeDto {
                step_index: idx,
                step_kind: kind,
                label,
                status: "PREVIEW_OK".into(),
                detail,
                elapsed_ms: step_t0.elapsed().as_millis() as u64,
            });
            continue;
        }

        // Live execution mode
        let step_res: Result<String> = match step {
            ScriptStep::Navigate {
                container_id,
                asset_category,
                ..
            } => {
                let uri = params
                    .device_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("navigate 步骤需要提供 device_uri")?;
                let opened = open_live_driver(uri).await?;
                let mut ai_budget = configured_ai_recovery_budget(ledger.data_root());
                let nav = ensure_target_container_and_tab(
                    opened.driver.as_ref(),
                    ledger.data_root(),
                    &mut ai_budget,
                    container_id,
                    asset_category,
                    true,
                    cancel_rx,
                    &mut |_, _| {},
                )
                .await?;
                match nav {
                    NavOutcome::Ready => Ok(format!("已导航就绪：{container_id}/{asset_category}")),
                    NavOutcome::ReadyEmpty => {
                        Ok(format!("目标容器为空：{container_id}/{asset_category}"))
                    }
                    NavOutcome::NotReached => {
                        anyhow::bail!("无法导航至 {container_id}/{asset_category} (fail-closed)")
                    }
                }
            }
            ScriptStep::ScanInventory {
                container_id,
                asset_category,
                scroll,
                skip_materials,
                auto_navigate,
                apply_in_game_filter,
                max_pages,
                ..
            } => {
                let uri = params
                    .device_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("scan_inventory 步骤需要提供 device_uri")?;
                let scan_params = InventoryScanParams {
                    account_profile_id: params.account_profile_id.clone(),
                    game_id: script.game_id.clone(),
                    device_uri: uri.to_owned(),
                    container_id: container_id.clone(),
                    asset_category: asset_category.clone(),
                    max_pages: *max_pages,
                    single_page: !*scroll,
                    skip_materials: *skip_materials,
                    auto_navigate: *auto_navigate,
                    apply_in_game_filter: *apply_in_game_filter,
                    auto_detect_capacity: true,
                    fallback_capacity_limit: 1000,
                    overflow_allowance: 100,
                    safety_margin_pages: 20,
                    pack_path: None,
                    output_json_path: None,
                    output_csv_path: None,
                    overlay_output_path: None,
                };
                let res = scan_live_inventory(
                    &scan_params,
                    ledger,
                    cancel_rx.cloned(),
                    |_, _| {},
                    |_| {},
                )
                .await?;
                Ok(format!(
                    "盘点完成：pages={} items={} matched={} unknown={}",
                    res.pages_scanned, res.total_items, res.matched_count, res.unknown_count
                ))
            }
            ScriptStep::ComputeDuplicateStats {
                servant_keep_target,
                ce_keep_target,
                cc_keep_target,
                categories,
                output_json_path,
                output_csv_path,
                ..
            } => {
                let res = compute_and_export_duplicate_stats(
                    &LedgerDuplicateStatsParams {
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: script.game_id.clone(),
                        servant_keep_target: *servant_keep_target,
                        ce_keep_target: *ce_keep_target,
                        cc_keep_target: *cc_keep_target,
                        categories: categories.clone(),
                        output_json_path: output_json_path.clone(),
                        output_csv_path: output_csv_path.clone(),
                    },
                    ledger,
                    loaded_pack.as_deref(),
                )?;
                Ok(format!(
                    "重复统计完成：{} 种 / {} 张 · 可加锁 {} · 可售出 {} · 异常(持有<保留且未锁) {}",
                    res.total_unique_assets,
                    res.total_cards_counted,
                    res.total_lock_candidates,
                    res.total_sell_candidates,
                    res.anomaly_below_target_count
                ))
            }
            ScriptStep::PlanMaintenance {
                include_enhancer,
                include_seller,
                enqueue_high_tier,
                ..
            } => {
                let res = run_fgo_maintenance_planner(
                    &FgoPlanMaintenanceParams {
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: script.game_id.clone(),
                        include_enhancer: *include_enhancer,
                        include_seller: *include_seller,
                        enqueue_high_tier: *enqueue_high_tier,
                    },
                    ledger,
                )
                .await?;
                Ok(format!(
                    "维护计划完成：双仓新鲜={} · 一级步骤 {} 项 · 二级待办 {} 项 (新增入队 {})",
                    res.dual_container_fresh,
                    res.low_tier_steps.len(),
                    res.proposed_high_tier_count,
                    res.newly_enqueued_high_tier_count
                ))
            }
            ScriptStep::AutoLock {
                container_id,
                asset_category,
                servant_keep_target,
                ce_keep_target,
                dry_run,
                max_locks_per_run,
                max_pages,
                auto_navigate,
                asset_ids_filter,
                ..
            } => {
                let uri = params
                    .device_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("auto_lock 步骤需要提供 device_uri")?;
                let lock_params = InventoryAutoLockParams {
                    account_profile_id: params.account_profile_id.clone(),
                    game_id: script.game_id.clone(),
                    device_uri: uri.to_owned(),
                    container_id: container_id.clone(),
                    asset_category: asset_category.clone(),
                    servant_keep_target: *servant_keep_target,
                    ce_keep_target: *ce_keep_target,
                    dry_run: *dry_run,
                    max_locks_per_run: *max_locks_per_run,
                    max_pages: *max_pages,
                    auto_navigate: *auto_navigate,
                    asset_ids_filter: asset_ids_filter.clone(),
                    pack_path: None,
                };
                let res = run_live_auto_lock(&lock_params, ledger, cancel_rx, |_, _| {}).await?;
                Ok(format!(
                    "按需加锁({})完成：计划={} 执行={} 跳过(已锁={},低置信={},无卡框={})",
                    if res.dry_run { "Dry-Run" } else { "实机" },
                    res.planned_lock_count,
                    res.executed_lock_count,
                    res.skipped_locked_count,
                    res.skipped_low_confidence_count,
                    res.skipped_no_card_frame_count
                ))
            }
            ScriptStep::MmDailyHarvest {
                tasks,
                dry_run,
                only_when_red_dot_present,
                max_fast_battle_runs,
                max_tower_sweeps,
                max_arena_battles,
                ..
            } => {
                let uri = params
                    .device_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("mm_daily_harvest 步驟需要提供 device_uri（例如 mumu12://0）")?;
                let mm_params = MmDailyHarvestParams {
                    account_profile_id: params.account_profile_id.clone(),
                    device_uri: uri.to_owned(),
                    tasks: tasks.clone(),
                    dry_run: *dry_run,
                    only_when_red_dot_present: *only_when_red_dot_present,
                    allow_uncalibrated_live: false,
                    max_fast_battle_runs: (*max_fast_battle_runs).clamp(1, 1),
                    max_tower_sweeps: if *max_tower_sweeps == 0 {
                        3
                    } else {
                        (*max_tower_sweeps).clamp(1, 3)
                    },
                    max_arena_battles: if *max_arena_battles == 0 {
                        5
                    } else {
                        (*max_arena_battles).clamp(1, 5)
                    },
                    step_delay_ms: 950,
                };
                let res =
                    run_live_mm_daily_harvest(&mm_params, ledger, cancel_rx, |_, _| {}).await?;
                Ok(format!(
                    "MementoMori 收菜({})完成：{}/{} 階段 · 點擊={}/{} · 零花鑽攔截={}",
                    if res.dry_run { "Dry-Run" } else { "實機" },
                    res.completed_stages,
                    res.total_stages,
                    res.total_executed_taps,
                    res.total_planned_taps,
                    res.diamond_guard_blocks
                ))
            }
            ScriptStep::PresentBoxClaim {
                dry_run,
                claim_exp,
                max_exp_stack_size,
                protect_saint_quartz_and_tickets,
                max_claims_per_run,
                ..
            } => {
                let res = run_fgo_present_box_planner(
                    &FgoPresentBoxPlanParams {
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: script.game_id.clone(),
                        config_override: Some(serde_json::json!({
                            "dry_run": dry_run,
                            "claim_exp": claim_exp,
                            "max_exp_stack_size": max_exp_stack_size,
                            "protect_saint_quartz_and_tickets": protect_saint_quartz_and_tickets,
                            "max_claims_per_run": max_claims_per_run
                        })),
                        sample_entries: vec![],
                        dry_run: *dry_run,
                    },
                    ledger,
                )?;
                Ok(format!(
                    "礼物箱条件领取({})完成：计划领取 {} · 跳过 {} · 容量护栏触发={}",
                    if res.dry_run {
                        "Dry-Run"
                    } else {
                        "规划就绪"
                    },
                    res.planned_claim_count,
                    res.skipped_count,
                    res.stopped_by_capacity_guard
                ))
            }
            ScriptStep::FpGachaPipeline {
                dry_run,
                max_ten_rolls,
                min_fp_reserve,
                overflow_handler,
                max_cleanup_cycles,
                ..
            } => {
                let handler = if overflow_handler.trim().is_empty() {
                    "ce_bomb_and_burn_then_resume"
                } else {
                    overflow_handler.as_str()
                };
                let res = run_fgo_fp_gacha_planner(
                    &FgoFpGachaPlanParams {
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: script.game_id.clone(),
                        current_fp: None,
                        daily_free_roll_available: None,
                        config_override: Some(serde_json::json!({
                            "dry_run": dry_run,
                            "allow_paid_banner": false,
                            "max_ten_rolls": max_ten_rolls,
                            "min_fp_reserve": min_fp_reserve,
                            "overflow_handler": handler,
                            "max_cleanup_cycles": max_cleanup_cycles
                        })),
                        dry_run: *dry_run,
                    },
                    ledger,
                )?;
                Ok(format!(
                    "友情池连抽流水线({})完成：{} 次 10 连 · 消耗 {} FP · 满仓清理 {} 轮",
                    if res.dry_run {
                        "Dry-Run"
                    } else {
                        "规划就绪"
                    },
                    res.planned_ten_rolls,
                    res.total_fp_cost,
                    res.planned_cleanup_cycles
                ))
            }
            ScriptStep::LotteryOpen {
                dry_run,
                currency_per_box,
                current_box_index,
                max_boxes_per_run,
                available_currency,
                ..
            } => {
                let res = run_fgo_lottery_planner(
                    &FgoLotteryPlanParams {
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: script.game_id.clone(),
                        available_currency: (*available_currency > 0)
                            .then_some(*available_currency),
                        current_present_box_entries: None,
                        config_override: Some(serde_json::json!({
                            "dry_run": dry_run,
                            "currency_per_box": currency_per_box,
                            "current_box_index": current_box_index,
                            "max_boxes_per_run": max_boxes_per_run
                        })),
                        dry_run: *dry_run,
                    },
                    ledger,
                )?;
                Ok(format!(
                    "无限池抽箱({})完成：第 {}~{} 箱（共 {} 箱 · 消耗 {} 代币）",
                    if res.dry_run {
                        "Dry-Run"
                    } else {
                        "规划就绪"
                    },
                    res.start_box,
                    res.end_box,
                    res.planned_boxes,
                    res.total_currency_cost
                ))
            }
            ScriptStep::BattleLoop {
                dry_run,
                script_name,
                max_runs,
                ap_cost_per_run,
                allow_saint_quartz_refill,
                apple_kind,
                max_apples_per_run,
                ..
            } => {
                let apple = if apple_kind.trim().is_empty() {
                    "none_natural_ap_only"
                } else {
                    apple_kind.as_str()
                };
                let res = run_fgo_battle_loop_planner(
                    &FgoBattleLoopPlanParams {
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: script.game_id.clone(),
                        current_ap: 140,
                        max_ap_pool: 140,
                        config_override: Some(serde_json::json!({
                            "dry_run": dry_run,
                            "script_name": if script_name.trim().is_empty() { "标准 3T 周回模板" } else { script_name.as_str() },
                            "max_runs": max_runs,
                            "ap_cost_per_run": ap_cost_per_run,
                            "ap_refill": {
                                "allow_saint_quartz_refill": allow_saint_quartz_refill,
                                "apple_kind": apple,
                                "max_apples_per_run": max_apples_per_run
                            }
                        })),
                        dry_run: *dry_run,
                    },
                    ledger,
                )?;
                Ok(format!(
                    "周回战斗({})完成：「{}」{} 轮 · {} Wave · 预估苹果 {} 颗",
                    if res.dry_run {
                        "Dry-Run"
                    } else {
                        "规划就绪"
                    },
                    res.script_name,
                    res.planned_runs,
                    res.wave_count,
                    res.estimated_apples_needed
                ))
            }
            ScriptStep::Wait { ms, .. } => {
                let clamped = (*ms).min(core_engine::MAX_WAIT_STEP_MS);
                let mut left = clamped;
                while left > 0 {
                    if is_cancelled() {
                        anyhow::bail!("等待期间收到急停信号");
                    }
                    let slice = left.min(200);
                    tokio::time::sleep(Duration::from_millis(slice)).await;
                    left -= slice;
                }
                Ok(format!("已等待 {clamped}ms"))
            }
            ScriptStep::Note { message, .. } => {
                log_info("script", format!("[{}] {message}", script.id));
                Ok(message.clone())
            }
            ScriptStep::UiAction { .. }
            | ScriptStep::IfCondition { .. }
            | ScriptStep::PriorityLoop { .. }
            | ScriptStep::AiDecision { .. } => {
                let uri = params
                    .device_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .context("视觉条件/元素动作/AI动态判断步骤需要连接模拟器设备 (device_uri)")?;
                let opened = open_driver_for_game(uri, &script.game_id).await?;
                execute_visual_step_on_driver(
                    opened.driver.as_ref(),
                    ledger.data_root(),
                    &script,
                    step,
                    &ai_recovery_budget,
                    &explicit_ai_budget,
                    cancel_rx,
                )
                .await
            }
        };

        match step_res {
            Ok(detail) => {
                outcomes.push(ScriptStepOutcomeDto {
                    step_index: idx,
                    step_kind: kind,
                    label,
                    status: "COMPLETED".into(),
                    detail,
                    elapsed_ms: step_t0.elapsed().as_millis() as u64,
                });
            }
            Err(err) => {
                log_error(
                    "script",
                    format!(
                        "脚本 `{}` 步骤 #{} ({}) 失败：{err}",
                        script.id,
                        idx + 1,
                        label
                    ),
                );
                outcomes.push(ScriptStepOutcomeDto {
                    step_index: idx,
                    step_kind: kind,
                    label,
                    status: "FAILED".into(),
                    detail: err.to_string(),
                    elapsed_ms: step_t0.elapsed().as_millis() as u64,
                });
                succeeded = false;
                break;
            }
        }
    }

    on_progress(
        format!(
            "script:{}:{}",
            script.id,
            if succeeded { "completed" } else { "failed" }
        ),
        100,
    );
    if !succeeded {
        log_warn(
            "script",
            format!("脚本 `{}` 未完全成功（已安全中止）", script.id),
        );
    }

    Ok(ScriptRunResult {
        script_id: script.id,
        script_name: script.name,
        dry_run: params.dry_run,
        succeeded,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        steps: outcomes,
    })
}

async fn preview_ui_action_dry_run(
    device_uri: Option<&str>,
    data_root: &Path,
    script: &TaskScript,
    action: &str,
    element_id: Option<&str>,
    step_dry_run: bool,
    optional: bool,
) -> String {
    if action == "tap_outside_dismiss" {
        return "[Dry-Run] 计划点击弹窗外侧安全空白 (220,260)".into();
    }
    let Some(eid) = element_id.filter(|s| !s.trim().is_empty()) else {
        return "[Dry-Run] 缺少 element_id".into();
    };
    if let Some(uri) = device_uri.filter(|s| !s.trim().is_empty()) {
        if let Ok(opened) = open_driver_for_game(uri, &script.game_id).await {
            let zero_budget = AtomicU32::new(0);
            if let Ok(res) = execute_ui_action_on_driver(
                opened.driver.as_ref(),
                data_root,
                script,
                true,
                action,
                Some(eid),
                None,
                None,
                0,
                0,
                optional,
                false,
                false,
                false,
                &zero_budget,
                None,
            )
            .await
            {
                return res;
            }
        }
    }
    match resolve_runtime_element(data_root, script, eid) {
        Ok(elem) => format!(
            "[Dry-Run] 计划执行 `{action}` -> 元素 `{}` ({} · 模板可用={} · step.dry_run={step_dry_run} · optional={optional})",
            elem.name,
            elem.id,
            elem.template.is_some()
        ),
        Err(err) => format!("[Dry-Run] 元素校验提示: {err}"),
    }
}

async fn preview_if_condition_dry_run(
    device_uri: Option<&str>,
    data_root: &Path,
    script: &TaskScript,
    match_mode: core_engine::ConditionMatchMode,
    conditions: &[core_engine::VisualCondition],
    then_len: usize,
    else_len: usize,
) -> String {
    if let Some(uri) = device_uri.filter(|s| !s.trim().is_empty()) {
        if let Ok(opened) = open_driver_for_game(uri, &script.game_id).await {
            if let Ok(frame) = capture_normalized_1080p(opened.driver.as_ref()).await {
                let preview_budget = AtomicU32::new(2);
                if let Ok((matched, diag)) = evaluate_condition_group(
                    data_root,
                    script,
                    &frame,
                    match_mode,
                    conditions,
                    &preview_budget,
                )
                .await
                {
                    return format!(
                        "[Dry-Run 实画面判定={}] {} -> 将走 {} 分支 ({} 步)",
                        matched,
                        diag,
                        if matched { "THEN" } else { "ELSE" },
                        if matched { then_len } else { else_len }
                    );
                }
            }
        }
    }
    format!(
        "[Dry-Run] 条件分支 ({:?} · {} 项条件) -> THEN {} 步 / ELSE {} 步",
        match_mode,
        conditions.len(),
        then_len,
        else_len
    )
}

async fn preview_priority_loop_dry_run(
    device_uri: Option<&str>,
    data_root: &Path,
    script: &TaskScript,
    max_rounds: u32,
    rules: &[core_engine::PriorityRule],
) -> String {
    if let Some(uri) = device_uri.filter(|s| !s.trim().is_empty()) {
        if let Ok(opened) = open_driver_for_game(uri, &script.game_id).await {
            if let Ok(frame) = capture_normalized_1080p(opened.driver.as_ref()).await {
                let preview_budget = AtomicU32::new(2);
                for (ridx, rule) in rules.iter().enumerate() {
                    if let Ok((true, diag)) = evaluate_condition_group(
                        data_root,
                        script,
                        &frame,
                        rule.match_mode,
                        &rule.conditions,
                        &preview_budget,
                    )
                    .await
                    {
                        return format!(
                            "[Dry-Run 当前画面命中优先级 #{} `{}`] {} (最多 {} 轮 · break_after={})",
                            ridx + 1,
                            rule.label,
                            diag,
                            max_rounds,
                            rule.break_after
                        );
                    }
                }
                return format!(
                    "[Dry-Run 当前画面无规则命中，将安全退出循环] 共 {} 条优先级规则 · 上限 {} 轮",
                    rules.len(),
                    max_rounds
                );
            }
        }
    }
    format!(
        "[Dry-Run] 优先级循环块：{} 条规则 · 硬上限 {} 轮防死循环",
        rules.len(),
        max_rounds
    )
}

#[allow(clippy::too_many_arguments)]
async fn preview_ai_decision_dry_run(
    device_uri: Option<&str>,
    data_root: &Path,
    script: &TaskScript,
    mode: &str,
    prompt: &str,
    element_id: Option<&str>,
    on_unavailable: &str,
    yes_len: usize,
    no_len: usize,
) -> String {
    let ai_cfg = load_ai_config(data_root);
    let ai_ready = is_ai_enabled_and_ready(data_root);
    if ai_ready {
        if let Some(uri) = device_uri.filter(|s| !s.trim().is_empty()) {
            if let Ok(opened) = open_driver_for_game(uri, &script.game_id).await {
                if let Ok(frame) = capture_normalized_1080p(opened.driver.as_ref()).await {
                    let focus = crop_focus_element_frame(data_root, script, &frame, element_id);
                    if mode == "branch" {
                        if let Ok((matched, reason)) = evaluate_ai_boolean_judgment(
                            data_root,
                            &script.game_id,
                            &frame,
                            focus.as_ref(),
                            prompt,
                        )
                        .await
                        {
                            return format!(
                                "[Dry-Run AI 实画面判断={} ({})] {} -> 将走 {} 分支 ({} 步)",
                                matched,
                                ai_cfg.model,
                                reason,
                                if matched { "是(YES)" } else { "否(NO)" },
                                if matched { yes_len } else { no_len }
                            );
                        }
                    } else {
                        let zones = forbidden_zones_for_game(data_root, &script.game_id);
                        if let Ok(dec) = consult_script_ai_action(
                            data_root,
                            &script.game_id,
                            &frame,
                            focus.as_ref(),
                            prompt,
                            "Dry-Run 零触控预演",
                            &zones,
                        )
                        .await
                        {
                            return format!(
                                "[Dry-Run AI 决策预演 ({})] verdict={:?} · 诊断：{} · 理由：{} (零触控)",
                                ai_cfg.model, dec.verdict, dec.diagnosis, dec.reason
                            );
                        }
                    }
                }
            }
        }
    }
    format!(
        "[Dry-Run] AI 动态判断节点 (mode={mode} · AI已启用={ai_ready} · 未启用降级={on_unavailable} · 提示词=\"{}\")",
        prompt.chars().take(48).collect::<String>()
    )
}

/// Executes a visual control-flow or `ui_action` / `ai_decision` step (including nested sub-steps) on any `DeviceDriver`.
pub fn execute_visual_step_on_driver<'a>(
    driver: &'a dyn DeviceDriver,
    data_root: &'a Path,
    script: &'a TaskScript,
    step: &'a ScriptStep,
    ai_recovery_budget: &'a AtomicU32,
    explicit_ai_budget: &'a AtomicU32,
    cancel_rx: Option<&'a watch::Receiver<bool>>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String>> + Send + 'a>> {
    Box::pin(async move {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("收到全局急停信号，已中止视觉步骤");
        }
        if !step.is_enabled() {
            return Ok("子步骤已禁用，跳过".into());
        }
        match step {
            ScriptStep::UiAction {
                dry_run,
                action,
                element_id,
                search_rect,
                min_score,
                wait_appear_ms,
                post_delay_ms,
                optional,
                require_enabled,
                require_active_gold,
                ai_fallback_on_fail,
                ..
            } => {
                execute_ui_action_on_driver(
                    driver,
                    data_root,
                    script,
                    *dry_run,
                    action,
                    element_id.as_deref(),
                    *search_rect,
                    *min_score,
                    *wait_appear_ms,
                    *post_delay_ms,
                    *optional,
                    *require_enabled,
                    *require_active_gold,
                    *ai_fallback_on_fail,
                    ai_recovery_budget,
                    cancel_rx,
                )
                .await
            }
            ScriptStep::IfCondition {
                match_mode,
                conditions,
                then_steps,
                else_steps,
                ..
            } => {
                let frame = capture_normalized_1080p(driver).await?;
                let (matched, diag) = evaluate_condition_group(
                    data_root,
                    script,
                    &frame,
                    *match_mode,
                    conditions,
                    explicit_ai_budget,
                )
                .await?;
                let branch = if matched { then_steps } else { else_steps };
                let branch_name = if matched { "THEN" } else { "ELSE" };
                if branch.is_empty() {
                    return Ok(format!("If({diag}) -> {branch_name} (空分支无动作)"));
                }
                let mut logs = Vec::with_capacity(branch.len());
                for sub in branch {
                    let out = execute_visual_step_on_driver(
                        driver,
                        data_root,
                        script,
                        sub,
                        ai_recovery_budget,
                        explicit_ai_budget,
                        cancel_rx,
                    )
                    .await?;
                    logs.push(out);
                }
                Ok(format!("If({diag}) -> {branch_name}: {}", logs.join(" → ")))
            }
            ScriptStep::PriorityLoop {
                max_rounds,
                round_settle_ms,
                rules,
                ai_fallback_when_stuck,
                ..
            } => {
                let cap = (*max_rounds).clamp(1, MAX_PRIORITY_LOOP_ROUNDS);
                let mut trace = Vec::new();
                for round in 1..=cap {
                    if cancel_rx.is_some_and(|rx| *rx.borrow()) {
                        anyhow::bail!("优先级循环第 {round} 轮收到急停信号");
                    }
                    if round > 1 {
                        sleep_cancelable(*round_settle_ms, cancel_rx).await;
                    }
                    let frame = capture_normalized_1080p(driver).await?;
                    let mut matched_rule: Option<(usize, &core_engine::PriorityRule, String)> =
                        None;
                    for (ridx, rule) in rules.iter().enumerate() {
                        let (ok, diag) = evaluate_condition_group(
                            data_root,
                            script,
                            &frame,
                            rule.match_mode,
                            &rule.conditions,
                            explicit_ai_budget,
                        )
                        .await?;
                        if ok {
                            matched_rule = Some((ridx, rule, diag));
                            break;
                        }
                    }
                    let Some((ridx, rule, diag)) = matched_rule else {
                        // Optional AI recovery when no rule matched (e.g. unexpected modal blocking the loop)
                        if *ai_fallback_when_stuck && try_consume_atomic_budget(ai_recovery_budget)
                        {
                            let zones = forbidden_zones_for_game(data_root, &script.game_id);
                            if let Ok(dec) = consult_script_ai_action(
                                data_root,
                                &script.game_id,
                                &frame,
                                None,
                                "优先级循环当前无规则命中，请判断是已全部完成可安全退出(skip)，还是被意外非付费弹窗遮挡需单步关闭(tap)",
                                &format!("循环第 {round}/{cap} 轮未命中任何本地模板条件"),
                                &zones,
                            )
                            .await
                            {
                                match dec.verdict {
                                    ScriptAiVerdict::Skip => {
                                        trace.push(format!("R{round}:AI确认完成({})->结束", dec.reason));
                                        break;
                                    }
                                    ScriptAiVerdict::Wait(ms) => {
                                        sleep_cancelable(ms, cancel_rx).await;
                                        trace.push(format!("R{round}:AI等待{ms}ms"));
                                        continue;
                                    }
                                    ScriptAiVerdict::Tap(ai_pt) => {
                                        let allow_cancel = dec.reason.contains("取消")
                                            || dec.reason.contains("关闭")
                                            || dec.reason.contains("關閉");
                                        verify_point_zero_paid_currency(
                                            &script.game_id,
                                            &frame,
                                            ai_pt,
                                            allow_cancel,
                                        )?;
                                        driver.tap(ai_pt, Duration::from_millis(75)).await?;
                                        trace.push(format!(
                                            "R{round}:AI解困点击({:.0},{:.0}·{})",
                                            ai_pt.x, ai_pt.y, dec.reason
                                        ));
                                        continue;
                                    }
                                    ScriptAiVerdict::Abort(msg) => {
                                        anyhow::bail!(
                                            "AI 判断优先级循环遇到异常需安全中止：{} ({msg})",
                                            dec.diagnosis
                                        );
                                    }
                                }
                            }
                        }
                        trace.push(format!("R{round}:无规则命中->结束"));
                        break;
                    };
                    let mut sub_notes = Vec::new();
                    for sub in &rule.steps {
                        let note = execute_visual_step_on_driver(
                            driver,
                            data_root,
                            script,
                            sub,
                            ai_recovery_budget,
                            explicit_ai_budget,
                            cancel_rx,
                        )
                        .await?;
                        sub_notes.push(note);
                    }
                    let rlabel = if rule.label.is_empty() {
                        format!("规则#{}", ridx + 1)
                    } else {
                        rule.label.clone()
                    };
                    trace.push(format!(
                        "R{round}[{rlabel}:{diag} => {}]",
                        sub_notes.join(", ")
                    ));
                    if rule.break_after {
                        trace.push("触发break退出".into());
                        break;
                    }
                }
                Ok(format!("优先级循环完成：{}", trace.join(" | ")))
            }
            ScriptStep::AiDecision {
                dry_run,
                mode,
                prompt,
                element_id,
                on_unavailable,
                yes_steps,
                no_steps,
                ..
            } => {
                if !is_ai_enabled_and_ready(data_root) {
                    return match on_unavailable.as_str() {
                        "skip" => Ok("AI 辅助未启用，按策略 `skip` 安全跳过该动态节点".into()),
                        "no_branch" => {
                            let mut logs = Vec::new();
                            for sub in no_steps {
                                logs.push(
                                    execute_visual_step_on_driver(
                                        driver,
                                        data_root,
                                        script,
                                        sub,
                                        ai_recovery_budget,
                                        explicit_ai_budget,
                                        cancel_rx,
                                    )
                                    .await?,
                                );
                            }
                            Ok(format!(
                                "AI 辅助未启用，按策略走 NO 分支 ({} 步): {}",
                                no_steps.len(),
                                logs.join(" → ")
                            ))
                        }
                        _ => anyhow::bail!(
                            "AI 辅助未启用（请在「AI 辅助」页配置并开启，或将节点的未启用策略改为 skip / no_branch）"
                        ),
                    };
                }
                if !try_consume_atomic_budget(explicit_ai_budget) {
                    anyhow::bail!("单次脚本运行的 AI 动态节点调用次数已达安全上限 (10 次)");
                }

                let frame = capture_normalized_1080p(driver).await?;
                let focus =
                    crop_focus_element_frame(data_root, script, &frame, element_id.as_deref());

                if mode == "branch" {
                    match evaluate_ai_boolean_judgment(
                        data_root,
                        &script.game_id,
                        &frame,
                        focus.as_ref(),
                        prompt,
                    )
                    .await
                    {
                        Ok((matched, reason)) => {
                            let branch = if matched { yes_steps } else { no_steps };
                            let bname = if matched { "YES" } else { "NO" };
                            let mut logs = Vec::with_capacity(branch.len());
                            for sub in branch {
                                logs.push(
                                    execute_visual_step_on_driver(
                                        driver,
                                        data_root,
                                        script,
                                        sub,
                                        ai_recovery_budget,
                                        explicit_ai_budget,
                                        cancel_rx,
                                    )
                                    .await?,
                                );
                            }
                            Ok(format!(
                                "AI 动态判断={bname} ({reason}) => {}",
                                if logs.is_empty() {
                                    "无子动作".to_owned()
                                } else {
                                    logs.join(" → ")
                                }
                            ))
                        }
                        Err(err) => match on_unavailable.as_str() {
                            "skip" => Ok(format!("AI 请求失败({err})，按 skip 策略安全跳过")),
                            "no_branch" => {
                                let mut logs = Vec::new();
                                for sub in no_steps {
                                    logs.push(
                                        execute_visual_step_on_driver(
                                            driver,
                                            data_root,
                                            script,
                                            sub,
                                            ai_recovery_budget,
                                            explicit_ai_budget,
                                            cancel_rx,
                                        )
                                        .await?,
                                    );
                                }
                                Ok(format!(
                                    "AI 请求失败({err})，按策略降级 NO 分支: {}",
                                    logs.join(" → ")
                                ))
                            }
                            _ => Err(err),
                        },
                    }
                } else {
                    let zones = forbidden_zones_for_game(data_root, &script.game_id);
                    let dec = match consult_script_ai_action(
                        data_root,
                        &script.game_id,
                        &frame,
                        focus.as_ref(),
                        prompt,
                        "执行脚本 AI 动态辅助动作节点",
                        &zones,
                    )
                    .await
                    {
                        Ok(d) => d,
                        Err(err) => {
                            if on_unavailable == "skip" {
                                return Ok(format!("AI 请求失败({err})，按 skip 策略跳过"));
                            }
                            return Err(err);
                        }
                    };
                    match dec.verdict {
                        ScriptAiVerdict::Skip => Ok(format!(
                            "AI 动态节点判断跳过：{} ({})",
                            dec.diagnosis, dec.reason
                        )),
                        ScriptAiVerdict::Wait(ms) => {
                            if !*dry_run {
                                sleep_cancelable(ms, cancel_rx).await;
                            }
                            Ok(format!("AI 动态节点等待 {ms}ms：{}", dec.diagnosis))
                        }
                        ScriptAiVerdict::Tap(pt) => {
                            let allow_cancel = dec.reason.contains("取消")
                                || dec.reason.contains("关闭")
                                || dec.reason.contains("關閉");
                            verify_point_zero_paid_currency(
                                &script.game_id,
                                &frame,
                                pt,
                                allow_cancel,
                            )?;
                            if *dry_run {
                                return Ok(format!(
                                    "[Dry-Run AI 动态节点] 建议点击 ({:.0},{:.0})：{} ({})",
                                    pt.x, pt.y, dec.diagnosis, dec.reason
                                ));
                            }
                            driver.tap(pt, Duration::from_millis(75)).await?;
                            sleep_cancelable(850, cancel_rx).await;
                            Ok(format!(
                                "AI 动态节点已点击 ({:.0},{:.0})：{} ({})",
                                pt.x, pt.y, dec.diagnosis, dec.reason
                            ))
                        }
                        ScriptAiVerdict::Abort(msg) => {
                            anyhow::bail!("AI 动态节点安全中止：{} ({msg})", dec.diagnosis)
                        }
                    }
                }
            }
            ScriptStep::Wait { ms, .. } => {
                let clamped = (*ms).min(core_engine::MAX_WAIT_STEP_MS);
                sleep_cancelable(clamped, cancel_rx).await;
                Ok(format!("等待 {clamped}ms"))
            }
            ScriptStep::Note { message, .. } => {
                log_info("script", format!("[{}] {message}", script.id));
                Ok(message.clone())
            }
            other => anyhow::bail!(
                "嵌套控制流块内仅支持视觉动作/条件/等待/备注步骤，不支持嵌套重型任务 `{}`",
                other.kind_name()
            ),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ephemeris_plugin_sdk::AccountProfileId;
    use serde_json::json;

    #[tokio::test]
    async fn script_storage_crud_and_dry_run_preview_work_end_to_end() {
        let tmp = std::env::temp_dir().join(format!("eph-script-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let listed = list_scripts(&tmp).unwrap();
        assert!(
            listed.scripts.len() >= 3,
            "builtin scripts should be seeded"
        );

        // Save custom script
        let custom = json!({
            "schema_version": "ephemeris.script.v1",
            "id": "my-custom-check",
            "name": "自定义检查脚本",
            "version": "1.0.0",
            "game_id": "game-fgo-cn",
            "description": "测试脚本保存与预览",
            "steps": [
                { "kind": "note", "label": "开始", "enabled": true, "message": "hello" },
                { "kind": "compute_duplicate_stats", "label": "统计", "enabled": true, "servant_keep_target": 5, "ce_keep_target": 5, "cc_keep_target": 1 },
                { "kind": "wait", "label": "短暂等待", "enabled": true, "ms": 10 }
            ]
        });
        let saved = save_script_json(&tmp, &custom).unwrap();
        assert_eq!(saved.id, "my-custom-check");

        let ledger = LedgerStore::open_in_memory(&tmp).unwrap();
        let run_res = run_task_script(
            &ScriptRunParams {
                script_id: Some("my-custom-check".into()),
                script_json: None,
                account_profile_id: AccountProfileId::new("acc-main"),
                device_uri: None,
                dry_run: true,
            },
            &ledger,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
        assert!(run_res.succeeded);
        assert!(run_res.dry_run);
        assert_eq!(run_res.steps.len(), 3);
        assert!(run_res.steps.iter().all(|s| s.status == "PREVIEW_OK"));

        // Live execution of note + duplicate_stats + wait (no device needed!)
        let live_res = run_task_script(
            &ScriptRunParams {
                script_id: Some("my-custom-check".into()),
                script_json: None,
                account_profile_id: AccountProfileId::new("acc-main"),
                device_uri: None,
                dry_run: false,
            },
            &ledger,
            None,
            |_, _| {},
        )
        .await
        .unwrap();
        assert!(live_res.succeeded);
        assert!(live_res.steps.iter().all(|s| s.status == "COMPLETED"));

        // Builtin cannot be deleted; custom can be deleted
        assert!(delete_script(&tmp, "fgo-cn-full-audit").is_err());
        assert!(delete_script(&tmp, "my-custom-check").unwrap());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn priority_loop_claims_gold_button_then_closes_on_grey_frame() {
        use crate::script_elements::crop_and_save_element;
        use core_engine::{
            ConditionMatchMode, PriorityRule, VisualCondition, SCRIPT_SCHEMA_VERSION_V2,
        };
        use core_hal::{encode_rgba_to_png, MockReplayDriver, RgbaFrame};
        use core_ipc::{ScriptCropElementParams, ScriptRectDto};

        let tmp = std::env::temp_dir().join(format!(
            "eph-priority-loop-test-{}",
            core_ledger::now_epoch_ms()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let paint_glyphs =
            |buf: &mut [u8], x0: usize, y0: usize, rw: usize, rh: usize, ink: [u8; 4]| {
                for gx in (x0 + 12..x0 + rw - 12).step_by(16) {
                    for y in (y0 + 8)..(y0 + rh - 8) {
                        for x in gx..(gx + 4) {
                            let i = (y * 1920 + x) * 4;
                            buf[i..i + 4].copy_from_slice(&ink);
                        }
                    }
                }
            };
        let fill = |buf: &mut [u8], x0: usize, y0: usize, rw: usize, rh: usize, c: [u8; 4]| {
            for y in y0..(y0 + rh) {
                for x in x0..(x0 + rw) {
                    let i = (y * 1920 + x) * 4;
                    buf[i..i + 4].copy_from_slice(&c);
                }
            }
        };

        // Frame 1: Gold active Claim button at (1520, 880, 220, 72) + Top-right X button at (1772, 60, 56, 56)
        let mut f1 = vec![42u8; 1920 * 1080 * 4];
        fill(&mut f1, 1520, 880, 220, 72, [222, 174, 62, 255]);
        paint_glyphs(&mut f1, 1520, 880, 220, 72, [38, 24, 10, 255]);
        fill(&mut f1, 1772, 60, 56, 56, [75, 78, 86, 255]);
        paint_glyphs(&mut f1, 1772, 60, 56, 56, [242, 242, 248, 255]);

        // Frame 2: Greyed-out Claim button (same glyphs, cold grey fill) + Top-right X button
        let mut f2 = f1.clone();
        fill(&mut f2, 1520, 880, 220, 72, [96, 98, 102, 255]);
        paint_glyphs(&mut f2, 1520, 880, 220, 72, [48, 48, 52, 255]);

        let f1_path = tmp.join("f1.png");
        encode_rgba_to_png(
            &RgbaFrame {
                width: 1920,
                height: 1080,
                data: f1.clone(),
                timestamp_ms: 0,
            },
            &f1_path,
        )
        .unwrap();

        crop_and_save_element(
            &tmp,
            &ScriptCropElementParams {
                game_id: "game-mementomori".into(),
                image_path: f1_path.to_string_lossy().into_owned(),
                element_id: Some("claim_btn".into()),
                name: "领取".into(),
                kind: "button".into(),
                rect: ScriptRectDto {
                    x: 1520.0,
                    y: 880.0,
                    width: 220.0,
                    height: 72.0,
                },
                pad_x: Some(30.0),
                pad_y: Some(24.0),
                min_score: Some(0.60),
            },
        )
        .unwrap();
        crop_and_save_element(
            &tmp,
            &ScriptCropElementParams {
                game_id: "game-mementomori".into(),
                image_path: f1_path.to_string_lossy().into_owned(),
                element_id: Some("close_x".into()),
                name: "关闭X".into(),
                kind: "button".into(),
                rect: ScriptRectDto {
                    x: 1772.0,
                    y: 60.0,
                    width: 56.0,
                    height: 56.0,
                },
                pad_x: Some(24.0),
                pad_y: Some(24.0),
                min_score: Some(0.60),
            },
        )
        .unwrap();

        let driver = MockReplayDriver::from_frames(
            "mock://0",
            "Mock MM",
            vec![
                RgbaFrame {
                    width: 1920,
                    height: 1080,
                    data: f1,
                    timestamp_ms: 1,
                },
                RgbaFrame {
                    width: 1920,
                    height: 1080,
                    data: f2,
                    timestamp_ms: 2,
                },
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();

        let step = ScriptStep::PriorityLoop {
            label: "签到循环".into(),
            enabled: true,
            max_rounds: 5,
            round_settle_ms: 100,
            rules: vec![
                PriorityRule {
                    label: "金色领取".into(),
                    match_mode: ConditionMatchMode::All,
                    conditions: vec![VisualCondition::ElementPresent {
                        element_id: "claim_btn".into(),
                        min_score: Some(0.60),
                        search_rect: None,
                        require_active_gold: true,
                        require_enabled: false,
                        negate: false,
                    }],
                    steps: vec![ScriptStep::UiAction {
                        label: "点领取".into(),
                        enabled: true,
                        dry_run: false,
                        action: "tap_element".into(),
                        element_id: Some("claim_btn".into()),
                        search_rect: None,
                        min_score: None,
                        wait_appear_ms: 0,
                        post_delay_ms: 10,
                        optional: false,
                        require_enabled: false,
                        require_active_gold: true,
                        protect_paid_currency: true,
                        ai_fallback_on_fail: true,
                    }],
                    break_after: false,
                },
                PriorityRule {
                    label: "点X关闭".into(),
                    match_mode: ConditionMatchMode::All,
                    conditions: vec![VisualCondition::ElementPresent {
                        element_id: "close_x".into(),
                        min_score: Some(0.60),
                        search_rect: None,
                        require_active_gold: false,
                        require_enabled: false,
                        negate: false,
                    }],
                    steps: vec![ScriptStep::UiAction {
                        label: "点关闭X".into(),
                        enabled: true,
                        dry_run: false,
                        action: "tap_element".into(),
                        element_id: Some("close_x".into()),
                        search_rect: None,
                        min_score: None,
                        wait_appear_ms: 0,
                        post_delay_ms: 10,
                        optional: false,
                        require_enabled: false,
                        require_active_gold: false,
                        protect_paid_currency: true,
                        ai_fallback_on_fail: true,
                    }],
                    break_after: true,
                },
            ],
            ai_fallback_when_stuck: true,
        };

        let script = TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION_V2.into(),
            id: "test-signin".into(),
            name: "测试签到".into(),
            version: "1.0.0".into(),
            game_id: "game-mementomori".into(),
            description: String::new(),
            builtin: false,
            elements: vec![],
            steps: vec![step.clone()],
        };

        let rec_budget = AtomicU32::new(0);
        let exp_budget = AtomicU32::new(4);
        let out = execute_visual_step_on_driver(
            &driver,
            &tmp,
            &script,
            &step,
            &rec_budget,
            &exp_budget,
            None,
        )
        .await
        .expect("priority loop run");
        assert!(out.contains("R1[金色领取"), "unexpected trace: {out}");
        assert!(out.contains("R2[点X关闭"), "unexpected trace: {out}");
        assert!(out.contains("触发break退出"), "unexpected trace: {out}");

        // Also verify `AiDecision` fallback policies (`skip` vs Fail-Closed `abort`) when AI is disabled
        let ai_skip_step = ScriptStep::AiDecision {
            label: "AI 节点跳过测试".into(),
            enabled: true,
            dry_run: true,
            mode: "branch".into(),
            prompt: "判断是否有剩余奖励".into(),
            element_id: None,
            on_unavailable: "skip".into(),
            yes_steps: vec![ScriptStep::Note {
                label: "yes".into(),
                enabled: true,
                message: "yes".into(),
            }],
            no_steps: vec![],
            protect_paid_currency: true,
        };
        let skip_out = execute_visual_step_on_driver(
            &driver,
            &tmp,
            &script,
            &ai_skip_step,
            &rec_budget,
            &exp_budget,
            None,
        )
        .await
        .expect("ai skip fallback");
        assert!(skip_out.contains("skip"));

        let ai_abort_step = ScriptStep::AiDecision {
            label: "AI 节点中止测试".into(),
            enabled: true,
            dry_run: true,
            mode: "branch".into(),
            prompt: "判断是否有剩余奖励".into(),
            element_id: None,
            on_unavailable: "abort".into(),
            yes_steps: vec![ScriptStep::Note {
                label: "yes".into(),
                enabled: true,
                message: "yes".into(),
            }],
            no_steps: vec![],
            protect_paid_currency: true,
        };
        assert!(
            execute_visual_step_on_driver(
                &driver,
                &tmp,
                &script,
                &ai_abort_step,
                &rec_budget,
                &exp_budget,
                None,
            )
            .await
            .is_err(),
            "abort policy must fail-closed when AI is not configured"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
