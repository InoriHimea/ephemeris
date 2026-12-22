//! Princess Connect! Re:Dive TW (`tw.sonet.princessconnect`, So-net `zh-TW`) live visual
//! inspector, persistent anchor store (`~/.ephemeris/pcr_tw_anchors.json`), and safe Tier-1
//! daily harvest runner (`game-pcr-tw` / `pcr-daily-routine`).
//!
//! Safety guarantees enforced on every run:
//! 1. `dry_run: true` by default — produces red-dot telemetry, anchor debug overlay PNG, and
//!    complete planned tap trace with ZERO device mutations.
//! 2. Uncalibrated guard — refuses live taps while `pcr_tw_anchors.json` has `calibrated == false`
//!    unless explicitly overridden via `allow_uncalibrated_live = true`.
//! 3. Pre-flight blocking-modal clearance — safely dismisses login bonus / announcement popups
//!    before red-dot scanning and Stage 1; fails closed after `MAX_PREFLIGHT_DISMISS_ATTEMPTS`
//!    if the bottom navigation bar never appears.
//! 4. Zero-Jewel-Spend guard — scans `jewel_guard_roi_key` on a fresh 1080p frame right before
//!    every sweep button that could turn into a jewel-spend prompt.
//! 5. Forbidden-zone runtime re-check — verifies even post-jitter coordinates never enter
//!    Gacha / Jewel Top-up / Stamina / Mana refill regions.
//! 6. Panic-stop (`cancel_rx`) checked before every stage and every tap, plus SQLite audit trail.

