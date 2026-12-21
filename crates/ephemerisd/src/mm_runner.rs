//! MementoMori (Global / Traditional Chinese `zh-TW` / MuMu 12) live visual inspector,
//! persistent anchor calibration store (`~/.ephemeris/mm_anchors.json`), and safe Tier-1 daily
//! harvest trial runner (`FEAT-V2-03`).
//!
//! Safety guarantees enforced on every run:
//! 1. `dry_run: true` by default — produces red-dot telemetry, anchor debug overlay PNG, and
//!    complete planned tap trace with ZERO device mutations.
//! 2. Uncalibrated guard — refuses live taps while `mm_anchors.json` has `calibrated == false`
//!    unless explicitly overridden via `allow_uncalibrated_live = true`.
//! 3. Zero-Diamond-Spend guard — scans `diamond_guard_roi_key` on a fresh 1080p frame right
//!    before every potentially paid button; if a crystal/diamond icon is detected, skips safely.
//! 4. Forbidden-zone runtime re-check — verifies even post-jitter coordinates never enter
//!    Gacha / Diamond Top-Up regions.
//! 5. Panic-stop (`cancel_rx`) checked before every stage and every tap, plus SQLite audit trail.

use crate::live_runner::ensure_account_profile;
use crate::runtime_log::{log_error, log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{
    decode_png_to_rgba, encode_rgba_to_png, open_live_driver_for, AppDisplayHint, DeviceDriver,
    RgbaFrame, ViewportCalibrator,
};
use core_ipc::{
    MmAnchorProbeDto, MmAnchorProfileResult, MmAnchorProfileSaveParams, MmAnchorSetParams,
    MmDailyHarvestParams, MmDailyHarvestResult, MmInspectParams, MmInspectResult,
    MmStageOutcomeDto,
};
use core_ledger::{now_epoch_ms, AuditEventType, LedgerStore};
use core_vision::{
    detect_diamond_icon_in_rect, detect_red_dot_in_rect, is_button_enabled, viewport_diff_ratio,
};
use ephemeris_plugin_sdk::{LogicalPoint, LogicalRect, SessionId, LOGICAL_HEIGHT, LOGICAL_WIDTH};
use game_mementomori::{
    inspect_mm_frame, is_login_bonus_claim_active, MmAnchorProfile, MmFrameDiagnostic,
    MmScreenState, GAME_ID,
};
use mm_daily_routine::{plan_daily_harvest, MmDailyConfig, MmDailyTaskId, PLUGIN_ID};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const MM_ANCHORS_FILENAME: &str = "mm_anchors.json";
const MAX_PREFLIGHT_DISMISS_ATTEMPTS: usize = 8;

/// Safely taps a single named anchor with bounded jitter and runtime forbidden-zone enforcement.
#[allow(clippy::too_many_arguments)]
async fn tap_guarded_anchor(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    anchor_key: &str,
    label: &str,
    jitter_radius_px: f32,
    settle_ms: u64,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<bool> {
    let Some(target) = profile.anchor_center(anchor_key) else {
        log_warn(
            "mementomori",
            format!("前置清理缺少錨點 `{anchor_key}`，跳過「{label}」"),
        );
        return Ok(false);
    };
    *tap_seq += 1;
    let jittered = bounded_human_jitter(target, *tap_seq, jitter_radius_px);
    if let Some(zone) = profile.point_in_forbidden_zone(jittered) {
        log_warn(
            "mementomori",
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

/// Clears blocking startup modals (Monthly Login Bonus, announcements, reward popups) before
/// entering the daily harvest stage loop, ensuring the bottom navigation bar is visible.
///
/// Safety guarantees:
/// - On `LoginBonusModal`, scans `login_bonus_claim` with the zero-diamond guard first; if a
///   diamond icon is detected (e.g. paid retroactive check-in 補簽), refuses to tap claim and
///   taps `login_bonus_cancel` (`取消`) instead.
/// - Never taps right-side purchase buttons on unknown/notice popups; cycles only safe dismiss
///   anchors (`reward_dismiss_tap`, `modal_close`, `login_bonus_cancel`).
/// - Fails closed after `MAX_PREFLIGHT_DISMISS_ATTEMPTS` if the bottom nav bar still does not appear.
#[allow(clippy::too_many_arguments)]
async fn clear_blocking_modals_before_hub<F>(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    cfg: &MmDailyConfig,
    debug_dir: &Path,
    ts: i64,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut cur_norm: RgbaFrame,
    mut cur_diag: MmFrameDiagnostic,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
    diamond_guard_blocks: &mut usize,
    on_progress: &mut F,
) -> Result<(RgbaFrame, MmFrameDiagnostic)>
where
    F: FnMut(String, u8),
{
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let mut attempted_login_claim = false;

    for attempt in 0..MAX_PREFLIGHT_DISMISS_ATTEMPTS {
        if cur_diag.bottom_nav_visible && !cur_diag.modal_backdrop_dark {
            if attempt > 0 {
                log_info(
                    "mementomori",
                    format!(
                        "前置彈窗清理完成（共 {attempt} 輪），已進入可導航畫面「{}」",
                        cur_diag.screen_label_zh_tw
                    ),
                );
            }
            return Ok((cur_norm, cur_diag));
        }

        if is_cancelled() {
            log_warn("mementomori", "前置彈窗清理階段收到急停信號，立即中止");
            return Ok((cur_norm, cur_diag));
        }

        on_progress(
            format!(
                "前置清理：偵測到「{}」，嘗試安全處理並進入主頁 ({}/{})...",
                cur_diag.screen_label_zh_tw,
                attempt + 1,
                MAX_PREFLIGHT_DISMISS_ATTEMPTS
            ),
            8,
        );

        let settle = cfg.step_delay_ms;
        match cur_diag.screen_state {
            MmScreenState::LoginBonusModal => {
                let claim_rect = profile
                    .anchors
                    .get("login_bonus_claim")
                    .copied()
                    .unwrap_or_else(|| LogicalRect::new(992.0, 922.0, 260.0, 76.0));
                let diamond = detect_diamond_icon_in_rect(
                    &cur_norm.data,
                    cur_norm.width,
                    cur_norm.height,
                    claim_rect,
                );
                if diamond.diamond_detected {
                    *diamond_guard_blocks += 1;
                    log_warn(
                        "mementomori",
                        format!(
                            "零花鑽護欄攔截：登入簽到「領取」區檢出鑽石圖標 (pixels={}, ratio={:.3})，改點「取消」關閉彈窗",
                            diamond.crystal_pixel_count, diamond.crystal_ratio
                        ),
                    );
                    tap_guarded_anchor(
                        driver,
                        profile,
                        "login_bonus_cancel",
                        "登入簽到・取消（鑽石攔截回退）",
                        cfg.jitter_radius_px,
                        settle,
                        tap_seq,
                        total_executed_taps,
                    )
                    .await?;
                } else if !attempted_login_claim
                    && is_login_bonus_claim_active(
                        &cur_norm.data,
                        cur_norm.width,
                        cur_norm.height,
                        claim_rect,
                    )
                {
                    attempted_login_claim = true;
                    log_info(
                        "mementomori",
                        "前置清理：偵測到登入簽到彈窗且「領取」有效，點擊「領取」並關閉獲得獎勵提示",
                    );
                    tap_guarded_anchor(
                        driver,
                        profile,
                        "login_bonus_claim",
                        "登入簽到・領取",
                        cfg.jitter_radius_px,
                        settle + 350,
                        tap_seq,
                        total_executed_taps,
                    )
                    .await?;
                    if !is_cancelled() {
                        tap_guarded_anchor(
                            driver,
                            profile,
                            "reward_dismiss_tap",
                            "關閉簽到獎勵提示",
                            cfg.jitter_radius_px,
                            settle,
                            tap_seq,
                            total_executed_taps,
                        )
                        .await?;
                    }
                } else {
                    log_info(
                        "mementomori",
                        "前置清理：登入簽到已領取或重複停留在簽到窗，點擊「取消」關閉",
                    );
                    tap_guarded_anchor(
                        driver,
                        profile,
                        "login_bonus_cancel",
                        "登入簽到・取消",
                        cfg.jitter_radius_px,
                        settle,
                        tap_seq,
                        total_executed_taps,
                    )
                    .await?;
                }
            }
            MmScreenState::RewardOrNoticePopup => {
                let (key, label) = match attempt % 3 {
                    0 => ("reward_dismiss_tap", "關閉獎勵/公告彈窗"),
                    1 => ("modal_close", "點擊右上角關閉公告"),
                    _ => ("login_bonus_cancel", "點擊取消關閉彈窗"),
                };
                log_info("mementomori", format!("前置清理：{label} ({key})"));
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
            }
            MmScreenState::MissionsModal | MmScreenState::GiftBoxModal => {
                let (key, label) = match attempt % 3 {
                    0 => ("modal_close", "關閉全螢幕彈窗 (X)"),
                    1 => ("login_bonus_cancel", "回退點擊取消關閉彈窗"),
                    _ => ("reward_dismiss_tap", "安全區點擊關閉彈窗"),
                };
                log_info("mementomori", format!("前置清理：{label} ({key})"));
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
            }
            _ => {
                let (key, label) = match attempt % 3 {
                    0 => ("modal_close", "嘗試關閉遮擋視窗 (X)"),
                    1 => ("login_bonus_cancel", "嘗試點擊取消關閉遮擋視窗"),
                    _ => ("reward_dismiss_tap", "嘗試點擊安全區關閉過渡彈窗"),
                };
                log_info(
                    "mementomori",
                    format!(
                        "前置清理：畫面「{}」底欄不可見，{label} ({key})",
                        cur_diag.screen_label_zh_tw
                    ),
                );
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
            }
        }

        let next_raw = driver.capture_rgba_frame().await?;
        let next_cal = ViewportCalibrator::calibrate_frame(&next_raw)?;
        cur_norm = ViewportCalibrator::normalize_frame_to_1080p(&next_raw, &next_cal.transform)?;
        cur_diag = inspect_mm_frame(&cur_norm.data, cur_norm.width, cur_norm.height, profile);
    }

    if cur_diag.bottom_nav_visible && !cur_diag.modal_backdrop_dark {
        return Ok((cur_norm, cur_diag));
    }

    let stuck_path = debug_dir.join(format!("mm_preflight_stuck_{ts}.png"));
    let _ = encode_rgba_to_png(&cur_norm, &stuck_path);
    anyhow::bail!(
        "前置彈窗清理逾時：已嘗試 {} 次關閉，畫面仍停留在「{}」（bottom_nav_visible={}，調試截圖：{}）。已 Fail-Closed 中止，避免盲點後續階段；請確認畫面或手動切回主頁大廳後重試。",
        MAX_PREFLIGHT_DISMISS_ATTEMPTS,
        cur_diag.screen_label_zh_tw,
        cur_diag.bottom_nav_visible,
        stuck_path.display()
    );
}

/// Whole-frame changed-pixel ratio (per-channel tolerance 18) below which a tap is considered to
/// have had no visible effect. Page transitions measured on a real device change ~60% of the frame;
/// the lobby's idle animation alone stays far below this.
const MM_TAP_EFFECT_MIN_DIFF: f32 = 0.015;
/// Consecutive taps without a visible effect after which a live run is aborted (`MM-01`).
const MM_MAX_UNCHANGED_TAPS: u32 = 5;
/// Mean luma (0-255) below which a frame counts as a blank/black screen — what a vanished or
/// background virtual display captures as.
const MM_BLANK_FRAME_MAX_LUMA: f32 = 6.0;

/// `true` when a normalized frame is (almost) uniformly black.
fn frame_is_blank(frame: &RgbaFrame) -> bool {
    let px = frame.data.as_chunks::<4>().0;
    if px.is_empty() {
        return true;
    }
    let mut sum = 0.0f64;
    let mut n = 0u64;
    for p in px.iter().step_by(16) {
        sum += 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
        n += 1;
    }
    n == 0 || (sum / n as f64) < f64::from(MM_BLANK_FRAME_MAX_LUMA)
}

/// Fraction of the whole 1080p frame that changed between two normalized frames.
fn frame_change_ratio(before: &RgbaFrame, after: &RgbaFrame) -> f32 {
    viewport_diff_ratio(
        &before.data,
        &after.data,
        after.width,
        after.height,
        LogicalRect::new(0.0, 0.0, after.width as f32, after.height as f32),
        18,
    )
}

/// Returns `<data_root>/mm_anchors.json`.
pub fn mm_anchors_path(data_root: &Path) -> PathBuf {
    data_root.join(MM_ANCHORS_FILENAME)
}

/// Loads `~/.ephemeris/mm_anchors.json`, auto-seeding the default `1920x1080` `zh-TW` template
/// if missing and merging any newly introduced anchor keys.
pub fn load_mm_anchor_profile(data_root: &Path) -> Result<MmAnchorProfile> {
    let path = mm_anchors_path(data_root);
    if !path.is_file() {
        let default_profile = MmAnchorProfile::default_global_zh_tw();
        let _ = save_mm_anchor_profile_raw(data_root, &default_profile);
        return Ok(default_profile);
    }
    let raw = std::fs::read_to_string(&path)
        .with_context(|| format!("讀取 MementoMori 錨點配置失敗: {}", path.display()))?;
    let mut parsed: MmAnchorProfile = serde_json::from_str(&raw)
        .with_context(|| format!("解析 MementoMori 錨點 JSON 失敗: {}", path.display()))?;
    parsed.merge_missing_defaults();
    Ok(parsed)
}

fn save_mm_anchor_profile_raw(data_root: &Path, profile: &MmAnchorProfile) -> Result<PathBuf> {
    std::fs::create_dir_all(data_root)?;
    let path = mm_anchors_path(data_root);
    let pretty = serde_json::to_string_pretty(profile)?;
    std::fs::write(&path, pretty)?;
    Ok(path)
}

fn build_profile_result(
    data_root: &Path,
    profile: &MmAnchorProfile,
) -> Result<MmAnchorProfileResult> {
    Ok(MmAnchorProfileResult {
        config_path: mm_anchors_path(data_root).to_string_lossy().into_owned(),
        profile_json: serde_json::to_value(profile)?,
        calibrated: profile.calibrated,
        server_region: profile.server_region.clone(),
        locale: profile.locale.clone(),
        world_id: profile.world_id,
        anchor_count: profile.anchors.len(),
        forbidden_zone_count: profile.forbidden_zones.len(),
    })
}

/// Returns the current `MmAnchorProfile` for RPC / CLI / GUI editing.
pub fn get_mm_anchor_profile_dto(data_root: &Path) -> Result<MmAnchorProfileResult> {
    let profile = load_mm_anchor_profile(data_root)?;
    build_profile_result(data_root, &profile)
}

/// Validates and saves a full `MmAnchorProfile` JSON object.
pub fn save_mm_anchor_profile_dto(
    data_root: &Path,
    params: &MmAnchorProfileSaveParams,
) -> Result<MmAnchorProfileResult> {
    let mut profile: MmAnchorProfile = serde_json::from_value(params.profile_json.clone())
        .context("MmAnchorProfile JSON 結構不合法")?;
    profile.merge_missing_defaults();
    // Validate that a default daily harvest plan does not overlap any forbidden zone.
    let check_cfg = MmDailyConfig::default();
    plan_daily_harvest(&check_cfg, &profile).map_err(|e| anyhow::anyhow!(e))?;
    save_mm_anchor_profile_raw(data_root, &profile)?;
    log_info(
        "mementomori",
        format!(
            "已儲存 MementoMori 錨點配置 (calibrated={} · {} 個錨點)",
            profile.calibrated,
            profile.anchors.len()
        ),
    );
    build_profile_result(data_root, &profile)
}

/// Updates a single named anchor (and optionally toggles `calibrated`) inside `mm_anchors.json`.
pub fn set_single_mm_anchor(
    data_root: &Path,
    params: &MmAnchorSetParams,
) -> Result<MmAnchorProfileResult> {
    let mut profile = load_mm_anchor_profile(data_root)?;
    let rect = LogicalRect::new(params.x, params.y, params.width, params.height);
    profile.set_anchor(params.key.trim(), rect);
    if let Some(cal) = params.mark_calibrated {
        profile.calibrated = cal;
    }
    let check_cfg = MmDailyConfig::default();
    plan_daily_harvest(&check_cfg, &profile).map_err(|e| anyhow::anyhow!(e))?;
    save_mm_anchor_profile_raw(data_root, &profile)?;
    log_info(
        "mementomori",
        format!(
            "已更新錨點 `{}` -> ({:.0},{:.0} {:.0}x{:.0}) [calibrated={}]",
            params.key, rect.x, rect.y, rect.width, rect.height, profile.calibrated
        ),
    );
    build_profile_result(data_root, &profile)
}

/// Resets `mm_anchors.json` back to the built-in `1920x1080` Global `zh-TW` template.
pub fn reset_mm_anchor_profile(data_root: &Path) -> Result<MmAnchorProfileResult> {
    let profile = MmAnchorProfile::default_global_zh_tw();
    save_mm_anchor_profile_raw(data_root, &profile)?;
    log_info(
        "mementomori",
        "已重置 MementoMori 錨點為預設 1920x1080 繁中模板",
    );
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

fn render_mm_overlay_png(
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

/// Read-only visual inspection of a live MuMu 12 MementoMori frame or local PNG screenshot.
pub async fn inspect_mm_device_or_image(
    params: &MmInspectParams,
    data_root: &Path,
) -> Result<MmInspectResult> {
    let t0 = Instant::now();
    let profile = load_mm_anchor_profile(data_root)?;

    let (source, transport, raw_frame) = if let Some(img_path) = params.image_path.as_deref() {
        let p = Path::new(img_path);
        let frame = decode_png_to_rgba(p, now_epoch_ms().max(0) as u64)
            .with_context(|| format!("讀取本地截圖失敗: {}", p.display()))?;
        (img_path.to_owned(), "local_png".to_owned(), frame)
    } else if let Some(device_uri) = params.device_uri.as_deref() {
        let opened = open_live_driver_for(device_uri, &AppDisplayHint::MEMENTO_MORI)
            .await
            .with_context(|| format!("無法開啟裝置 {device_uri}"))?;
        let frame = opened.driver.capture_rgba_frame().await?;
        (device_uri.to_owned(), opened.transport, frame)
    } else {
        anyhow::bail!("mm.inspect 需要提供 device_uri 或 image_path");
    };

    let phys_w = raw_frame.width;
    let phys_h = raw_frame.height;
    let cal = ViewportCalibrator::calibrate_frame(&raw_frame)?;
    let norm = ViewportCalibrator::normalize_frame_to_1080p(&raw_frame, &cal.transform)?;
    let diag = inspect_mm_frame(&norm.data, norm.width, norm.height, &profile);

    let debug_dir = data_root.join("mm_debug");
    let _ = std::fs::create_dir_all(&debug_dir);
    let ts = now_epoch_ms();

    let raw_image_path = {
        let p = debug_dir.join(format!("mm_inspect_raw_{ts}.png"));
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
        .unwrap_or_else(|| debug_dir.join(format!("mm_inspect_overlay_{ts}.png")));
    let overlay_output_path = if render_mm_overlay_png(&norm, &diag.overlays, &overlay_out).is_ok()
    {
        Some(overlay_out.to_string_lossy().into_owned())
    } else {
        None
    };

    let anchor_probes = diag
        .anchor_probes
        .into_iter()
        .map(|p| MmAnchorProbeDto {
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

    Ok(MmInspectResult {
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

/// MementoMori daily harvest over any `DeviceDriver` **without** live tap-effect verification.
///
/// Only suitable for replay drivers whose frames do not react to taps (tests); every real-device
/// entry point goes through [`run_live_mm_daily_harvest`], which verifies each tap.
pub async fn run_mm_daily_harvest_with_driver<F>(
    driver: &dyn DeviceDriver,
    params: &MmDailyHarvestParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: F,
) -> Result<MmDailyHarvestResult>
where
    F: FnMut(String, u8),
{
    run_mm_daily_harvest_checked(driver, params, ledger, cancel_rx, on_progress, false).await
}

/// Core testable MementoMori daily harvest engine over any `DeviceDriver`.
///
/// With `verify_tap_effect` (live runs) the screen must be non-blank before the first tap, and
/// after every tap the frame is re-captured and compared with the previous one: the run aborts
/// when the screen cannot be captured, goes blank, or [`MM_MAX_UNCHANGED_TAPS`] consecutive taps
/// leave it unchanged. Without it a stale virtual display (the game's display id changes whenever
/// it is restarted) or a swallowed tap turned the whole 70-tap plan into silent no-ops that were
/// still reported as completed (`MM-01`).
pub async fn run_mm_daily_harvest_checked<F>(
    driver: &dyn DeviceDriver,
    params: &MmDailyHarvestParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut on_progress: F,
    verify_tap_effect: bool,
) -> Result<MmDailyHarvestResult>
where
    F: FnMut(String, u8),
{
    let t0 = Instant::now();
    let data_root = ledger.data_root();
    let profile = load_mm_anchor_profile(data_root)?;

    let mut parsed_tasks = Vec::new();
    for raw in &params.tasks {
        let Some(tid) = MmDailyTaskId::parse_id(raw) else {
            anyhow::bail!("未知的 MementoMori 收菜項目 `{raw}`");
        };
        parsed_tasks.push(tid);
    }

    let cfg = MmDailyConfig {
        tasks: parsed_tasks,
        dry_run: params.dry_run,
        allow_diamond_spend: false, // Hard Fail-Closed lock
        require_calibrated_anchors: !params.allow_uncalibrated_live,
        only_when_red_dot_present: params.only_when_red_dot_present,
        max_fast_battle_runs: params.max_fast_battle_runs.clamp(1, 1),
        max_tower_sweeps: params.max_tower_sweeps.clamp(1, 3),
        max_arena_battles: params.max_arena_battles.clamp(1, 5),
        jitter_radius_px: 5.0,
        step_delay_ms: params.step_delay_ms.clamp(450, 5_000),
    };

    if !cfg.dry_run && cfg.require_calibrated_anchors && !profile.calibrated {
        anyhow::bail!(
            "安全攔截：{} 尚未標定（calibrated=false）。請先執行「實機截屏診斷」或 Dry-Run 核對 MuMu 12 錨點框，確認無誤後將 calibrated 設為 true（或明確勾選允許未標定試運行）再執行實機點擊。",
            mm_anchors_path(data_root).display()
        );
    }

    let planned_stages = plan_daily_harvest(&cfg, &profile).map_err(|e| anyhow::anyhow!(e))?;
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());

    on_progress("正在截取 MuMu 12 初始畫面並掃描紅點...".into(), 5);
    let initial_raw = driver.capture_rgba_frame().await?;
    let cal = ViewportCalibrator::calibrate_frame(&initial_raw)?;
    let initial_norm = ViewportCalibrator::normalize_frame_to_1080p(&initial_raw, &cal.transform)?;
    let initial_diag = inspect_mm_frame(
        &initial_norm.data,
        initial_norm.width,
        initial_norm.height,
        &profile,
    );
    if verify_tap_effect && !cfg.dry_run && frame_is_blank(&initial_norm) {
        log_error(
            "mementomori",
            "實機收菜中止：截到的畫面是黑屏（遊戲所在的虛擬螢幕可能已變更或不在前景），未點擊任何位置",
        );
        anyhow::bail!(
            "安全攔截：截取到的 MementoMori 畫面為黑屏，無法確認遊戲狀態；請確認遊戲停在首頁且未被重新開啟後重試（未執行任何點擊）"
        );
    }
    // Reference frame for the tap-effect check: the last frame seen before the next tap.
    let mut tap_ref_norm = if verify_tap_effect && !cfg.dry_run {
        Some(initial_norm.clone())
    } else {
        None
    };
    let mut unchanged_taps = 0u32;

    let debug_dir = data_root.join("mm_debug");
    let _ = std::fs::create_dir_all(&debug_dir);
    let ts = now_epoch_ms();
    let before_overlay_path = {
        let p = debug_dir.join(format!("mm_harvest_before_{ts}.png"));
        if render_mm_overlay_png(&initial_norm, &initial_diag.overlays, &p).is_ok() {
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
    let mut diamond_guard_blocks = 0usize;
    let mut stage_outcomes = Vec::with_capacity(total_stages);
    let mut tap_seq = 0usize;

    // In live mode, automatically clear startup modals (e.g. Monthly Login Bonus, notices,
    // reward popups) before red-dot scanning and Stage 1 so taps never land on a covered nav bar.
    let working_norm = if !cfg.dry_run
        && (!initial_diag.bottom_nav_visible || initial_diag.modal_backdrop_dark)
    {
        let (cleared_norm, _cleared_diag) = clear_blocking_modals_before_hub(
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
            &mut diamond_guard_blocks,
            &mut on_progress,
        )
        .await?;
        cleared_norm
    } else {
        if cfg.dry_run && (!initial_diag.bottom_nav_visible || initial_diag.modal_backdrop_dark) {
            log_info(
                "mementomori",
                format!(
                    "Dry-Run 提示：目前畫面為「{}」（底欄被遮擋），實機執行時將自動先處理登入簽到/前置彈窗再開始收菜",
                    initial_diag.screen_label_zh_tw
                ),
            );
        }
        initial_norm
    };
    // The pre-flight modal clearing (live mode) already changed the screen: compare the first
    // harvest tap against the frame it starts from, not against the frame before clearing.
    if tap_ref_norm.is_some() {
        tap_ref_norm = Some(working_norm.clone());
        unchanged_taps = 0;
    }

    for (idx, stage) in planned_stages.iter().enumerate() {
        if is_cancelled() {
            log_warn(
                "mementomori",
                "收到急停/取消信號，立即中止 MementoMori 收菜",
            );
            stage_outcomes.push(MmStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "CANCELLED".into(),
                planned_taps: stage.actions.len(),
                executed_taps: 0,
                skipped_disabled_taps: 0,
                blocked_diamond_guard_taps: 0,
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
            stage_outcomes.push(MmStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "SKIPPED_NO_RED_DOT".into(),
                planned_taps: stage.actions.len(),
                executed_taps: 0,
                skipped_disabled_taps: 0,
                blocked_diamond_guard_taps: 0,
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
            stage_outcomes.push(MmStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "DRY_RUN_PLANNED".into(),
                planned_taps: stage.actions.len(),
                executed_taps: 0,
                skipped_disabled_taps: 0,
                blocked_diamond_guard_taps: 0,
                red_dot_seen,
                detail: format!(
                    "預演 {} 步（零點擊）：{}",
                    stage.actions.len(),
                    action_summary.join(" -> ")
                ),
            });
            continue;
        }

        // Live guarded execution
        let mut stage_executed = 0usize;
        let mut stage_skipped_disabled = 0usize;
        let mut stage_blocked_diamond = 0usize;
        let mut stage_notes = Vec::new();

        for action in &stage.actions {
            if is_cancelled() {
                stage_notes.push("中途收到急停信號".into());
                break;
            }

            // Capture a fresh 1080p frame whenever a diamond guard or button-enabled guard is attached.
            let need_guard_frame =
                action.diamond_guard_roi_key.is_some() || action.skip_if_button_disabled;
            if need_guard_frame {
                let live_raw = driver.capture_rgba_frame().await?;
                let live_cal = ViewportCalibrator::calibrate_frame(&live_raw)?;
                let live_norm =
                    ViewportCalibrator::normalize_frame_to_1080p(&live_raw, &live_cal.transform)?;

                if let Some(guard_key) = action.diamond_guard_roi_key.as_deref() {
                    if let Some(&guard_rect) = profile.anchors.get(guard_key) {
                        let guard = detect_diamond_icon_in_rect(
                            &live_norm.data,
                            live_norm.width,
                            live_norm.height,
                            guard_rect,
                        );
                        if guard.diamond_detected {
                            stage_blocked_diamond += 1;
                            diamond_guard_blocks += 1;
                            log_warn(
                                "mementomori",
                                format!(
                                    "零花鑽護欄攔截：`{}` 檢測區 `{guard_key}` 發現鑽石圖標 (pixels={}, ratio={:.3})，已跳過點擊",
                                    action.label_zh_tw, guard.crystal_pixel_count, guard.crystal_ratio
                                ),
                            );
                            stage_notes.push(format!("{}[鑽石護欄攔截]", action.label_zh_tw));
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
                if tap_ref_norm.is_some() {
                    tap_ref_norm = Some(live_norm);
                }
            }

            tap_seq += 1;
            let jittered = bounded_human_jitter(action.target, tap_seq, cfg.jitter_radius_px);
            if let Some(zone) = profile.point_in_forbidden_zone(jittered) {
                log_warn(
                    "mementomori",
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

            if let Some(before) = tap_ref_norm.as_ref() {
                let after_raw = driver.capture_rgba_frame().await.with_context(|| {
                    format!(
                        "點擊「{}」後無法重新截圖，遊戲所在的虛擬螢幕可能已變更；已安全中止（已執行 {total_executed_taps} 次點擊）",
                        action.label_zh_tw
                    )
                })?;
                let after_cal = ViewportCalibrator::calibrate_frame(&after_raw)?;
                let after_norm =
                    ViewportCalibrator::normalize_frame_to_1080p(&after_raw, &after_cal.transform)?;
                if frame_is_blank(&after_norm) {
                    log_error(
                        "mementomori",
                        format!(
                            "點擊「{}」後畫面變為黑屏，安全中止收菜（已執行 {total_executed_taps} 次點擊）",
                            action.label_zh_tw
                        ),
                    );
                    anyhow::bail!(
                        "點擊「{}」後畫面變為黑屏，遊戲所在的虛擬螢幕可能已變更；已安全中止（已執行 {total_executed_taps} 次點擊）",
                        action.label_zh_tw
                    );
                }
                let change = frame_change_ratio(before, &after_norm);
                if change < MM_TAP_EFFECT_MIN_DIFF {
                    unchanged_taps += 1;
                    log_warn(
                        "mementomori",
                        format!(
                            "點擊「{}」後畫面無明顯變化 (變化比例={change:.4}，連續 {unchanged_taps}/{MM_MAX_UNCHANGED_TAPS})",
                            action.label_zh_tw
                        ),
                    );
                } else {
                    unchanged_taps = 0;
                }
                tap_ref_norm = Some(after_norm);
                if unchanged_taps >= MM_MAX_UNCHANGED_TAPS {
                    log_error(
                        "mementomori",
                        format!(
                            "連續 {MM_MAX_UNCHANGED_TAPS} 次點擊後畫面均無變化，判定點擊無效並中止收菜（已執行 {total_executed_taps} 次點擊）"
                        ),
                    );
                    anyhow::bail!(
                        "點擊無效：連續 {MM_MAX_UNCHANGED_TAPS} 次點擊後畫面均無變化（已執行 {total_executed_taps} 次點擊）；請確認遊戲未被重新開啟、沒有被其他視窗遮擋後重試"
                    );
                }
            }
        }

        completed_stages += 1;
        let status = if stage_blocked_diamond > 0 {
            "COMPLETED_WITH_DIAMOND_GUARD"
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
        stage_outcomes.push(MmStageOutcomeDto {
            task_id: stage.task_id.as_str().to_owned(),
            title_zh_tw: stage.title_zh_tw.clone(),
            status: status.into(),
            planned_taps: stage.actions.len(),
            executed_taps: stage_executed,
            skipped_disabled_taps: stage_skipped_disabled,
            blocked_diamond_guard_taps: stage_blocked_diamond,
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
                    let p = debug_dir.join(format!("mm_harvest_after_{}.png", now_epoch_ms()));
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
        "mm_harvest [mode={} stages={}/{} taps={}/{} diamond_blocks={}]",
        if cfg.dry_run { "dry_run" } else { "live" },
        completed_stages,
        total_stages,
        total_executed_taps,
        total_planned_taps,
        diamond_guard_blocks
    );
    let audit_log_id = ledger
        .record_audit_log(
            &params.account_profile_id,
            &SessionId::new(format!("mm-harvest-{ts}")),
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
                "diamond_guard_blocks": diamond_guard_blocks,
            }),
            before_overlay_path.as_deref(),
            now_epoch_ms(),
        )
        .ok();

    log_info("mementomori", audit_summary);
    on_progress("MementoMori 收菜流程結束".into(), 100);

    Ok(MmDailyHarvestResult {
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
        diamond_guard_blocks,
        before_overlay_path,
        after_screenshot_path,
        audit_log_id,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        stages: stage_outcomes,
    })
}

/// Opens the live MuMu 12 / Android driver and executes [`run_mm_daily_harvest_checked`] with
/// tap-effect verification enabled.
pub async fn run_live_mm_daily_harvest<F>(
    params: &MmDailyHarvestParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: F,
) -> Result<MmDailyHarvestResult>
where
    F: FnMut(String, u8),
{
    let opened = open_live_driver_for(&params.device_uri, &AppDisplayHint::MEMENTO_MORI)
        .await
        .with_context(|| format!("無法開啟 MementoMori 裝置 {}", params.device_uri))?;
    run_mm_daily_harvest_checked(
        opened.driver.as_ref(),
        params,
        ledger,
        cancel_rx,
        on_progress,
        true,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_hal::MockReplayDriver;
    use ephemeris_plugin_sdk::AccountProfileId;

    fn synthetic_mm_lobby_frame(paint_diamond_on_fast_battle: bool) -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [42, 46, 58, 255];
        }
        // Paint textured bottom nav strip with active Lobby warm glow so `inspect_mm_frame`
        // recognizes the frame as a navigable Lobby hub (`bottom_nav_visible = true`).
        for y in 975..1075 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 80..1840 {
                let idx = row + (x as usize) * 4;
                let shade = if (x / 10) % 2 == 0 { 92 } else { 40 };
                data[idx..idx + 4].copy_from_slice(&[shade, shade, shade + 10, 255]);
            }
        }
        let lobby = profile.anchors["nav_lobby"];
        for y in (lobby.y as u32)..((lobby.y + lobby.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (lobby.x as u32)..((lobby.x + lobby.width) as u32) {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[235, 200, 120, 255]);
            }
        }
        // Paint enabled gold color on action buttons so `is_button_enabled` returns true
        for key in [
            "adventure_claim_idle",
            "adventure_fast_battle_execute",
            "gift_claim_all",
        ] {
            let r = profile.anchors[key];
            for y in (r.y as u32)..((r.y + r.height) as u32) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (r.x as u32)..((r.x + r.width) as u32) {
                    let idx = row + (x as usize) * 4;
                    data[idx..idx + 4].copy_from_slice(&[212, 178, 92, 255]);
                }
            }
        }
        // Paint a bright red notification dot on `lobby_gift_box`
        let gift = profile.anchors["lobby_gift_box"];
        for y in (gift.y as u32 + 6)..(gift.y as u32 + 24) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (gift.x as u32 + 86)..(gift.x as u32 + 104) {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[238, 36, 40, 255]);
            }
        }
        if paint_diamond_on_fast_battle {
            let roi = profile.anchors["adventure_fast_battle_price_roi"];
            for y in (roi.y as u32 + 10)..(roi.y as u32 + 54) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (roi.x as u32 + 20)..(roi.x as u32 + 90) {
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

    fn temp_ledger(name: &str) -> (LedgerStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "eph-mm-test-{name}-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let ledger = LedgerStore::open_in_memory(&dir).expect("open temp ledger");
        (ledger, dir)
    }

    #[tokio::test]
    async fn dry_run_emits_full_harvest_plan_and_zero_taps() {
        let (ledger, dir) = temp_ledger("dryrun");
        let driver = MockReplayDriver::from_frames(
            "mock://mm-dryrun",
            "MM DryRun",
            vec![synthetic_mm_lobby_frame(false)],
            true,
        )
        .unwrap();
        let params = MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks: vec![],
            dry_run: true,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        };
        let res = run_mm_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .expect("dry run must succeed");
        assert!(res.dry_run);
        assert_eq!(res.total_stages, 9);
        assert_eq!(res.completed_stages, 9);
        assert_eq!(res.total_executed_taps, 0);
        assert!(res.total_planned_taps >= 30);
        assert!(driver.recorded_inputs().is_empty());
        assert!(res.before_overlay_path.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_blocks_uncalibrated_profile_fail_closed() {
        let (ledger, dir) = temp_ledger("uncal");
        let driver = MockReplayDriver::from_frames(
            "mock://mm-uncal",
            "MM Uncalibrated",
            vec![synthetic_mm_lobby_frame(false)],
            true,
        )
        .unwrap();
        let params = MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["gift_box_claim".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        };
        let err = run_mm_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .unwrap_err();
        assert!(err.to_string().contains("尚未標定"));
        assert!(driver.recorded_inputs().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_executes_calibrated_stages_and_blocks_diamond_price_button() {
        let (ledger, dir) = temp_ledger("diamond-guard");
        // Mark anchors calibrated first
        let mut prof = load_mm_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_mm_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        let driver = MockReplayDriver::from_frames(
            "mock://mm-diamond",
            "MM Diamond Guard",
            vec![synthetic_mm_lobby_frame(true)],
            true,
        )
        .unwrap();
        let params = MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["free_fast_battle".into(), "gift_box_claim".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        };
        let res = run_mm_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .expect("live run succeeds while blocking diamond tap");
        assert!(!res.dry_run);
        assert_eq!(res.total_stages, 2);
        assert_eq!(res.diamond_guard_blocks, 1);
        assert!(res.total_executed_taps > 0);
        let fast_stage = res
            .stages
            .iter()
            .find(|s| s.task_id == "free_fast_battle")
            .unwrap();
        assert_eq!(fast_stage.blocked_diamond_guard_taps, 1);
        assert_eq!(fast_stage.status, "COMPLETED_WITH_DIAMOND_GUARD");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn synthetic_mm_login_bonus_frame(gold_claim: bool, paint_diamond_on_claim: bool) -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [108, 105, 103, 255];
        }
        for y in 1045..1080 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 0..1920 {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[32, 29, 28, 255]);
            }
        }
        for y in 36..1030 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 60..1860 {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[250, 248, 245, 255]);
            }
        }
        let cancel = profile.anchors["login_bonus_cancel"];
        for y in (cancel.y as u32)..((cancel.y + cancel.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (cancel.x as u32)..((cancel.x + cancel.width) as u32) {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[198, 194, 191, 255]);
            }
        }
        let claim = profile.anchors["login_bonus_claim"];
        let claim_rgb = if gold_claim {
            [188, 151, 108, 255]
        } else {
            [178, 176, 174, 255]
        };
        for y in (claim.y as u32)..((claim.y + claim.height) as u32) {
            let row = (y as usize) * (w as usize) * 4;
            for x in (claim.x as u32)..((claim.x + claim.width) as u32) {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&claim_rgb);
            }
        }
        if paint_diamond_on_claim {
            for y in (claim.y as u32 + 12)..(claim.y as u32 + 60) {
                let row = (y as usize) * (w as usize) * 4;
                for x in (claim.x as u32 + 30)..(claim.x as u32 + 110) {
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

    #[tokio::test]
    async fn live_run_auto_claims_and_dismisses_login_bonus_modal_before_harvest() {
        let (ledger, dir) = temp_ledger("login-bonus-clear");
        let mut prof = load_mm_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_mm_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        // Frame 1: LoginBonusModal with gold 領取
        // Frame 2: LoginBonusModal still open (now greyed out) after claiming
        // Frame 3+: Clean Lobby ready for harvest (pre-flight exit + gift_claim_all guard + after shot)
        let driver = MockReplayDriver::from_frames(
            "mock://mm-login-bonus",
            "MM Login Bonus",
            vec![
                synthetic_mm_login_bonus_frame(true, false),
                synthetic_mm_login_bonus_frame(false, false),
                synthetic_mm_lobby_frame(false),
                synthetic_mm_lobby_frame(false),
                synthetic_mm_lobby_frame(false),
            ],
            false,
        )
        .unwrap();
        let params = MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["gift_box_claim".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        };
        let res = run_mm_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .expect("live run should clear login bonus modal and finish gift box stage");
        assert_eq!(res.initial_screen_state, "login_bonus_modal");
        assert_eq!(res.completed_stages, 1);
        assert_eq!(res.diamond_guard_blocks, 0);
        // Pre-flight should have tapped: 領取 (~1122,960), reward_dismiss (~960,960), 取消 (~808,960)
        let inputs = driver.recorded_inputs();
        assert!(inputs.len() >= 3);
        let tap_xy = |idx: usize| match inputs[idx] {
            core_hal::RecordedInput::Tap { logical, .. } => (logical.x, logical.y),
            _ => panic!("expected tap at {idx}"),
        };
        assert!((tap_xy(0).0 - 1122.0).abs() <= 15.0);
        assert!((tap_xy(1).0 - 960.0).abs() <= 15.0);
        assert!((tap_xy(2).0 - 808.0).abs() <= 15.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_cancels_login_bonus_modal_when_diamond_icon_detected_on_claim() {
        let (ledger, dir) = temp_ledger("login-bonus-diamond");
        let mut prof = load_mm_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_mm_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        let driver = MockReplayDriver::from_frames(
            "mock://mm-login-diamond",
            "MM Login Diamond Guard",
            vec![
                synthetic_mm_login_bonus_frame(true, true),
                synthetic_mm_lobby_frame(false),
                synthetic_mm_lobby_frame(false),
                synthetic_mm_lobby_frame(false),
            ],
            false,
        )
        .unwrap();
        let params = MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["gift_box_claim".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        };
        let res = run_mm_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .expect("live run should block diamond claim and cancel safely");
        assert_eq!(res.diamond_guard_blocks, 1);
        assert_eq!(res.completed_stages, 1);
        let first_tap = match driver.recorded_inputs()[0] {
            core_hal::RecordedInput::Tap { logical, .. } => logical,
            _ => panic!("expected first input to be tap"),
        };
        // First tap MUST be 取消 (~808,960), NEVER 領取 (~1122,960)
        assert!((first_tap.x - 808.0).abs() <= 15.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_fails_closed_when_blocking_modal_cannot_be_dismissed() {
        let (ledger, dir) = temp_ledger("login-bonus-stuck");
        let mut prof = load_mm_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_mm_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        let driver = MockReplayDriver::from_frames(
            "mock://mm-stuck",
            "MM Stuck Modal",
            vec![synthetic_mm_login_bonus_frame(false, false)],
            true,
        )
        .unwrap();
        let params = MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks: vec!["gift_box_claim".into()],
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        };
        let err = run_mm_daily_harvest_with_driver(&driver, &params, &ledger, None, |_, _| {})
            .await
            .unwrap_err();
        assert!(err.to_string().contains("前置彈窗清理逾時"));
        assert!(err.to_string().contains("登入簽到彈窗"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn mark_calibrated(ledger: &LedgerStore) {
        let mut prof = load_mm_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_mm_anchor_profile_raw(ledger.data_root(), &prof).unwrap();
    }

    fn live_params(tasks: Vec<String>) -> MmDailyHarvestParams {
        MmDailyHarvestParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            device_uri: "mumu12://0".into(),
            tasks,
            dry_run: false,
            only_when_red_dot_present: false,
            allow_uncalibrated_live: false,
            max_fast_battle_runs: 1,
            max_tower_sweeps: 3,
            max_arena_battles: 5,
            step_delay_ms: 450,
        }
    }

    /// Same lobby, different background colour: every capture differs from the previous one.
    fn recolored_lobby_frame() -> RgbaFrame {
        let mut frame = synthetic_mm_lobby_frame(false);
        for px in frame.data.as_chunks_mut::<4>().0.iter_mut() {
            if *px == [42, 46, 58, 255] {
                *px = [96, 72, 48, 255];
            }
        }
        frame
    }

    #[test]
    fn blank_and_change_helpers_tell_black_screens_and_page_changes_apart() {
        let black = RgbaFrame::solid(1920, 1080, [0, 0, 0, 255], 0);
        let lobby = synthetic_mm_lobby_frame(false);
        let other = recolored_lobby_frame();
        assert!(frame_is_blank(&black));
        assert!(!frame_is_blank(&lobby));
        assert!(!frame_is_blank(&other));
        assert!(frame_change_ratio(&lobby, &lobby) < MM_TAP_EFFECT_MIN_DIFF);
        assert!(frame_change_ratio(&lobby, &other) > 0.5);
    }

    #[tokio::test]
    async fn verified_live_run_aborts_when_taps_have_no_visible_effect() {
        // MM-01: a stale display / swallowed taps must not be reported as a completed run.
        let (ledger, dir) = temp_ledger("noeffect");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-noeffect",
            "MM No Effect",
            vec![synthetic_mm_lobby_frame(false)],
            true,
        )
        .unwrap();
        let err = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec![]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("點擊無效"), "{err}");
        assert_eq!(
            driver.recorded_inputs().len(),
            MM_MAX_UNCHANGED_TAPS as usize
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn verified_live_run_refuses_a_black_screen_before_any_tap() {
        let (ledger, dir) = temp_ledger("blank");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-blank",
            "MM Blank",
            vec![RgbaFrame::solid(1920, 1080, [0, 0, 0, 255], 0)],
            true,
        )
        .unwrap();
        let err = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("黑屏"), "{err}");
        assert!(driver.recorded_inputs().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn verified_live_run_completes_when_every_tap_changes_the_screen() {
        let (ledger, dir) = temp_ledger("effect");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-effect",
            "MM Effect",
            vec![synthetic_mm_lobby_frame(false), recolored_lobby_frame()],
            true,
        )
        .unwrap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("a run whose every tap changes the screen must complete");
        assert!(!res.dry_run);
        assert!(res.total_executed_taps > 0);
        assert_eq!(driver.recorded_inputs().len(), res.total_executed_taps);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
