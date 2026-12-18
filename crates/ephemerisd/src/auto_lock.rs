//! Fail-Closed On-Demand Auto-Lock Engine (`FEAT-FGO-16`).
//!
//! Security & Safety Invariants (HARD-ENFORCED):
//! 1. **Lock-Only, Never Unlock (`FEAT-SAFE-01`)**: Any slot with `is_locked == true`, left-edge
//!    padlock detected, `lock_score >= 0.35`, or dimmed overlay is unconditionally skipped.
//! 2. **Card-Frame Presence Guard (`TODO.md` safety prerequisite)**: Every slot must pass
//!    `core_vision::check_card_frame_presence` (`has_real_card_content == true`) BEFORE cosine
//!    matching so empty/background slots can never spoof a servant match.
//! 3. **Strict Write Confidence Gate (`FEAT-SAFE-02`)**: Requires `top1_similarity >= 0.995` and
//!    `margin >= 0.015` (never uses relaxed read-only thresholds for write taps).
//! 4. **Dry-Run Default + Before/After Audit Evidence**: Defaults to `dry_run = true` (zero write
//!    taps), captures annotated before/after PNG evidence under `<data_root>/audit_snapshots/`,
//!    and records every plan/execution in SQLite `audit_logs`.

use crate::ai_assistant::configured_ai_recovery_budget;
use crate::live_runner::{
    auto_discover_default_ephpack, detect_card_padlock, draw_rect, ensure_account_profile,
    ensure_target_container_and_tab, LoadedFeaturePack, NavOutcome,
};
use crate::runtime_log::{log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{
    encode_rgba_to_png, open_live_driver, DeviceDriver, RgbaFrame, SwipeOptions, ViewportCalibrator,
};
use core_ipc::{AutoLockSlotActionDto, InventoryAutoLockParams, InventoryAutoLockResult};
use core_ledger::{now_epoch_ms, AuditEventType, DuplicateStatsConfig, LedgerStore};
use core_vision::{
    check_card_frame_presence, compute_center_dhash64, detect_fgo_screen_state,
    detect_unified_lock_mode_active, extract_center_embedding_128, inspect_card_rois,
    is_empty_list_notice, viewport_diff_ratio, FgoUiScreenState, GridSegmenter, CARD_NORM_HEIGHT,
    CARD_NORM_WIDTH, FGO_GRID_VIEWPORT, FGO_SECOND_ARCHIVE_VIEWPORT, MIN_SIMILARITY_MARGIN,
    MIN_SIMILARITY_THRESHOLD, SCROLL_END_HOLD_MS, WRITE_MODE_MAX_UNLOCKED_LOCK_SCORE,
};
use ephemeris_plugin_sdk::{LogicalPoint, SessionId};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Left-sidebar `统一锁定` button center on canonical `1920x1080` FGO CN warehouse screens
/// (pixel-calibrated on live `05_inventory.png` and `02_second_archive.png`).
pub const PT_SIDEBAR_UNIFIED_LOCK: LogicalPoint = LogicalPoint::new(46.0, 510.0);
/// Left-sidebar top mode button (`确认详情` / `选择对象`) to exit lock mode safely.
pub const PT_SIDEBAR_NORMAL_MODE: LogicalPoint = LogicalPoint::new(46.0, 344.0);

/// Opens the target live device and executes `FEAT-FGO-16` fail-closed auto-locking.
pub async fn run_live_auto_lock<F>(
    params: &InventoryAutoLockParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut on_progress: F,
) -> Result<InventoryAutoLockResult>
where
    F: FnMut(String, u8),
{
    let opened = open_live_driver(&params.device_uri).await?;
    let loaded_pack = match &params.pack_path {
        Some(p) => Some(LoadedFeaturePack::load_cached(Path::new(p))?),
        None => auto_discover_default_ephpack()
            .as_deref()
            .and_then(|p| LoadedFeaturePack::load_cached(p).ok()),
    };
    let pack = loaded_pack
        .as_deref()
        .context("FEAT-FGO-16 auto-lock requires a verified .ephpack feature pack")?;

    auto_lock_with_driver(
        opened.driver.as_ref(),
        pack,
        params,
        ledger,
        cancel_rx,
        true,
        &mut on_progress,
    )
    .await
}

/// Core testable auto-lock loop working identically over real devices and `MockReplayDriver`.
#[allow(clippy::too_many_arguments)]
pub async fn auto_lock_with_driver<F>(
    driver: &dyn DeviceDriver,
    pack: &LoadedFeaturePack,
    params: &InventoryAutoLockParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    wait_for_settle: bool,
    on_progress: &mut F,
) -> Result<InventoryAutoLockResult>
where
    F: FnMut(String, u8),
{
    let t0 = Instant::now();
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());

    ensure_account_profile(
        ledger,
        &params.account_profile_id,
        &params.game_id,
        &params.device_uri,
    )?;

    // 1. Compute authoritative lock quota from dual-warehouse duplicate stats (`FEAT-FGO-15`)
    let stats = ledger.compute_duplicate_stats(
        &params.account_profile_id,
        &params.game_id,
        &DuplicateStatsConfig {
            servant_keep_target: params.servant_keep_target.max(1),
            ce_keep_target: params.ce_keep_target.max(1),
            cc_keep_target: 1,
            categories: vec![params.asset_category.clone()],
        },
    )?;

    let filter_set: HashSet<&str> = params.asset_ids_filter.iter().map(|s| s.as_str()).collect();
    let mut remaining_quota: HashMap<String, u32> = HashMap::new();
    for it in &stats.items {
        if it.lock_candidates == 0 {
            continue;
        }
        if !filter_set.is_empty() && !filter_set.contains(it.asset_id.as_str()) {
            continue;
        }
        remaining_quota.insert(it.asset_id.clone(), it.lock_candidates);
    }

    let max_locks_cap = params.max_locks_per_run.clamp(1, 100) as usize;
    let total_quota_needed: u32 = remaining_quota.values().copied().sum();
    log_info(
        "auto_lock",
        format!(
            "启动按需加锁({})：目标容器={} 分类={} 待补锁种类={} 张数={} 单轮上限={}",
            if params.dry_run {
                "Dry-Run演练"
            } else {
                "实机写入"
            },
            params.container_id,
            params.asset_category,
            remaining_quota.len(),
            total_quota_needed,
            max_locks_cap
        ),
    );

    if remaining_quota.is_empty() {
        on_progress("autolock:nothing_to_lock".to_owned(), 100);
        return Ok(InventoryAutoLockResult {
            account_profile_id: params.account_profile_id.clone(),
            device_uri: params.device_uri.clone(),
            container_id: params.container_id.clone(),
            asset_category: params.asset_category.clone(),
            dry_run: params.dry_run,
            pages_scanned: 0,
            planned_lock_count: 0,
            executed_lock_count: 0,
            skipped_locked_count: 0,
            skipped_low_confidence_count: 0,
            skipped_no_card_frame_count: 0,
            before_screenshot_path: None,
            after_screenshot_path: None,
            audit_log_id: None,
            elapsed_ms: t0.elapsed().as_millis() as u64,
            actions: Vec::new(),
        });
    }

    // 2. Auto-navigate to target warehouse container & tab (Fail-Closed on NotReached)
    if params.auto_navigate {
        on_progress("autolock:navigating".to_owned(), 5);
        let mut ai_budget = configured_ai_recovery_budget(ledger.data_root());
        match ensure_target_container_and_tab(
            driver,
            ledger.data_root(),
            &mut ai_budget,
            &params.container_id,
            &params.asset_category,
            wait_for_settle,
            cancel_rx,
            on_progress,
        )
        .await?
        {
            NavOutcome::Ready => {}
            NavOutcome::ReadyEmpty => {
                on_progress("autolock:empty_container".to_owned(), 100);
                return Ok(InventoryAutoLockResult {
                    account_profile_id: params.account_profile_id.clone(),
                    device_uri: params.device_uri.clone(),
                    container_id: params.container_id.clone(),
                    asset_category: params.asset_category.clone(),
                    dry_run: params.dry_run,
                    pages_scanned: 0,
                    planned_lock_count: 0,
                    executed_lock_count: 0,
                    skipped_locked_count: 0,
                    skipped_low_confidence_count: 0,
                    skipped_no_card_frame_count: 0,
                    before_screenshot_path: None,
                    after_screenshot_path: None,
                    audit_log_id: None,
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                    actions: Vec::new(),
                });
            }
            NavOutcome::NotReached => {
                anyhow::bail!(
                    "按需加锁中止(fail-closed)：无法自动导航到目标仓库 ({}/{})",
                    params.container_id,
                    params.asset_category
                );
            }
        }
    }

    // 3. Capture initial before-frame & save audit snapshot
    let ts_ms = now_epoch_ms();
    let audit_dir = ledger
        .data_root()
        .join("audit_snapshots")
        .join(params.account_profile_id.as_str());
    std::fs::create_dir_all(&audit_dir)?;

    let raw_first = driver.capture_rgba_frame().await?;
    let cal_first = ViewportCalibrator::calibrate_frame(&raw_first)?;
    let mut norm_frame =
        ViewportCalibrator::normalize_frame_to_1080p(&raw_first, &cal_first.transform)?;
    let mut before_annotated = norm_frame.clone();
    let before_relpath = format!(
        "audit_snapshots/{}/autolock_before_{ts_ms}.png",
        params.account_profile_id.as_str()
    );
    let before_abs = ledger.data_root().join(&before_relpath);

    let active_viewport = if params.container_id == "second_archive" {
        FGO_SECOND_ARCHIVE_VIEWPORT
    } else {
        FGO_GRID_VIEWPORT
    };
    let allowed_prefixes: &[&str] = match params.asset_category.as_str() {
        "servant" => &["svt:"],
        "craft_essence" => &["ce:"],
        "command_code" => &["cc:"],
        _ => &["svt:", "ce:"],
    };

    // 4. If live write (`!dry_run`), enter and verify FGO CN `统一锁定` mode (fail-closed!)
    let mut entered_lock_mode = false;
    if !params.dry_run {
        match detect_unified_lock_mode_active(&norm_frame.data, norm_frame.width, norm_frame.height)
        {
            Some(true) => {
                entered_lock_mode = true;
            }
            Some(false) => {
                driver
                    .tap(PT_SIDEBAR_UNIFIED_LOCK, Duration::from_millis(70))
                    .await?;
                if wait_for_settle {
                    tokio::time::sleep(Duration::from_millis(650)).await;
                }
                let post_toggle = driver.capture_rgba_frame().await?;
                let cal_post = ViewportCalibrator::calibrate_frame(&post_toggle)?;
                norm_frame = ViewportCalibrator::normalize_frame_to_1080p(
                    &post_toggle,
                    &cal_post.transform,
                )?;
                if detect_unified_lock_mode_active(
                    &norm_frame.data,
                    norm_frame.width,
                    norm_frame.height,
                ) != Some(true)
                {
                    encode_rgba_to_png(&norm_frame, &before_abs)?;
                    anyhow::bail!(
                        "按需加锁中止(fail-closed)：点击左侧「统一锁定」后未能确认进入锁定模式，拒绝写入"
                    );
                }
                entered_lock_mode = true;
            }
            None => {
                encode_rgba_to_png(&norm_frame, &before_abs)?;
                anyhow::bail!(
                    "按需加锁中止(fail-closed)：当前画面左侧栏未检测到「统一锁定」按钮，拒绝写入"
                );
            }
        }
    }

    let mut actions: Vec<AutoLockSlotActionDto> = Vec::new();
    let mut planned_lock_count = 0usize;
    let mut executed_lock_count = 0usize;
    let mut skipped_locked_count = 0usize;
    let mut skipped_low_confidence_count = 0usize;
    let mut skipped_no_card_frame_count = 0usize;
    let mut pages_scanned = 0u32;
    let mut prev_norm: Option<RgbaFrame> = None;
    let mut unchanged_pages = 0u32;

    let max_pages = params.max_pages.clamp(1, 200);
    let swipe_from = LogicalPoint::new(
        active_viewport.x + active_viewport.width * 0.5,
        active_viewport.y + 520.0,
    );
    let swipe_to = LogicalPoint::new(
        active_viewport.x + active_viewport.width * 0.5,
        active_viewport.y + 230.0,
    );

    for page_idx in 0..max_pages {
        if is_cancelled() {
            log_warn("auto_lock", "收到急停/取消信号，立即中止按需加锁");
            break;
        }
        if planned_lock_count >= max_locks_cap || remaining_quota.values().all(|&q| q == 0) {
            break;
        }

        let cur_norm = if page_idx == 0 {
            norm_frame.clone()
        } else {
            let raw = driver.capture_rgba_frame().await?;
            let cal = ViewportCalibrator::calibrate_frame(&raw)?;
            ViewportCalibrator::normalize_frame_to_1080p(&raw, &cal.transform)?
        };

        // Bail out safely if empty list notice or non-warehouse screen appears mid-run
        if is_empty_list_notice(&cur_norm.data, cur_norm.width, cur_norm.height) {
            break;
        }
        let screen_state = detect_fgo_screen_state(&cur_norm.data, cur_norm.width, cur_norm.height);
        if matches!(
            screen_state,
            FgoUiScreenState::ModalWithTopRightClose
                | FgoUiScreenState::FilterDialog
                | FgoUiScreenState::FormationMenu
                | FgoUiScreenState::ReturnShop
        ) {
            log_warn(
                "auto_lock",
                format!("按需加锁中途检测到非仓库界面 {screen_state:?}，安全停机"),
            );
            break;
        }

        if let Some(ref prev) = prev_norm {
            let diff = viewport_diff_ratio(
                &prev.data,
                &cur_norm.data,
                cur_norm.width,
                cur_norm.height,
                active_viewport,
                16,
            );
            if diff < 0.008 {
                unchanged_pages += 1;
                if unchanged_pages >= 2 {
                    break;
                }
            } else {
                unchanged_pages = 0;
            }
        }

        pages_scanned = page_idx + 1;
        let pct = (10 + ((page_idx + 1) * 80 / max_pages).min(80)) as u8;
        on_progress(format!("autolock:page_{}", page_idx + 1), pct);

        let segmented = GridSegmenter::segment_frame(
            &cur_norm.data,
            cur_norm.width,
            cur_norm.height,
            active_viewport,
        )?;

        for cell in &segmented.cells {
            if is_cancelled()
                || planned_lock_count >= max_locks_cap
                || remaining_quota.values().all(|&q| q == 0)
            {
                break;
            }

            // LAYER 1: Structural card-frame presence guard (blocks empty/shimmer/notice slots!)
            let presence = check_card_frame_presence(&cell.normalized_128x140)?;
            if !presence.has_real_card_content {
                skipped_no_card_frame_count += 1;
                continue;
            }

            // LAYER 2: Strict Zero-Unlock physical guard (`FEAT-SAFE-01`)
            // Uses the live-verified outside-left padlock probe (`detect_card_padlock`, rc.26/rc.32)
            // together with conservative inner corner ROI & dimmed-overlay checks.
            let roi = inspect_card_rois(&cell.normalized_128x140)?;
            let outer_padlock = detect_card_padlock(&cur_norm, cell.bounds);
            if roi.is_locked
                || outer_padlock
                || roi.lock_score >= WRITE_MODE_MAX_UNLOCKED_LOCK_SCORE
                || roi.is_dimmed
            {
                skipped_locked_count += 1;
                continue;
            }

            // LAYER 3: Strict `FEAT-SAFE-02` write-mode similarity & margin threshold (0.995 / 0.015)
            let phash = compute_center_dhash64(
                &cell.normalized_128x140,
                CARD_NORM_WIDTH,
                CARD_NORM_HEIGHT,
            )?;
            let emb = extract_center_embedding_128(
                &cell.normalized_128x140,
                CARD_NORM_WIDTH,
                CARD_NORM_HEIGHT,
            )?;
            let decision = pack
                .feature_index
                .search_with_prefixes(phash, &emb, allowed_prefixes);
            if decision.is_unknown
                || decision.top1_similarity < MIN_SIMILARITY_THRESHOLD
                || decision.margin < MIN_SIMILARITY_MARGIN
            {
                skipped_low_confidence_count += 1;
                continue;
            }

            // LAYER 4: Check & atomically decrement remaining lock quota for this `asset_id`
            let Some(quota_left) = remaining_quota.get_mut(&decision.asset_id) else {
                continue;
            };
            if *quota_left == 0 {
                continue;
            }

            let display_name = pack
                .catalog
                .get(&decision.asset_id)
                .map(|c| c.display_name.clone())
                .unwrap_or_else(|| decision.asset_id.clone());

            // LAYER 5: Dry-run annotation vs live tap in verified `统一锁定` mode
            let executed = if params.dry_run {
                if page_idx == 0 {
                    draw_rect(&mut before_annotated, cell.bounds, [0, 235, 180, 255], 4);
                }
                false
            } else {
                let center_logical = LogicalPoint::new(
                    cell.bounds.x + cell.bounds.width * 0.5,
                    cell.bounds.y + cell.bounds.height * 0.5,
                );
                driver
                    .tap(center_logical, Duration::from_millis(65))
                    .await?;
                if wait_for_settle {
                    tokio::time::sleep(Duration::from_millis(240)).await;
                }
                executed_lock_count += 1;
                true
            };

            *quota_left -= 1;
            planned_lock_count += 1;
            actions.push(AutoLockSlotActionDto {
                page: page_idx + 1,
                row: cell.row,
                col: cell.col,
                asset_id: decision.asset_id.clone(),
                display_name,
                confidence: decision.top1_similarity,
                margin: decision.margin,
                lock_score: roi.lock_score,
                bounds_x: cell.bounds.x,
                bounds_y: cell.bounds.y,
                bounds_width: cell.bounds.width,
                bounds_height: cell.bounds.height,
                executed,
                skipped_reason: None,
            });
        }

        prev_norm = Some(cur_norm);

        if planned_lock_count >= max_locks_cap || remaining_quota.values().all(|&q| q == 0) {
            break;
        }
        if page_idx + 1 < max_pages {
            driver
                .swipe(
                    swipe_from,
                    swipe_to,
                    SwipeOptions {
                        duration_ms: 420,
                        end_hold_ms: SCROLL_END_HOLD_MS,
                        steps: 14,
                    },
                )
                .await?;
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(420)).await;
            }
        }
    }

    // 5. Save before-evidence PNG & exit lock mode + save after-evidence PNG on live write
    encode_rgba_to_png(&before_annotated, &before_abs)?;

    let after_abs_str = if !params.dry_run && entered_lock_mode {
        // Exit unified lock mode cleanly so FGO CN commits queued lock changes
        let _ = driver
            .tap(PT_SIDEBAR_NORMAL_MODE, Duration::from_millis(70))
            .await;
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(650)).await;
        }
        let after_rel = format!(
            "audit_snapshots/{}/autolock_after_{ts_ms}.png",
            params.account_profile_id.as_str()
        );
        let after_abs = ledger.data_root().join(&after_rel);
        if let Ok(raw_after) = driver.capture_rgba_frame().await {
            if let Ok(cal_after) = ViewportCalibrator::calibrate_frame(&raw_after) {
                if let Ok(norm_after) =
                    ViewportCalibrator::normalize_frame_to_1080p(&raw_after, &cal_after.transform)
                {
                    let _ = encode_rgba_to_png(&norm_after, &after_abs);
                }
            }
        }
        Some(after_abs.to_string_lossy().into_owned())
    } else {
        None
    };

    // 6. Record immutable audit entry in SQLite
    let expected_json = json!(actions
        .iter()
        .map(|a| json!({
            "asset_id": a.asset_id,
            "display_name": a.display_name,
            "page": a.page,
            "row": a.row,
            "col": a.col,
            "confidence": a.confidence,
            "margin": a.margin,
            "lock_score": a.lock_score,
        }))
        .collect::<Vec<_>>());
    let verified_json = json!({
        "dry_run": params.dry_run,
        "planned_lock_count": planned_lock_count,
        "executed_lock_count": executed_lock_count,
        "skipped_locked_count": skipped_locked_count,
        "skipped_low_confidence_count": skipped_low_confidence_count,
        "skipped_no_card_frame_count": skipped_no_card_frame_count,
        "after_screenshot_path": after_abs_str,
    });
    let summary = format!(
        "按需加锁({}) [{}/{}] 计划={} 执行={} 跳过(已锁={},低置信={},无卡框={})",
        if params.dry_run { "Dry-Run" } else { "实机" },
        params.container_id,
        params.asset_category,
        planned_lock_count,
        executed_lock_count,
        skipped_locked_count,
        skipped_low_confidence_count,
        skipped_no_card_frame_count
    );
    let audit_id = ledger.record_audit_log(
        &params.account_profile_id,
        &SessionId::new(format!("autolock-{ts_ms}")),
        "fgo-auto-lock",
        AuditEventType::LowTierCommit,
        &summary,
        &expected_json,
        &verified_json,
        Some(&before_relpath),
        now_epoch_ms(),
    )?;

    log_info("auto_lock", &summary);
    on_progress("autolock:completed".to_owned(), 100);

    Ok(InventoryAutoLockResult {
        account_profile_id: params.account_profile_id.clone(),
        device_uri: params.device_uri.clone(),
        container_id: params.container_id.clone(),
        asset_category: params.asset_category.clone(),
        dry_run: params.dry_run,
        pages_scanned,
        planned_lock_count,
        executed_lock_count,
        skipped_locked_count,
        skipped_low_confidence_count,
        skipped_no_card_frame_count,
        before_screenshot_path: Some(before_abs.to_string_lossy().into_owned()),
        after_screenshot_path: after_abs_str,
        audit_log_id: Some(audit_id),
        elapsed_ms: t0.elapsed().as_millis() as u64,
        actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_hal::{MockReplayDriver, RecordedInput};
    use core_vision::{FeatureIndex, FeatureRecord};
    use ephemeris_plugin_sdk::{AccountProfileId, AssetRecord, CatalogEntry, LogicalRect};
    use std::collections::BTreeMap;

    fn paint_card_patch(
        frame: &mut RgbaFrame,
        rect: LogicalRect,
        seed: u8,
        paint_lock: bool,
    ) -> Vec<u8> {
        let x0 = rect.x.round() as u32;
        let y0 = rect.y.round() as u32;
        let w = rect.width.round() as u32;
        let h = rect.height.round() as u32;
        for dy in 0..h {
            for dx in 0..w {
                let x = x0 + dx;
                let y = y0 + dy;
                if x >= frame.width || y >= frame.height {
                    continue;
                }
                let is_border = dx < 10 || dx + 10 >= w || dy < 10 || dy + 10 >= h;
                let px = if is_border {
                    [225u8, 185, 70, 255]
                } else {
                    let s = seed as u32;
                    // Distinct per-seed high-contrast portrait pattern (luma < 190 so unlocked TL never spoofs white lock)
                    let r = (((dx * (s + 3) + dy * (s * 2 + 5)) % 165) + 20) as u8;
                    let g = (((dx * (s * 3 + 7) + dy * (s + 11)) % 155) + 20) as u8;
                    let b = (((dx * (s + 13) + dy * (s * 4 + 3)) % 150) + 25) as u8;
                    [r, g, b, 255]
                };
                let idx = ((y * frame.width + x) * 4) as usize;
                frame.data[idx..idx + 4].copy_from_slice(&px);
            }
        }
        if paint_lock {
            // Paint bright white lock icon in top-left of the card
            for dy in 12..44u32 {
                for dx in 12..44u32 {
                    let idx = (((y0 + dy) * frame.width + (x0 + dx)) * 4) as usize;
                    frame.data[idx..idx + 4].copy_from_slice(&[248, 248, 248, 255]);
                }
            }
        }
        core_vision::crop_and_resize_rgba(
            &frame.data,
            frame.width,
            frame.height,
            rect,
            CARD_NORM_WIDTH,
            CARD_NORM_HEIGHT,
        )
    }

    fn build_test_frame_and_pack(lock_mode_active: bool) -> (RgbaFrame, LoadedFeaturePack) {
        let mut frame = RgbaFrame::solid(1920, 1080, [28, 52, 78, 255], 0);
        let paint_box = |f: &mut RgbaFrame, x0: u32, y0: u32, w: u32, h: u32, col: [u8; 4]| {
            for y in y0..(y0 + h).min(1080) {
                for x in x0..(x0 + w).min(1920) {
                    let p = ((y * 1920 + x) * 4) as usize;
                    f.data[p..p + 4].copy_from_slice(&col);
                }
            }
        };
        // Inventory tab 0 active (warm orange) + tab 1/2 cool blue
        paint_box(&mut frame, 40, 145, 220, 40, [230, 130, 40, 255]);
        paint_box(&mut frame, 320, 145, 220, 40, [40, 120, 190, 255]);
        paint_box(&mut frame, 600, 145, 220, 40, [40, 120, 190, 255]);
        // Sidebar buttons
        if lock_mode_active {
            paint_box(&mut frame, 10, 350, 72, 48, [35, 120, 185, 255]);
            paint_box(&mut frame, 10, 512, 72, 48, [225, 130, 50, 255]);
        } else {
            paint_box(&mut frame, 10, 350, 72, 48, [225, 130, 50, 255]);
            paint_box(&mut frame, 10, 512, 72, 48, [35, 120, 185, 255]);
        }

        let cell_w = FGO_GRID_VIEWPORT.width / 6.0;
        let cell_h = cell_w * (300.0 / 281.0);
        // Paint 2 rows:
        // (0,0): unlocked svt:100100 (target!)
        // (0,1): LOCKED svt:100100 (MUST NEVER BE TAPPED!)
        // (0,2..5) & (1,0..5): distinct unlocked background servants not in quota, except (1,5) left EMPTY!
        let mut seeds_by_slot: Vec<(usize, usize, &str, u8, bool)> = vec![
            (0, 0, "svt:100100", 7, false),
            (0, 1, "svt:100100", 7, true),
            (0, 2, "svt:200100", 19, false),
            (0, 3, "svt:200200", 31, false),
            (0, 4, "svt:200300", 43, false),
            (0, 5, "svt:200400", 59, false),
            (1, 0, "svt:200500", 71, false),
            (1, 1, "svt:200600", 83, false),
            (1, 2, "svt:200700", 97, false),
            (1, 3, "svt:200800", 109, false),
            (1, 4, "svt:200900", 127, false),
        ];
        let mut catalog_order = Vec::new();
        let mut asset_ids = Vec::new();
        let mut records = Vec::new();
        let mut seen = HashSet::new();

        // 1. Paint ALL 11 cards first so GridSegmenter sees the exact final frame geometry
        for &(r, c, _, seed, locked) in &seeds_by_slot {
            let rect = LogicalRect::new(
                FGO_GRID_VIEWPORT.x + c as f32 * cell_w + 14.0,
                FGO_GRID_VIEWPORT.y + r as f32 * cell_h + 15.0,
                cell_w - 28.0,
                cell_h - 30.0,
            );
            let _ = paint_card_patch(&mut frame, rect, seed, locked);
        }

        // 2. Segment the completed frame once and index each distinct card's exact crop
        let seg_after =
            GridSegmenter::segment_frame(&frame.data, frame.width, frame.height, FGO_GRID_VIEWPORT)
                .unwrap();

        for (r, c, aid, _, _) in seeds_by_slot.drain(..) {
            if seen.insert(aid.to_owned()) {
                let idx = asset_ids.len() as u32;
                asset_ids.push(aid.to_owned());
                catalog_order.push(CatalogEntry {
                    game_id: "game-fgo-cn".into(),
                    asset_id: aid.to_owned(),
                    asset_category: "servant".into(),
                    rarity: 5,
                    display_name: format!("Test-{aid}"),
                    icon_hash: "h".into(),
                    hard_protected: false,
                    protection_reason: None,
                    meta_json: json!({}),
                    pack_version: "test".into(),
                });
                if let Some(cell) = seg_after.cells.iter().find(|sc| sc.row == r && sc.col == c) {
                    let phash = compute_center_dhash64(
                        &cell.normalized_128x140,
                        CARD_NORM_WIDTH,
                        CARD_NORM_HEIGHT,
                    )
                    .unwrap();
                    let emb = extract_center_embedding_128(
                        &cell.normalized_128x140,
                        CARD_NORM_WIDTH,
                        CARD_NORM_HEIGHT,
                    )
                    .unwrap();
                    records.push(FeatureRecord {
                        asset_id_idx: idx,
                        phash,
                        vec: emb,
                    });
                }
            }
        }

        // Also inject a spoofed feature record matching the EMPTY (1,5) slot with 1.000 similarity!
        // Proves Layer 1 (`check_card_frame_presence`) blocks empty slots EVEN AT 1.000 similarity!
        if let Some(empty_cell) = seg_after.cells.iter().find(|sc| sc.row == 1 && sc.col == 5) {
            let spoof_idx = asset_ids.len() as u32;
            asset_ids.push("svt:999999".to_owned());
            catalog_order.push(CatalogEntry {
                game_id: "game-fgo-cn".into(),
                asset_id: "svt:999999".into(),
                asset_category: "servant".into(),
                rarity: 5,
                display_name: "SpoofEmptySlot".into(),
                icon_hash: "s".into(),
                hard_protected: false,
                protection_reason: None,
                meta_json: json!({}),
                pack_version: "test".into(),
            });
            records.push(FeatureRecord {
                asset_id_idx: spoof_idx,
                phash: compute_center_dhash64(
                    &empty_cell.normalized_128x140,
                    CARD_NORM_WIDTH,
                    CARD_NORM_HEIGHT,
                )
                .unwrap(),
                vec: extract_center_embedding_128(
                    &empty_cell.normalized_128x140,
                    CARD_NORM_WIDTH,
                    CARD_NORM_HEIGHT,
                )
                .unwrap(),
            });
        }

        let catalog = catalog_order
            .iter()
            .cloned()
            .map(|c| (c.asset_id.clone(), c))
            .collect();
        let pack = LoadedFeaturePack {
            pack_version: "test-pack".into(),
            path: std::path::PathBuf::from("test.ephpack"),
            catalog,
            catalog_order,
            feature_index: FeatureIndex::new(asset_ids, records),
            thumbs: BTreeMap::new(),
        };
        (frame, pack)
    }

    fn seed_ledger_needing_lock(root: &Path, acc: &AccountProfileId) -> LedgerStore {
        let ledger = LedgerStore::open_in_memory(root).unwrap();
        ensure_account_profile(&ledger, acc, "game-fgo-cn", "mock://lock").unwrap();
        // svt:100100: 1 locked + 1 unlocked (needs 1 lock to reach keep=5)
        // svt:999999 (spoofed empty slot): 0 locked + 1 unlocked (would be locked if Layer 1 failed!)
        let recs = vec![
            AssetRecord {
                instance_uid: "a1".into(),
                snapshot_id: String::new(),
                account_profile_id: acc.clone(),
                game_id: "game-fgo-cn".into(),
                container_id: "inventory".into(),
                asset_id: "svt:100100".into(),
                asset_category: "servant".into(),
                rarity: 5,
                is_locked: true,
                confidence: 0.999,
                grid_order_index: 0,
                attrs_json: json!({}),
                captured_at: 1000,
            },
            AssetRecord {
                instance_uid: "a2".into(),
                snapshot_id: String::new(),
                account_profile_id: acc.clone(),
                game_id: "game-fgo-cn".into(),
                container_id: "inventory".into(),
                asset_id: "svt:100100".into(),
                asset_category: "servant".into(),
                rarity: 5,
                is_locked: false,
                confidence: 0.999,
                grid_order_index: 1,
                attrs_json: json!({}),
                captured_at: 1000,
            },
            AssetRecord {
                instance_uid: "a3".into(),
                snapshot_id: String::new(),
                account_profile_id: acc.clone(),
                game_id: "game-fgo-cn".into(),
                container_id: "inventory".into(),
                asset_id: "svt:999999".into(),
                asset_category: "servant".into(),
                rarity: 5,
                is_locked: false,
                confidence: 0.999,
                grid_order_index: 2,
                attrs_json: json!({}),
                captured_at: 1000,
            },
        ];
        ledger
            .record_completed_snapshot(acc, "game-fgo-cn", "inventory", "servant", &recs, 2000)
            .unwrap();
        ledger
    }

    #[tokio::test]
    async fn dry_run_plans_unlocked_target_blocks_locked_and_empty_slot_with_zero_taps() {
        let tmp = std::env::temp_dir().join(format!("eph-autolock-dry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let acc = AccountProfileId::new("acc-lock");
        let ledger = seed_ledger_needing_lock(&tmp, &acc);
        let (frame, pack) = build_test_frame_and_pack(false);
        let driver =
            MockReplayDriver::from_frames("mock://lock", "Mock Lock", vec![frame], true).unwrap();

        let params = InventoryAutoLockParams {
            account_profile_id: acc.clone(),
            game_id: "game-fgo-cn".into(),
            device_uri: "mock://lock".into(),
            container_id: "inventory".into(),
            asset_category: "servant".into(),
            servant_keep_target: 5,
            ce_keep_target: 5,
            dry_run: true,
            max_locks_per_run: 10,
            max_pages: 1,
            auto_navigate: false,
            asset_ids_filter: vec![],
            pack_path: None,
        };

        let res = auto_lock_with_driver(
            &driver,
            &pack,
            &params,
            &ledger,
            None,
            false,
            &mut |_, _| {},
        )
        .await
        .unwrap();

        assert!(res.dry_run);
        assert_eq!(
            res.planned_lock_count, 1,
            "only unlocked svt:100100 at (0,0)"
        );
        assert_eq!(res.executed_lock_count, 0, "dry-run must execute 0 taps");
        assert_eq!(res.actions[0].asset_id, "svt:100100");
        assert_eq!(res.actions[0].col, 0);
        assert!(
            res.skipped_locked_count >= 1,
            "locked (0,1) must be skipped"
        );
        assert!(
            res.skipped_no_card_frame_count >= 1,
            "spoofed empty slot (1,5) must be blocked by card-frame presence guard"
        );
        assert!(
            driver.recorded_inputs().is_empty(),
            "dry-run must inject ZERO input actions"
        );
        assert!(res
            .before_screenshot_path
            .as_deref()
            .is_some_and(|p| Path::new(p).is_file()));
        assert!(res.audit_log_id.is_some());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn live_auto_lock_taps_only_verified_unlocked_card_and_never_taps_locked_or_empty() {
        let tmp = std::env::temp_dir().join(format!("eph-autolock-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let acc = AccountProfileId::new("acc-lock-live");
        let ledger = seed_ledger_needing_lock(&tmp, &acc);
        let (frame, pack) = build_test_frame_and_pack(true);
        let driver =
            MockReplayDriver::from_frames("mock://lock", "Mock Lock", vec![frame], true).unwrap();

        let params = InventoryAutoLockParams {
            account_profile_id: acc.clone(),
            game_id: "game-fgo-cn".into(),
            device_uri: "mock://lock".into(),
            container_id: "inventory".into(),
            asset_category: "servant".into(),
            servant_keep_target: 5,
            ce_keep_target: 5,
            dry_run: false,
            max_locks_per_run: 10,
            max_pages: 1,
            auto_navigate: false,
            asset_ids_filter: vec![],
            pack_path: None,
        };

        let res = auto_lock_with_driver(
            &driver,
            &pack,
            &params,
            &ledger,
            None,
            false,
            &mut |_, _| {},
        )
        .await
        .unwrap();

        assert!(!res.dry_run);
        assert_eq!(res.planned_lock_count, 1);
        assert_eq!(res.executed_lock_count, 1);
        assert_eq!(res.actions[0].asset_id, "svt:100100");
        assert!(res.actions[0].executed);
        assert!(res
            .after_screenshot_path
            .as_deref()
            .is_some_and(|p| Path::new(p).is_file()));

        // Verify recorded taps: exactly 1 tap on cell (0,0) center + 1 tap on sidebar normal mode exit
        let taps: Vec<LogicalPoint> = driver
            .recorded_inputs()
            .into_iter()
            .filter_map(|a| match a {
                RecordedInput::Tap { logical, .. } => Some(logical),
                _ => None,
            })
            .collect();
        assert_eq!(
            taps.len(),
            2,
            "expected 1 card lock tap + 1 exit-lock-mode tap"
        );
        // Card (0,0) sits in x ∈ [110..391], y ∈ [277..577]
        assert!(
            taps[0].x >= 110.0 && taps[0].x <= 391.0,
            "card tap x={}",
            taps[0].x
        );
        assert!(
            taps[0].y >= 277.0 && taps[0].y <= 577.0,
            "card tap y={}",
            taps[0].y
        );
        // Exit lock mode tap on left sidebar normal button (46, 344)
        assert!((taps[1].x - PT_SIDEBAR_NORMAL_MODE.x).abs() <= 2.0);
        assert!((taps[1].y - PT_SIDEBAR_NORMAL_MODE.y).abs() <= 2.0);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