use crate::live_runner::ensure_account_profile;
use crate::runtime_log::{log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{
    decode_png_to_rgba, encode_rgba_to_png, open_live_driver_for, AppDisplayHint, DeviceDriver,
    RgbaFrame, ViewportCalibrator,
};
use core_ipc::{
    PcrAnchorProbeDto, PcrAnchorProfileResult, PcrAnchorProfileSaveParams, PcrAnchorSetParams,
    PcrDailyHarvestParams, PcrDailyHarvestResult, PcrInspectParams, PcrInspectResult,
    PcrStageOutcomeDto,
};
use core_ledger::{now_epoch_ms, AuditEventType, LedgerStore};
use core_vision::{detect_diamond_icon_in_rect, detect_red_dot_in_rect, is_button_enabled};
use ephemeris_plugin_sdk::{LogicalPoint, LogicalRect, SessionId, LOGICAL_HEIGHT, LOGICAL_WIDTH};
use game_pcr_tw::{
    inspect_pcr_frame, PcrAnchorProfile, PcrFrameDiagnostic, PcrScreenState, GAME_ID,
};
use pcr_daily_routine::{plan_pcr_daily_harvest, PcrDailyConfig, PcrDailyTaskId, PLUGIN_ID};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const PCR_ANCHORS_FILENAME: &str = "pcr_tw_anchors.json";
const MAX_PREFLIGHT_DISMISS_ATTEMPTS: usize = 8;

/// Returns `<data_root>/pcr_tw_anchors.json`.
pub fn pcr_anchors_path(data_root: &Path) -> PathBuf {
    data_root.join(PCR_ANCHORS_FILENAME)
}

/// Loads `~/.ephemeris/pcr_tw_anchors.json`, auto-seeding the default `1920x1080` TW template
/// if missing and merging any newly introduced anchor keys.
pub fn load_pcr_anchor_profile(data_root: &Path) -> Result<PcrAnchorProfile> {
    let path = pcr_anchors_path(data_root);
    if !path.is_file() {
        let default_profile = PcrAnchorProfile::default_tw_sonet();
        let _ = save_pcr_anchor_profile_raw(data_root, &default_profile);
        return Ok(default_profile);
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("讀取公主連結台服錨點配置失敗: {}", path.display()))?;
    let mut parsed: PcrAnchorProfile = serde_json::from_str(&raw)
        .with_context(|| format!("解析公主連結台服錨點 JSON 失敗: {}", path.display()))?;
    parsed.merge_missing_defaults();
    Ok(parsed)
}

fn save_pcr_anchor_profile_raw(data_root: &Path, profile: &PcrAnchorProfile) -> Result<PathBuf> {
    std::fs::create_dir_all(data_root)?;
    let path = pcr_anchors_path(data_root);
    let pretty = serde_json::to_string_pretty(profile)?;
    std::fs::write(&path, pretty)?;
    Ok(path)
}

fn build_profile_result(
    data_root: &Path,
    profile: &PcrAnchorProfile,
) -> Result<PcrAnchorProfileResult> {
    Ok(PcrAnchorProfileResult {
        config_path: pcr_anchors_path(data_root).to_string_lossy().into_owned(),
        profile_json: serde_json::to_value(profile)?,
        calibrated: profile.calibrated,
        server_region: profile.server_region.clone(),
        locale: profile.locale.clone(),
        server_name: profile.server_name.clone(),
        anchor_count: profile.anchors.len(),
        forbidden_zone_count: profile.forbidden_zones.len(),
    })
}

/// Returns the current `PcrAnchorProfile` for RPC / CLI / GUI editing.
pub fn get_pcr_anchor_profile_dto(data_root: &Path) -> Result<PcrAnchorProfileResult> {
    let profile = load_pcr_anchor_profile(data_root)?;
    build_profile_result(data_root, &profile)
}

/// Validates and saves a full `PcrAnchorProfile` JSON object.
pub fn save_pcr_anchor_profile_dto(
    data_root: &Path,
    params: &PcrAnchorProfileSaveParams,
) -> Result<PcrAnchorProfileResult> {
    let mut profile: PcrAnchorProfile = serde_json::from_value(params.profile_json.clone())
        .context("PcrAnchorProfile JSON 結構不合法")?;
    profile.merge_missing_defaults();
    let check_cfg = PcrDailyConfig::default();
    plan_pcr_daily_harvest(&check_cfg, &profile).map_err(|e| anyhow::anyhow!(e))?;
    save_pcr_anchor_profile_raw(data_root, &profile)?;
    log_info(
        "pcr_tw",
        format!(
            "已儲存公主連結台服錨點配置 (calibrated={} · {} 個錨點)",
            profile.calibrated,
            profile.anchors.len()
        ),
    );
    build_profile_result(data_root, &profile)
}

/// Updates a single named anchor (and optionally toggles `calibrated`) inside `pcr_tw_anchors.json`.
pub fn set_single_pcr_anchor(
    data_root: &Path,
    params: &PcrAnchorSetParams,
) -> Result<PcrAnchorProfileResult> {
    let mut profile = load_pcr_anchor_profile(data_root)?;
    let rect = LogicalRect::new(params.x, params.y, params.width, params.height);
    profile.set_anchor(params.key.trim(), rect);
    if let Some(cal) = params.mark_calibrated {
        profile.calibrated = cal;
    }
    let check_cfg = PcrDailyConfig::default();
    plan_pcr_daily_harvest(&check_cfg, &profile).map_err(|e| anyhow::anyhow!(e))?;
    save_pcr_anchor_profile_raw(data_root, &profile)?;
    log_info(
        "pcr_tw",
        format!(
            "已更新錨點 `{}` -> ({:.0},{:.0} {:.0}x{:.0}) [calibrated={}]",
            params.key, rect.x, rect.y, rect.width, rect.height, profile.calibrated
        ),
    );
    build_profile_result(data_root, &profile)
}

/// Resets `pcr_tw_anchors.json` back to the built-in `1920x1080` TW template.
pub fn reset_pcr_anchor_profile(data_root: &Path) -> Result<PcrAnchorProfileResult> {
    let profile = PcrAnchorProfile::default_tw_sonet();
    save_pcr_anchor_profile_raw(data_root, &profile)?;
    log_info("pcr_tw", "已重置公主連結台服錨點為預設 1920x1080 繁中模板");
    build_profile_result(data_root, &profile)
}

fn draw_overlay_rect(rgba: &mut [u8], width: u32, height: u32, rect: LogicalRect, color_rgba: u32) {
    let sx = width as f64 / LOGICAL_WIDTH as f64;
    let sy = height as f64 / LOGICAL_HEIGHT as f64;
    let x0 = ((rect.x as f64) * sx)
        .round()
        .clamp(0.0, (width - 1) as f64) as u32;
    let y0 = ((rect.y as f64) * sy)
        .round()
        .clamp(0.0, (height - 1) as f64) as u32;
    let x1 = (((rect.x + rect.width) as f64) * sx)
        .round()
        .clamp(0.0, (width - 1) as f64) as u32;
    let y1 = (((rect.y + rect.height) as f64) * sy)
        .round()
        .clamp(0.0, (height - 1) as f64) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let r = ((color_rgba >> 24) & 0xFF) as u8;
    let g = ((color_rgba >> 16) & 0xFF) as u8;
    let b = ((color_rgba >> 8) & 0xFF) as u8;
    let a = (color_rgba & 0xFF) as u8;
    let px = [r, g, b, a];
    let thickness = 3u32;

    for t in 0..thickness {
        let yt = (y0 + t).min(y1);
        let yb = y1.saturating_sub(t).max(y0);
        for x in x0..=x1 {
            let idx_t = ((yt as usize) * (width as usize) + (x as usize)) * 4;
            let idx_b = ((yb as usize) * (width as usize) + (x as usize)) * 4;
            rgba[idx_t..idx_t + 4].copy_from_slice(&px);
            rgba[idx_b..idx_b + 4].copy_from_slice(&px);
        }
        let xl = (x0 + t).min(x1);
        let xr = x1.saturating_sub(t).max(x0);
        for y in y0..=y1 {
            let idx_l = ((y as usize) * (width as usize) + (xl as usize)) * 4;
            let idx_r = ((y as usize) * (width as usize) + (xr as usize)) * 4;
            rgba[idx_l..idx_l + 4].copy_from_slice(&px);
            rgba[idx_r..idx_r + 4].copy_from_slice(&px);
        }
    }
}

fn render_pcr_overlay_png(
    norm: &RgbaFrame,
    overlays: &[ephemeris_plugin_sdk::RoiOverlayBox],
    out_path: &Path,
) -> Result<()> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut canvas = norm.data.clone();
    for ov in overlays {
        draw_overlay_rect(&mut canvas, norm.width, norm.height, ov.rect, ov.color_rgba);
    }
    let frame = RgbaFrame {
        width: norm.width,
        height: norm.height,
        data: canvas,
        timestamp_ms: norm.timestamp_ms,
    };
    encode_rgba_to_png(&frame, out_path)?;
    Ok(())
}

/// Read-only visual inspection of a live MuMu 12 PCR TW frame or local PNG screenshot.
pub async fn inspect_pcr_device_or_image(
    params: &PcrInspectParams,
    data_root: &Path,
) -> Result<PcrInspectResult> {
    let t0 = Instant::now();
    let profile = load_pcr_anchor_profile(data_root)?;

    let (source, transport, raw_frame) = if let Some(img_path) = params.image_path.as_deref() {
        let p = Path::new(img_path);
        let frame = decode_png_to_rgba(p, now_epoch_ms().max(0) as u64)
            .with_context(|| format!("讀取本地截圖失敗: {}", p.display()))?;
        (img_path.to_owned(), "local_png".to_owned(), frame)
    } else if let Some(device_uri) = params.device_uri.as_deref() {
        let opened = open_live_driver_for(device_uri, &AppDisplayHint::PCR_TW)
            .await
            .with_context(|| format!("無法開啟裝置 {device_uri}"))?;
        let frame = opened.driver.capture_rgba_frame().await?;
        (device_uri.to_owned(), opened.transport, frame)
    } else {
        anyhow::bail!("pcr.inspect 需要提供 device_uri 或 image_path");
    };

    let phys_w = raw_frame.width;
    let phys_h = raw_frame.height;
    let cal = ViewportCalibrator::calibrate_frame(&raw_frame)?;
    let norm = ViewportCalibrator::normalize_frame_to_1080p(&raw_frame, &cal.transform)?;
    let diag = inspect_pcr_frame(&norm.data, norm.width, norm.height, &profile);

    let debug_dir = data_root.join("pcr_debug");
    let _ = std::fs::create_dir_all(&debug_dir);
    let ts = now_epoch_ms();

    let raw_image_path = {
        let p = debug_dir.join(format!("pcr_inspect_raw_{ts}.png"));
        if encode_rgba_to_png(&norm, &p).is_ok() {
            Some(p.to_string_lossy().into_owned())
        } else {
            None
        }
    };

    let overlay_out = params
        .output_overlay_path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| debug_dir.join(format!("pcr_inspect_overlay_{ts}.png")));
    let overlay_output_path = if render_pcr_overlay_png(&norm, &diag.overlays, &overlay_out).is_ok()
    {
        Some(overlay_out.to_string_lossy().into_owned())
    } else {
        None
    };

    let anchor_probes = diag
        .anchor_probes
        .into_iter()
        .map(|p| PcrAnchorProbeDto {
            key: p.key,
            label_zh_tw: p.label_zh_tw,
            group: p.group,
            x: p.rect.x,
            y: p.rect.y,
            width: p.rect.width,
            height: p.rect.height,
            red_dot_present: p.red_dot.present,
            red_dot_ratio: p.red_dot.red_ratio,
            button_enabled: p.button_enabled,
        })
        .collect();

    Ok(PcrInspectResult {
        source,
        transport,
        physical_width: phys_w,
        physical_height: phys_h,
        screen_state: serde_json::to_value(diag.screen_state)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
        screen_label_zh_tw: diag.screen_label_zh_tw,
        bottom_nav_visible: diag.bottom_nav_visible,
        modal_backdrop_dark: diag.modal_backdrop_dark,
        anchors_calibrated: diag.calibrated,
        active_red_dot_keys: diag.active_red_dot_keys,
        anchor_probes,
        overlays: diag.overlays,
        raw_image_path,
        overlay_output_path,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

/// Deterministic bounded human-like coordinate jitter (`±radius_px`) derived from tap index.
fn bounded_human_jitter(base: LogicalPoint, tap_seq: usize, radius_px: f32) -> LogicalPoint {
    let r = radius_px.clamp(0.0, 12.0);
    if r <= 0.01 {
        return base;
    }
    let hash = (tap_seq as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let nx = (((hash & 0xFFFF) as f32) / 65535.0) * 2.0 - 1.0;
    let ny = ((((hash >> 16) & 0xFFFF) as f32) / 65535.0) * 2.0 - 1.0;
    LogicalPoint::new(
        (base.x + nx * r).clamp(1.0, LOGICAL_WIDTH - 2.0),
        (base.y + ny * r).clamp(1.0, LOGICAL_HEIGHT - 2.0),
    )
}

#[allow(clippy::too_many_arguments)]
async fn tap_guarded_anchor(
    driver: &dyn DeviceDriver,
    profile: &PcrAnchorProfile,
    anchor_key: &str,
    label: &str,
    jitter_radius_px: f32,
    settle_ms: u64,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<bool> {
    let Some(target) = profile.anchor_center(anchor_key) else {
        log_warn(
            "pcr_tw",
            format!("前置清理缺少錨點 `{anchor_key}`，跳過「{label}」"),
        );
        return Ok(false);
    };
    *tap_seq += 1;
    let jittered = bounded_human_jitter(target, *tap_seq, jitter_radius_px);
    if let Some(zone) = profile.point_in_forbidden_zone(jittered) {
        log_warn(
            "pcr_tw",
            format!(
                "前置清理禁區攔截：`{label}` ({:.1},{:.1}) 落入 `{}`，已跳過",
                jittered.x, jittered.y, zone.id
            ),
        );
        return Ok(false);
    }
    driver.tap(jittered, Duration::from_millis(75)).await?;
    *total_executed_taps += 1;
    tokio::time::sleep(Duration::from_millis(settle_ms)).await;
    Ok(true)
}

/// Clears blocking startup modals (daily login bonus, announcements, reward popups) before
/// entering the PCR TW daily harvest stage loop, ensuring the bottom nav bar is visible.
#[allow(clippy::too_many_arguments)]
async fn clear_pcr_blocking_modals_before_hub<F>(
    driver: &dyn DeviceDriver,
    profile: &PcrAnchorProfile,
    cfg: &PcrDailyConfig,
    debug_dir: &Path,
    ts: i64,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut cur_norm: RgbaFrame,
    mut cur_diag: PcrFrameDiagnostic,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
    on_progress: &mut F,
) -> Result<(RgbaFrame, PcrFrameDiagnostic)>
where
    F: FnMut(String, u8),
{
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());

    for attempt in 0..MAX_PREFLIGHT_DISMISS_ATTEMPTS {
        if cur_diag.bottom_nav_visible && !cur_diag.modal_backdrop_dark {
            if attempt > 0 {
                log_info(
                    "pcr_tw",
                    format!(
                        "前置彈窗清理完成（共 {attempt} 輪），已進入可導航畫面「{}」",
                        cur_diag.screen_label_zh_tw
                    ),
                );
            }
            return Ok((cur_norm, cur_diag));
        }
        if is_cancelled() {
            log_warn("pcr_tw", "前置彈窗清理階段收到急停信號，立即中止");
            return Ok((cur_norm, cur_diag));
        }

        on_progress(
            format!(
                "前置清理：偵測到「{}」，嘗試安全關閉並進入主頁 ({}/{})...",
                cur_diag.screen_label_zh_tw,
                attempt + 1,
                MAX_PREFLIGHT_DISMISS_ATTEMPTS
            ),
            8,
        );

        let settle = cfg.step_delay_ms;
        let (key, label) = match cur_diag.screen_state {
            PcrScreenState::LoginBonusOrNoticePopup => match attempt % 3 {
                0 => ("modal_close", "關閉登入獎勵/公告彈窗"),
                1 => ("login_bonus_skip", "跳過登入獎勵動畫"),
                _ => ("reward_dismiss_tap", "點擊安全區關閉提示"),
            },
            PcrScreenState::RewardPopup => match attempt % 2 {
                0 => ("reward_dismiss_tap", "關閉獎勵結算彈窗"),
                _ => ("modal_close", "關閉結算視窗"),
            },
            _ => match attempt % 3 {
                0 => ("modal_close", "嘗試關閉遮擋視窗"),
                1 => ("login_bonus_skip", "嘗試跳過過場動畫"),
                _ => ("reward_dismiss_tap", "嘗試點擊安全區繼續"),
            },
        };

        log_info("pcr_tw", format!("前置清理：{label} ({key})"));
        tap_guarded_anchor(
            driver,
            profile,
            key,
            label,
            cfg.jitter_radius_px,
            settle,
            tap_seq,
            total_executed_taps,
        )
        .await?;

        let next_raw = driver.capture_rgba_frame().await?;
        let next_cal = ViewportCalibrator::calibrate_frame(&next_raw)?;
        cur_norm = ViewportCalibrator::normalize_frame_to_1080p(&next_raw, &next_cal.transform)?;
        cur_diag = inspect_pcr_frame(&cur_norm.data, cur_norm.width, cur_norm.height, profile);
    }

    if cur_diag.bottom_nav_visible && !cur_diag.modal_backdrop_dark {
        return Ok((cur_norm, cur_diag));
    }

    let stuck_path = debug_dir.join(format!("pcr_preflight_stuck_{ts}.png"));
    let _ = encode_rgba_to_png(&cur_norm, &stuck_path);
    anyhow::bail!(
        "前置彈窗清理逾時：已嘗試 {} 次關閉，畫面仍停留在「{}」（bottom_nav_visible={}，調試截圖：{}）。已 Fail-Closed 中止，請確認畫面或手動切回主頁面後重試。",
        MAX_PREFLIGHT_DISMISS_ATTEMPTS,
        cur_diag.screen_label_zh_tw,
        cur_diag.bottom_nav_visible,
        stuck_path.display()
    );
}

/// Core testable Princess Connect! Re:Dive TW daily harvest engine over any `DeviceDriver`.
pub async fn run_pcr_daily_harvest_with_driver<F>(
    driver: &dyn DeviceDriver,
    params: &PcrDailyHarvestParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut on_progress: F,
) -> Result<PcrDailyHarvestResult>
where
    F: FnMut(String, u8),
{
    let t0 = Instant::now();
    let data_root = ledger.data_root();
    let profile = load_pcr_anchor_profile(data_root)?;

    let mut parsed_tasks = Vec::new();
    for raw in &params.tasks {
        let Some(tid) = PcrDailyTaskId::parse_id(raw) else {
            anyhow::bail!("未知的公主連結台服收菜項目 `{raw}`");
        };
        parsed_tasks.push(tid);
    }

    let cfg = PcrDailyConfig {
        tasks: parsed_tasks,
        dry_run: params.dry_run,
        allow_jewel_spend: false, // Hard Fail-Closed lock
        require_calibrated_anchors: !params.allow_uncalibrated_live,
        only_when_red_dot_present: params.only_when_red_dot_present,
        jitter_radius_px: 5.0,
        step_delay_ms: params.step_delay_ms.clamp(450, 5_000),
    };

    if !cfg.dry_run && cfg.require_calibrated_anchors && !profile.calibrated {
        anyhow::bail!(
            "安全攔截：{} 尚未標定（calibrated=false）。請先執行 `pcr inspect` 核對 1920x1080 錨點框與 4 大禁區，確認無誤後將 calibrated 設為 true（或明確勾選允許未標定試運行）再執行實機點擊。",
            pcr_anchors_path(data_root).display()
        );
    }

    let planned_stages = plan_pcr_daily_harvest(&cfg, &profile).map_err(|e| anyhow::anyhow!(e))?;
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());

    on_progress("正在截取公主連結台服初始畫面並掃描紅點...".into(), 5);
    let initial_raw = driver.capture_rgba_frame().await?;
    let cal = ViewportCalibrator::calibrate_frame(&initial_raw)?;
    let initial_norm = ViewportCalibrator::normalize_frame_to_1080p(&initial_raw, &cal.transform)?;
    let initial_diag = inspect_pcr_frame(
        &initial_norm.data,
        initial_norm.width,
        initial_norm.height,
        &profile,
    );

    let debug_dir = data_root.join("pcr_debug");
    let _ = std::fs::create_dir_all(&debug_dir);
    let ts = now_epoch_ms();
    let before_overlay_path = {
        let p = debug_dir.join(format!("pcr_harvest_before_{ts}.png"));
        if render_pcr_overlay_png(&initial_norm, &initial_diag.overlays, &p).is_ok() {
            Some(p.to_string_lossy().into_owned())
        } else {
            None
        }
    };

    let total_stages = planned_stages.len();
    let mut completed_stages = 0usize;
    let mut skipped_stages = 0usize;
    let mut total_planned_taps = 0usize;
    let mut total_executed_taps = 0usize;
    let mut jewel_guard_blocks = 0usize;
    let mut stage_outcomes = Vec::with_capacity(total_stages);
    let mut tap_seq = 0usize;

    let working_norm = if !cfg.dry_run
        && (!initial_diag.bottom_nav_visible || initial_diag.modal_backdrop_dark)
    {
        let (cleared_norm, _cleared_diag) = clear_pcr_blocking_modals_before_hub(
            driver,
            &profile,
            &cfg,
            &debug_dir,
            ts,
            cancel_rx,
            initial_norm,
            initial_diag.clone(),
            &mut tap_seq,
            &mut total_executed_taps,
            &mut on_progress,
        )
        .await?;
        cleared_norm
    } else {
        if cfg.dry_run && (!initial_diag.bottom_nav_visible || initial_diag.modal_backdrop_dark) {
            log_info(
                "pcr_tw",
                format!(
                    "Dry-Run 提示：目前畫面為「{}」（底欄被遮擋），實機執行時將先自動清理前置彈窗再開始收菜",
                    initial_diag.screen_label_zh_tw
                ),
            );
        }
        initial_norm
    };

    for (idx, stage) in planned_stages.iter().enumerate() {
        if is_cancelled() {
            log_warn("pcr_tw", "收到急停/取消信號，立即中止公主連結台服收菜");
            stage_outcomes.push(PcrStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "CANCELLED".into(),
                planned_taps: stage.actions.len(),
                executed_taps: 0,
                skipped_disabled_taps: 0,
                blocked_jewel_guard_taps: 0,
                red_dot_seen: None,
                detail: "已依急停/取消指令安全中止".into(),
            });
            break;
        }

        let pct = (10 + ((idx + 1) * 85) / total_stages.max(1)).min(95) as u8;
        on_progress(
            format!(
                "[{}] ({}/{}) {}",
                if cfg.dry_run { "Dry-Run" } else { "實機" },
                idx + 1,
                total_stages,
                stage.title_zh_tw
            ),
            pct,
        );

        let red_dot_seen = stage.red_dot_anchor_key.as_deref().and_then(|key| {
            profile.anchors.get(key).map(|&rect| {
                detect_red_dot_in_rect(
                    &working_norm.data,
                    working_norm.width,
                    working_norm.height,
                    rect,
                )
                .present
            })
        });

        total_planned_taps += stage.actions.len();

        if cfg.only_when_red_dot_present && red_dot_seen == Some(false) {
            skipped_stages += 1;
            stage_outcomes.push(PcrStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "SKIPPED_NO_RED_DOT".into(),
                planned_taps: stage.actions.len(),
                executed_taps: 0,
                skipped_disabled_taps: 0,
                blocked_jewel_guard_taps: 0,
                red_dot_seen,
                detail: "入口錨點未偵測到紅點，按設定安全跳過".into(),
            });
            continue;
        }

        if cfg.dry_run {
            completed_stages += 1;
            let action_summary: Vec<String> = stage
                .actions
                .iter()
                .map(|a| format!("{}({:.0},{:.0})", a.label_zh_tw, a.target.x, a.target.y))
                .collect();
            stage_outcomes.push(PcrStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "DRY_RUN_PLANNED".into(),
                planned_taps: stage.actions.len(),
                executed_taps: 0,
                skipped_disabled_taps: 0,
                blocked_jewel_guard_taps: 0,
                red_dot_seen,
                detail: format!(
                    "預演 {} 步（零點擊）：{}",
                    stage.actions.len(),
                    action_summary.join(" -> ")
                ),
            });
            continue;
        }

        let mut stage_executed = 0usize;
        let mut stage_skipped_disabled = 0usize;
        let mut stage_blocked_jewel = 0usize;
        let mut stage_notes = Vec::new();

        for action in &stage.actions {
            if is_cancelled() {
                stage_notes.push("中途收到急停信號".into());
                break;
            }

            let need_guard_frame =
                action.jewel_guard_roi_key.is_some() || action.skip_if_button_disabled;
            if need_guard_frame {
                let live_raw = driver.capture_rgba_frame().await?;
                let live_cal = ViewportCalibrator::calibrate_frame(&live_raw)?;
                let live_norm =
                    ViewportCalibrator::normalize_frame_to_1080p(&live_raw, &live_cal.transform)?;

                if let Some(guard_key) = action.jewel_guard_roi_key.as_deref() {
                    if let Some(&guard_rect) = profile.anchors.get(guard_key) {
                        let guard = detect_diamond_icon_in_rect(
                            &live_norm.data,
                            live_norm.width,
                            live_norm.height,
                            guard_rect,
                        );
                        if guard.diamond_detected {
                            stage_blocked_jewel += 1;
                            jewel_guard_blocks += 1;
                            log_warn(
                                "pcr_tw",
                                format!(
                                    "零花寶石護欄攔截：`{}` 檢測區 `{guard_key}` 發現寶石圖標 (pixels={}, ratio={:.3})，已跳過點擊",
                                    action.label_zh_tw, guard.crystal_pixel_count, guard.crystal_ratio
                                ),
                            );
                            stage_notes.push(format!("{}[寶石護欄攔截]", action.label_zh_tw));
                            continue;
                        }
                    }
                }

                if action.skip_if_button_disabled {
                    if let Some(&btn_rect) = profile.anchors.get(&action.anchor_key) {
                        let probe = is_button_enabled(
                            &live_norm.data,
                            live_norm.width,
                            live_norm.height,
                            btn_rect,
                        );
                        if !probe.enabled {
                            stage_skipped_disabled += 1;
                            stage_notes.push(format!("{}[按鈕置灰跳過]", action.label_zh_tw));
                            continue;
                        }
                    }
                }
            }

            tap_seq += 1;
            let jittered = bounded_human_jitter(action.target, tap_seq, cfg.jitter_radius_px);
            if let Some(zone) = profile.point_in_forbidden_zone(jittered) {
                log_warn(
                    "pcr_tw",
                    format!(
                        "執行期禁區攔截：`{}` 偏移後 ({:.1},{:.1}) 落入 `{}`，已跳過",
                        action.label_zh_tw, jittered.x, jittered.y, zone.id
                    ),
                );
                stage_notes.push(format!("{}[禁區攔截]", action.label_zh_tw));
                continue;
            }

            driver.tap(jittered, Duration::from_millis(75)).await?;
            stage_executed += 1;
            total_executed_taps += 1;
            tokio::time::sleep(Duration::from_millis(action.settle_ms)).await;
        }

        completed_stages += 1;
        let status = if stage_blocked_jewel > 0 {
            "COMPLETED_WITH_JEWEL_GUARD"
        } else {
            "COMPLETED"
        };
        let detail = if stage_notes.is_empty() {
            format!("已執行 {stage_executed}/{} 步點擊", stage.actions.len())
        } else {
            format!(
                "已執行 {stage_executed}/{} 步（{}）",
                stage.actions.len(),
                stage_notes.join("；")
            )
        };
        stage_outcomes.push(PcrStageOutcomeDto {
            task_id: stage.task_id.as_str().to_owned(),
            title_zh_tw: stage.title_zh_tw.clone(),
            status: status.into(),
            planned_taps: stage.actions.len(),
            executed_taps: stage_executed,
            skipped_disabled_taps: stage_skipped_disabled,
            blocked_jewel_guard_taps: stage_blocked_jewel,
            red_dot_seen,
            detail,
        });
    }

    let after_screenshot_path = if !cfg.dry_run {
        if let Ok(after_raw) = driver.capture_rgba_frame().await {
            if let Ok(after_cal) = ViewportCalibrator::calibrate_frame(&after_raw) {
                if let Ok(after_norm) =
                    ViewportCalibrator::normalize_frame_to_1080p(&after_raw, &after_cal.transform)
                {
                    let p = debug_dir.join(format!("pcr_harvest_after_{}.png", now_epoch_ms()));
                    if encode_rgba_to_png(&after_norm, &p).is_ok() {
                        Some(p.to_string_lossy().into_owned())
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let _ = ensure_account_profile(
        ledger,
        &params.account_profile_id,
        GAME_ID,
        &params.device_uri,
    );

    let audit_summary = format!(
        "pcr_tw_harvest [mode={} stages={}/{} taps={}/{} jewel_blocks={}]",
        if cfg.dry_run { "dry_run" } else { "live" },
        completed_stages,
        total_stages,
        total_executed_taps,
        total_planned_taps,
        jewel_guard_blocks
    );
    let audit_log_id = ledger
        .record_audit_log(
            &params.account_profile_id,
            &SessionId::new(format!("pcr-harvest-{ts}")),
            PLUGIN_ID,
            if cfg.dry_run {
                AuditEventType::ScanCompleted
            } else {
                AuditEventType::LowTierCommit
            },
            &audit_summary,
            &json!({
                "game_id": GAME_ID,
                "device_uri": params.device_uri,
                "server_region": profile.server_region,
                "locale": profile.locale,
                "dry_run": cfg.dry_run,
                "calibrated": profile.calibrated,
            }),
            &json!({
                "total_stages": total_stages,
                "completed_stages": completed_stages,
                "skipped_stages": skipped_stages,
                "total_planned_taps": total_planned_taps,
                "total_executed_taps": total_executed_taps,
                "jewel_guard_blocks": jewel_guard_blocks,
            }),
            before_overlay_path.as_deref(),
            now_epoch_ms(),
        )
        .ok();

    log_info("pcr_tw", audit_summary);
    on_progress("公主連結台服收菜流程結束".into(), 100);

    Ok(PcrDailyHarvestResult {
        account_profile_id: params.account_profile_id.clone(),
        game_id: GAME_ID.to_owned(),
        device_uri: params.device_uri.clone(),
        server_region: profile.server_region,
        locale: profile.locale,
        dry_run: cfg.dry_run,
        anchors_calibrated: profile.calibrated,
        initial_screen_state: serde_json::to_value(initial_diag.screen_state)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
        initial_screen_label_zh_tw: initial_diag.screen_label_zh_tw,
        total_stages,
        completed_stages,
        skipped_stages,
        total_planned_taps,
        total_executed_taps,
        jewel_guard_blocks,
        before_overlay_path,
        after_screenshot_path,
        audit_log_id,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        stages: stage_outcomes,
    })
}

/// Opens the live MuMu 12 / Android driver for `tw.sonet.princessconnect` and executes daily harvest.
pub async fn run_live_pcr_daily_harvest<F>(
    params: &PcrDailyHarvestParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: F,
) -> Result<PcrDailyHarvestResult>
where
    F: FnMut(String, u8),
{
    let opened = open_live_driver_for(&params.device_uri, &AppDisplayHint::PCR_TW)
        .await
        .with_context(|| format!("無法開啟公主連結台服裝置 {}", params.device_uri))?;
    run_pcr_daily_harvest_with_driver(
        opened.driver.as_ref(),
        params,
        ledger,
        cancel_rx,
        on_progress,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_hal::MockReplayDriver;
    use ephemeris_plugin_sdk::AccountProfileId;

    fn synthetic_pcr_home_frame(paint_jewel_on_grotto: bool) -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let profile = PcrAnchorProfile::default_tw_sonet();
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [110, 130, 155, 255];
        }
        // Paint textured pastel bottom nav bar
        for y in 976..1072 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 40..1880 {
                let idx = row + (x as usize) * 4;
                let shade = if (x / 12) % 2 == 0 { 220 } else { 150 };
                data[idx..idx + 4].copy_from_slice(&[shade, shade, shade, 255]);
            }
        }
        let home = profile.anchors["nav_home"];
        for y in (home.y as u32)..((home.y + home.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (home.x as u32)..((home.x + home.width) as u32) {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[255, 210, 80, 255]);
            }
        }
        // Paint enabled gold color on action buttons
        for key in [
            "guildhouse_collect_all",
            "grotto_sweep_button",
            "modal_confirm",
            "present_claim_all",
        ] {
            let r = profile.anchors[key];
            for y in (r.y as u32)..((r.y + r.height) as u32) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (r.x as u32)..((r.x + r.width) as u32) {
                    let idx = row + (x as usize) * 4;
                    data[idx..idx + 4].copy_from_slice(&[232, 185, 72, 255]);
                }
            }
        }
        if paint_jewel_on_grotto {
            let roi = profile.anchors["grotto_sweep_price_roi"];
            for y in (roi.y as u32 + 10)..(roi.y as u32 + 58) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (roi.x as u32 + 24)..(roi.x as u32 + 110) {
                    let idx = row + (x as usize) * 4;
                    data[idx..idx + 4].copy_from_slice(&[75, 210, 255, 255]);
                }
            }
        }
        RgbaFrame {
            width: w,
            height: h,
            data,
            timestamp_ms: 1_700_000_000_000,
        }
    }

    fn synthetic_pcr_login_modal_frame() -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let profile = PcrAnchorProfile::default_tw_sonet();
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [24, 26, 32, 255];
        }
        for y in 180..840 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 460..1460 {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[242, 238, 232, 255]);
            }
        }
        let close = profile.anchors["modal_close"];
        for y in (close.y as u32)..((close.y + close.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (close.x as u32)..((close.x + close.width) as u32) {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[215, 220, 230, 255]);
            }
        }
        RgbaFrame {
            width: w,
            height: h,
            data,
            timestamp_ms: 1_700_000_000_000,
        }
    }

    fn temp_ledger(name: &str) -> (LedgerStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "eph-pcr-test-{name}-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let ledger = LedgerStore::open_in_memory(&dir).expect("open temp ledger");
        (ledger, dir)
    }

    #[tokio::test]
    async fn dry_run_emits_full_8_stage_plan_and_zero_taps() {
        let (ledger, dir) = temp_ledger("dryrun");
        let driver = MockReplayDriver::from_frames(
            "mock://pcr-dryrun",
            "PCR DryRun",
            vec![synthetic_pcr_home_frame(false)],
            true,
        )
        .unwrap();
        let params = PcrDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-pcr"),
            device_uri: "mumu12://0".into(),
            tasks: vec![],
            dry_run: true,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            step_delay_ms: 450,
        };
        let res = run_pcr_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .expect("dry run must succeed");
        assert!(res.dry_run);
        assert_eq!(res.game_id, GAME_ID);
        assert_eq!(res.total_stages, 8);
        assert_eq!(res.completed_stages, 8);
        assert_eq!(res.total_executed_taps, 0);
        assert!(res.total_planned_taps >= 40);
        assert!(driver.recorded_inputs().is_empty());
        assert!(res.before_overlay_path.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_blocks_uncalibrated_profile_fail_closed() {
        let (ledger, dir) = temp_ledger("uncal");
        let driver = MockReplayDriver::from_frames(
            "mock://pcr-uncal",
            "PCR Uncalibrated",
            vec![synthetic_pcr_home_frame(false)],
            true,
        )
        .unwrap();
        let params = PcrDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-pcr"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["guildhouse_collect".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            step_delay_ms: 450,
        };
        let err = run_pcr_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .unwrap_err();
        assert!(err.to_string().contains("尚未標定"));
        assert!(driver.recorded_inputs().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_clears_startup_modal_and_blocks_jewel_guarded_sweep() {
        let (ledger, dir) = temp_ledger("jewel-guard");
        let mut prof = load_pcr_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_pcr_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        let driver = MockReplayDriver::from_frames(
            "mock://pcr-jewel",
            "PCR Jewel Guard",
            vec![
                synthetic_pcr_login_modal_frame(),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
                synthetic_pcr_home_frame(true),
            ],
            false,
        )
        .unwrap();
        let params = PcrDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-pcr"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["grotto_sweep".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            step_delay_ms: 450,
        };
        let res = run_pcr_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .expect("live run clears startup modal and blocks jewel taps");
        assert_eq!(res.initial_screen_state, "login_bonus_or_notice_popup");
        assert_eq!(res.jewel_guard_blocks, 2);
        assert_eq!(res.stages[0].status, "COMPLETED_WITH_JEWEL_GUARD");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_fails_closed_when_startup_modal_stays_stuck() {
        let (ledger, dir) = temp_ledger("stuck");
        let mut prof = load_pcr_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_pcr_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        let driver = MockReplayDriver::from_frames(
            "mock://pcr-stuck",
            "PCR Stuck Modal",
            vec![synthetic_pcr_login_modal_frame()],
            true,
        )
        .unwrap();
        let params = PcrDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-pcr"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["guildhouse_collect".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            step_delay_ms: 450,
        };
        let err = run_pcr_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .unwrap_err();
        assert!(err.to_string().contains("前置彈窗清理逾時"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
