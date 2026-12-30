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

use crate::live_harvest::{FrameSink, MirroringDriver};
use crate::live_runner::ensure_account_profile;
use crate::mm_templates::{
    gem_cost_state, locate_template, mm_template, search_window, GemCostState,
};
use crate::runtime_log::{log_debug, log_error, log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{
    decode_png_to_rgba, encode_rgba_to_png, open_live_driver_for, AppDisplayHint, DeviceDriver,
    RgbaFrame, ViewportCalibrator,
};
use core_ipc::{
    MmAnchorProbeDto, MmAnchorProfileResult, MmAnchorProfileSaveParams, MmAnchorSetParams,
    MmDailyHarvestParams, MmDailyHarvestResult, MmInspectParams, MmInspectResult, MmStageNoticeDto,
    MmStageOutcomeDto,
};
use core_ledger::{now_epoch_ms, AuditEventType, LedgerStore};
use core_vision::{
    detect_diamond_icon_in_rect, detect_red_dot_in_rect, is_button_enabled, viewport_diff_ratio,
};
use ephemeris_plugin_sdk::{LogicalPoint, LogicalRect, SessionId, LOGICAL_HEIGHT, LOGICAL_WIDTH};
use game_mementomori::{
    anchor_rect_on_frame, event_signin_claimable_card, guild_page, inspect_mm_frame,
    inspect_mm_frame_with_lobby_labels, is_gold_button_active, is_login_bonus_claim_active,
    locate_lobby_icon, mission_chest_claimable, navigation_zone_permit, point_in_vip_purchase_zone,
    raid_sweep_button_lit, reward_overlay_shown, scan_for_red_dot_candidates, scene_zone_permit,
    GuildPage, MmAnchorProfile, MmFrameDiagnostic, MmScreenState, GAME_ID, LOBBY_LABEL_ANCHORS,
    RED_DOT_EXPLORE_SKIP_KEYS,
};
use mm_daily_routine::{
    plan_daily_harvest, MmDailyConfig, MmDailyTaskId, MmTapAction, PLUGIN_ID,
    RED_DOT_EXPLORE_PLACEHOLDER,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::watch;

const MM_ANCHORS_FILENAME: &str = "mm_anchors.json";
const MAX_PREFLIGHT_DISMISS_ATTEMPTS: usize = 10;
/// How many times the pre-flight presses the gold 「領取」 of an event sign-in popup. Several days can
/// be claimable at once (the real page showed 「可領取」 on two days); the button greys out when
/// nothing is left, so this only bounds a button that never greys out.
const MAX_EVENT_SIGNIN_CLAIMS: usize = 3;
/// How many times the pre-flight selects a day card tagged 「可領取」 once the selected day is
/// claimed (rc.63: days 9 and 10 were both claimable; only the selected one was claimed, the popup
/// was closed and came back over later stages). Bounds a tag that selecting does not consume.
const MAX_EVENT_SIGNIN_CARD_SELECTS: usize = 3;
/// Settled checks in a row that must show a navigable screen before the pre-flight declares the
/// startup popups cleared. One clean frame is not enough: a claim is followed by a short
/// transition (reward popup, the next startup popup) during which a single frame can look clean.
/// The rc.56 live run trusted such a frame, left the event sign-in popup open, and lost the next
/// two stages to it.
const MM_PREFLIGHT_CLEAN_STREAK: u32 = 2;
/// Wait between those checks, long enough for a reward popup or the next startup popup to appear.
const MM_PREFLIGHT_RECHECK_MS: u64 = if cfg!(test) { 20 } else { 1_500 };
/// Most rounds the verified recovery spends bringing the game back from a failed stage.
const MM_RECOVERY_MAX_ROUNDS: usize = 4;

/// Entries the red-dot exploration may visit per run, and taps it may spend per entry. Exploration
/// is best-effort: over budget it stops with a note, never a failure (see the runner block).
const MAX_EXPLORE_ENTRIES: usize = 8;
const MAX_EXPLORE_TAPS_PER_ENTRY: usize = 6;
/// Claim/label templates the explorer looks for on an entered page (content band only: away from
/// the top bar and the bottom nav), in the order the runner tries them. 挑戰-style buttons are
/// deliberately absent: a battle start is not an exploration action.
const EXPLORE_BUTTON_TEMPLATES: &[&str] = &[
    "claim_all",
    "claim_row",
    "claim_gift_all",
    "claim_fountain",
    "sweep",
];
/// The page-content band an entered page is scanned across for claim buttons.
const EXPLORE_CONTENT_BAND: LogicalRect = LogicalRect::new(60.0, 170.0, 1800.0, 760.0);
/// Margin around a matched label that the price probe also covers (an amount with its diamond
/// icon sits beside or under the label on priced buttons).
const EXPLORE_PRICE_MARGIN: f32 = 30.0;
/// Where a confirmation dialog's buttons appear (same window `cancel_gem_dialog` searches).
const EXPLORE_DIALOG_AREA: LogicalRect = LogicalRect::new(300.0, 300.0, 1320.0, 640.0);

/// One claim/sweep button found on an explored page, by template on the current frame.
struct ExploreButton {
    point: LogicalPoint,
    label_key: &'static str,
    /// Size of the matched label template; the price probe covers it plus a margin.
    size: (f32, f32),
}

fn explore_buttons_on(frame: &RgbaFrame) -> Vec<ExploreButton> {
    let mut found: Vec<ExploreButton> = Vec::new();
    for &key in EXPLORE_BUTTON_TEMPLATES {
        // The band itself, unpadded: padding would reach into the bottom nav strip.
        for m in locate_template_all(frame, key, EXPLORE_CONTENT_BAND) {
            // Skip a hit that duplicates one already found by an earlier (higher-priority)
            // template — the same button matched under two labels.
            if found.iter().any(|b| {
                (b.point.x - m.center.x).abs() < 60.0 && (b.point.y - m.center.y).abs() < 30.0
            }) {
                continue;
            }
            let (tw, th) = mm_template(key)
                .map(|t| t.template.size())
                .unwrap_or((120, 56));
            found.push(ExploreButton {
                point: m.center,
                label_key: key,
                size: (tw as f32, th as f32),
            });
        }
    }
    found
}

/// [`locate_template`] for every match inside `search`, best score first (the single-match variant
/// returns the best one; exploration wants the whole claimable list).
fn locate_template_all(
    frame: &RgbaFrame,
    key: &str,
    search: LogicalRect,
) -> Vec<core_vision::GlyphMatch> {
    let Some(t) = mm_template(key) else {
        return Vec::new();
    };
    core_vision::find_glyph_all(
        &frame.data,
        frame.width,
        frame.height,
        &t.template,
        search,
        t.min_score,
        24.0,
    )
}

/// What one [`explore_red_dots`] pass did. The stage loop folds these into its counters and
/// notes; a failed exploration is only ever a note, never a stage failure.
struct ExploreOutcome {
    taps: usize,
    diamond_blocks: usize,
    claimed_any: bool,
    notes: Vec<String>,
    notices: Vec<MmStageNoticeDto>,
    final_frame: Option<RgbaFrame>,
}

/// Walks the red-dot entries the current lobby (or hub) frame shows, one by one:
///
/// 1. scan the known red-dot areas (`scan_for_red_dot_candidates`);
/// 2. skip entries owned by a dedicated stage (禮物箱/好友/任務/簽到/世界獎勵/精選組合/冒險) —
///    unknown entries (`anchor_key == None`) are the point of the stage and are entered too;
/// 3. inside a page, locate 「領取」/「掃蕩」 buttons by template on the content band; a button
///    whose rect shows a diamond icon is NOT tapped — the page is closed instead and the block is
///    counted in `diamond_blocks`;
/// 4. a real claim goes through `tap_guarded_point` (forbidden zones still enforced), then
///    `clear_blocking_modals_before_hub` handles the reward overlay the claim may leave;
/// 5. after every entry the game is brought back to a navigable screen
///    (`return_to_lobby_verified`), with a per-entry evidence screenshot `mm_explore_*`.
///
/// Every tap budget (`MAX_EXPLORE_TAPS_PER_ENTRY` per entry, `MAX_EXPLORE_ENTRIES` per run) ends
/// that entry or the whole pass with a note. Errors returned here mean cancellation or a capture
/// failure the caller cannot hide.
#[allow(clippy::too_many_arguments)]
async fn explore_red_dots(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    cfg: &MmDailyConfig,
    cancel_rx: Option<&watch::Receiver<bool>>,
    debug_dir: &Path,
    ts: i64,
    stage_idx: usize,
    reference: Option<&RgbaFrame>,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<ExploreOutcome> {
    let mut out = ExploreOutcome {
        taps: 0,
        diamond_blocks: 0,
        claimed_any: false,
        notes: Vec::new(),
        notices: Vec::new(),
        final_frame: None,
    };
    // Every tap of this pass (entries, claims, closes, the recovery's) is counted from the shared
    // counter, so no path can forget to report one.
    let taps_at_start = *total_executed_taps;
    let mut frame = match reference {
        Some(f) => f.clone(),
        None => capture_norm_frame(driver).await?,
    };
    // Entry points already tried this pass: a badge that stays lit after its page was checked (or
    // whose tap was refused) is not entered again.
    let mut tried: Vec<LogicalPoint> = Vec::new();

    for entry_no in 0..MAX_EXPLORE_ENTRIES {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("紅點探索收到急停信號");
        }
        // The red-dot areas are lobby areas: scanning any other page would take its art for
        // entries. Go back to the lobby first, and stop when that cannot be confirmed.
        let (lobby, on_lobby, label) =
            explore_back_to_lobby(driver, profile, cfg, frame, tap_seq, total_executed_taps)
                .await?;
        frame = lobby;
        if !on_lobby {
            out.notes.push(format!(
                "紅點探索：無法確認回到主頁大廳（目前為「{label}」），停止探索"
            ));
            break;
        }
        let candidates =
            scan_for_red_dot_candidates(&frame.data, frame.width, frame.height, profile);
        let next = candidates.into_iter().find(|c| {
            c.anchor_key
                .is_none_or(|key| !RED_DOT_EXPLORE_SKIP_KEYS.contains(&key))
                && !tried
                    .iter()
                    .any(|t| (t.x - c.point.x).abs() < 45.0 && (t.y - c.point.y).abs() < 45.0)
        });
        let Some(candidate) = next else {
            out.notes
                .push(format!("紅點探索完成：共檢查 {entry_no} 個入口"));
            break;
        };
        tried.push(candidate.point);
        let tag = candidate
            .anchor_key
            .map(|k| k.to_owned())
            .unwrap_or_else(|| "unknown".to_owned());

        // Enter the entry. The tap is guarded (jitter + forbidden zones); a refusal is a note.
        let after = tap_guarded_point(
            driver,
            profile,
            candidate.point,
            &tag,
            &format!("紅點探索・進入入口 ({tag})"),
            cfg.jitter_radius_px,
            cfg.step_delay_ms + 400,
            tap_seq,
            total_executed_taps,
        )
        .await?;
        let Some(mut page) = after else {
            out.notes
                .push(format!("入口 {tag} 的點擊被禁區攔截，跳過該入口，未點擊"));
            continue;
        };
        let _ = encode_rgba_to_png(
            &page,
            &debug_dir.join(format!(
                "mm_explore_{ts}_s{stage_idx}_e{}_{}.png",
                entry_no + 1,
                tag
            )),
        );

        // Work the page: bounded taps on template-located claim buttons only.
        let mut entry_taps = 1usize; // the entry tap itself
        'page: while entry_taps < MAX_EXPLORE_TAPS_PER_ENTRY {
            if cancel_rx.is_some_and(|rx| *rx.borrow()) {
                anyhow::bail!("紅點探索收到急停信號");
            }
            let diag = inspect_mm_frame(&page.data, page.width, page.height, profile);
            // Paid-shop surfaces are never worked: 商城更新/神秘攤販/VIP purchase controls live
            // there, and their "red dots" are marketing badges, not claimables.
            if matches!(
                diag.screen_state,
                MmScreenState::PacksShop | MmScreenState::VipPrivileges
            ) {
                out.notes.push(format!(
                    "入口 {tag} 進入的是付費商店頁面（{}），零點擊離開",
                    diag.screen_label_zh_tw
                ));
                break 'page;
            }
            // One button per pass: a tap changes the page, so the next button is located on the
            // new frame — never tapped at a coordinate read from the old one.
            let Some(button) = explore_buttons_on(&page).into_iter().next() else {
                break 'page;
            };
            // Price probe: the label plus a margin, where a diamond icon and amount would sit.
            let probe = LogicalRect::new(
                button.point.x - button.size.0 / 2.0 - EXPLORE_PRICE_MARGIN,
                button.point.y - button.size.1 / 2.0 - EXPLORE_PRICE_MARGIN,
                button.size.0 + 2.0 * EXPLORE_PRICE_MARGIN,
                button.size.1 + 2.0 * EXPLORE_PRICE_MARGIN,
            );
            let priced = detect_diamond_icon_in_rect(&page.data, page.width, page.height, probe);
            if priced.diamond_detected {
                out.diamond_blocks += 1;
                out.notes.push(format!(
                    "入口 {tag}：「{}」按鈕旁檢出鑽石圖標，不點擊，關閉頁面",
                    button.label_key
                ));
                break 'page;
            }
            let before = page.clone();
            let Some(after) = tap_guarded_point(
                driver,
                profile,
                button.point,
                &format!("explore_{tag}"),
                &format!("紅點探索・{} ({tag})", button.label_key),
                cfg.jitter_radius_px,
                cfg.step_delay_ms + 350,
                tap_seq,
                total_executed_taps,
            )
            .await?
            else {
                out.notes.push(format!(
                    "入口 {tag}：「{}」按鈕落入禁區，未點擊",
                    button.label_key
                ));
                break 'page;
            };
            entry_taps += 1;
            page = after;
            if frame_change_ratio(&before, &page) < MM_TAP_EFFECT_MIN_DIFF {
                // A greyed (already claimed) button still matches its label: stop instead of
                // pressing it again until the budget runs out.
                out.notes.push(format!(
                    "入口 {tag}：「{}」點擊後畫面無變化（已領完或置灰），停止該入口",
                    button.label_key
                ));
                break 'page;
            }
            // Any claim can open the gem-cost confirmation: 取消, never 確定.
            if gem_cost_state(&page) == GemCostState::Paid {
                out.diamond_blocks += 1;
                let (after, taps) =
                    cancel_gem_dialog(driver, profile, &page, tap_seq, cancel_rx).await?;
                *total_executed_taps += taps;
                page = after;
                out.notes.push(format!(
                    "入口 {tag}：「{}」後出現鑽石消費確認框，已取消，未花鑽石",
                    button.label_key
                ));
                break 'page;
            }
            out.claimed_any = true;
            // A free 掃蕩 opens its own confirmation whose button is labelled 掃蕩 as well; its
            // cost row was just read as not paid, so it is confirmed once.
            if button.label_key == "sweep" && entry_taps < MAX_EXPLORE_TAPS_PER_ENTRY {
                let diag = inspect_mm_frame(&page.data, page.width, page.height, profile);
                let confirm = if diag.modal_backdrop_dark {
                    locate_template(&page, "sweep", EXPLORE_DIALOG_AREA)
                } else {
                    None
                };
                if let Some(m) = confirm {
                    if let Some(after) = tap_guarded_point(
                        driver,
                        profile,
                        m.center,
                        &format!("explore_{tag}"),
                        &format!("紅點探索・確認掃蕩 ({tag})"),
                        cfg.jitter_radius_px,
                        cfg.step_delay_ms + 350,
                        tap_seq,
                        total_executed_taps,
                    )
                    .await?
                    {
                        entry_taps += 1;
                        page = after;
                        if gem_cost_state(&page) == GemCostState::Paid {
                            out.diamond_blocks += 1;
                            let (after, taps) =
                                cancel_gem_dialog(driver, profile, &page, tap_seq, cancel_rx)
                                    .await?;
                            *total_executed_taps += taps;
                            page = after;
                            break 'page;
                        }
                    }
                }
            }
            // A claim leaves a reward overlay; the preflight block clears every popup the game
            // stacks and returns once the screen is navigable again.
            let diag = inspect_mm_frame(&page.data, page.width, page.height, profile);
            if diag.modal_backdrop_dark || diag.screen_state == MmScreenState::RewardOrNoticePopup {
                let (clean, _) = clear_blocking_modals_before_hub(
                    driver,
                    profile,
                    cfg,
                    debug_dir,
                    ts,
                    cancel_rx,
                    page,
                    diag,
                    tap_seq,
                    total_executed_taps,
                    &mut out.diamond_blocks,
                    &mut |_: String, _: u8| {},
                )
                .await?;
                page = clean;
            }
        }
        if entry_taps >= MAX_EXPLORE_TAPS_PER_ENTRY {
            out.notes.push(format!(
                "入口 {tag} 的點擊數已達單入口上限 {MAX_EXPLORE_TAPS_PER_ENTRY}，停止該入口"
            ));
        }

        // Leave the page. A full-screen page (no bottom bar, no dimmed backdrop) is left through
        // its top-left back arrow: the recovery below would tap the bottom-left home slot, which
        // on an unfamiliar page can be any control.
        let diag = inspect_mm_frame(&page.data, page.width, page.height, profile);
        if !diag.bottom_nav_visible && !diag.modal_backdrop_dark {
            if let Some(after) = tap_guarded_anchor(
                driver,
                profile,
                "back_button",
                "紅點探索・返回上一頁",
                cfg.jitter_radius_px,
                cfg.step_delay_ms,
                tap_seq,
                total_executed_taps,
            )
            .await?
            {
                page = after;
            }
        }
        // Then land on a verified navigable screen before the next entry.
        let (recovered, diag) = return_to_lobby_verified(
            driver,
            profile,
            cfg,
            cancel_rx,
            page,
            debug_dir,
            ts,
            tap_seq,
            total_executed_taps,
        )
        .await?;
        if !diag.bottom_nav_visible || diag.modal_backdrop_dark {
            anyhow::bail!(
                "紅點探索：入口 {tag} 結束後無法回到可導航畫面（目前為「{}」），中止探索以避免盲點；證據截圖：{}",
                diag.screen_label_zh_tw,
                debug_dir.join(format!("mm_recover_stuck_{ts}.png")).display()
            );
        }
        frame = recovered;
    }

    out.final_frame = Some(frame);
    out.taps = *total_executed_taps - taps_at_start;
    Ok(out)
}

/// Brings exploration back to the lobby: nothing to do on the lobby; on another navigable page
/// one guarded tap on the bottom-bar home slot. Returns the frame, whether it is the lobby, and
/// its label for the note. Popups are not handled here (`return_to_lobby_verified` did that).
async fn explore_back_to_lobby(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    cfg: &MmDailyConfig,
    frame: RgbaFrame,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<(RgbaFrame, bool, String)> {
    let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, profile);
    if diag.screen_state == MmScreenState::Lobby {
        return Ok((frame, true, diag.screen_label_zh_tw));
    }
    if !diag.bottom_nav_visible || diag.modal_backdrop_dark {
        return Ok((frame, false, diag.screen_label_zh_tw));
    }
    let tapped = tap_guarded_anchor(
        driver,
        profile,
        "nav_lobby",
        "紅點探索・返回主頁",
        cfg.jitter_radius_px,
        cfg.step_delay_ms,
        tap_seq,
        total_executed_taps,
    )
    .await?;
    let frame = match tapped {
        Some(f) => f,
        None => capture_norm_frame(driver).await?,
    };
    let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, profile);
    Ok((
        frame,
        diag.screen_state == MmScreenState::Lobby,
        diag.screen_label_zh_tw,
    ))
}

/// Safely taps a single named anchor with bounded jitter and runtime forbidden-zone enforcement.
///
/// Returns the settled frame that follows the tap, so the caller judges what the tap really did
/// instead of trusting a fixed sleep — or `None` when nothing was tapped (missing anchor, a
/// forbidden zone), in which case the caller must capture a frame before judging the screen.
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
) -> Result<Option<RgbaFrame>> {
    let Some(target) = profile.anchor_center(anchor_key) else {
        log_warn(
            "mementomori",
            format!("前置清理缺少錨點 `{anchor_key}`，跳過「{label}」"),
        );
        return Ok(None);
    };
    tap_guarded_point(
        driver,
        profile,
        target,
        anchor_key,
        label,
        jitter_radius_px,
        settle_ms,
        tap_seq,
        total_executed_taps,
    )
    .await
}

/// [`tap_guarded_anchor`] for a point located on the frame (a day card, a lobby icon found by its
/// label) instead of a remembered anchor. `permit_key` is the anchor the point stands for: it only
/// decides the navigation exemptions, the forbidden zones are still enforced after the jitter.
#[allow(clippy::too_many_arguments)]
async fn tap_guarded_point(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    target: LogicalPoint,
    permit_key: &str,
    label: &str,
    jitter_radius_px: f32,
    settle_ms: u64,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<Option<RgbaFrame>> {
    *tap_seq += 1;
    let jittered = bounded_human_jitter(target, *tap_seq, jitter_radius_px);
    if let Some(zone) = profile
        .point_in_forbidden_zone(jittered)
        .filter(|zone| !navigation_zone_permit(permit_key, &zone.id))
    {
        log_warn(
            "mementomori",
            format!(
                "前置清理禁區攔截：`{label}` ({:.1},{:.1}) 落入 `{}`，已跳過",
                jittered.x, jittered.y, zone.id
            ),
        );
        return Ok(None);
    }
    driver.tap(jittered, Duration::from_millis(75)).await?;
    *total_executed_taps += 1;
    tokio::time::sleep(Duration::from_millis(settle_ms)).await;
    let (settled, _, _) =
        wait_for_settled_frame(driver, None, MM_SETTLE_POLL_MS, MM_SETTLE_MAX_MS).await?;
    Ok(Some(settled))
}

/// Waits (up to [`MM_PAGE_WAIT_MS`]) until `first`, or a newer capture, shows `expected`. Returns
/// whether it did, plus the latest frame so the caller keeps it as its reference.
///
/// A reward or battle-result overlay (「獲得道具」, the raid sweep's `WIN` / 「點擊畫面關閉」) ends
/// the wait early with `false`: it never goes away by itself, so the caller closes it and waits
/// again instead of burning the whole timeout on it.
async fn wait_for_guild_page(
    driver: &dyn DeviceDriver,
    expected: GuildPage,
    first: RgbaFrame,
    cancel_rx: Option<&watch::Receiver<bool>>,
) -> Result<(bool, RgbaFrame)> {
    let t0 = Instant::now();
    let mut frame = first;
    loop {
        if guild_page(&frame.data, frame.width, frame.height) == Some(expected) {
            return Ok((true, frame));
        }
        if reward_overlay_shown(&frame.data, frame.width, frame.height) {
            return Ok((false, frame));
        }
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("等待公會頁面時收到急停信號");
        }
        if t0.elapsed().as_millis() as u64 >= MM_PAGE_WAIT_MS {
            return Ok((false, frame));
        }
        tokio::time::sleep(Duration::from_millis(MM_BUTTON_POLL_MS)).await;
        frame = capture_norm_frame(driver).await?;
    }
}

/// Waits (up to `wait_ms`) until `first`, or a newer capture, is classified as `expected`.
/// Returns whether it was, plus the latest frame so the caller keeps it as its reference.
async fn wait_for_screen_state(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    expected: MmScreenState,
    first: RgbaFrame,
    cancel_rx: Option<&watch::Receiver<bool>>,
    wait_ms: u64,
) -> Result<(bool, RgbaFrame)> {
    let t0 = Instant::now();
    let mut frame = first;
    loop {
        let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, profile);
        if diag.screen_state == expected {
            return Ok((true, frame));
        }
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("等待「{}」時收到急停信號", expected.as_zh_tw_label());
        }
        if t0.elapsed().as_millis() as u64 >= wait_ms {
            return Ok((false, frame));
        }
        tokio::time::sleep(Duration::from_millis(MM_BUTTON_POLL_MS)).await;
        frame = capture_norm_frame(driver).await?;
    }
}

/// Waits (up to `wait_ms`) until the lobby icon of `anchor_key` is found by its label on `first`
/// or a newer capture. During events the lobby's left column is rearranged, so a remembered slot
/// can hold a different icon (rc.63: the world-reward slot opened 佳節簽到).
async fn wait_for_lobby_icon(
    driver: &dyn DeviceDriver,
    anchor_key: &str,
    first: RgbaFrame,
    cancel_rx: Option<&watch::Receiver<bool>>,
    wait_ms: u64,
) -> Result<(Option<LogicalPoint>, RgbaFrame)> {
    let t0 = Instant::now();
    let mut frame = first;
    loop {
        if let Some(point) = locate_lobby_icon(&frame.data, frame.width, frame.height, anchor_key) {
            return Ok((Some(point), frame));
        }
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("尋找大廳入口 `{anchor_key}` 時收到急停信號");
        }
        if t0.elapsed().as_millis() as u64 >= wait_ms {
            return Ok((None, frame));
        }
        tokio::time::sleep(Duration::from_millis(MM_BUTTON_POLL_MS)).await;
        frame = capture_norm_frame(driver).await?;
    }
}

/// Saves the frame a page gate refused, logs the refusal with the screenshot path, and returns the
/// stage failure text. rc.63 lost its guild stage to a gate with neither a log line nor a frame.
fn report_gate_failure(
    debug_dir: &Path,
    ts: i64,
    stage_idx: usize,
    stage_title: &str,
    anchor_key: &str,
    frame: Option<&RgbaFrame>,
    reason: &str,
) -> String {
    let saved = frame.and_then(|frame| {
        let path = debug_dir.join(format!("mm_gate_{ts}_s{stage_idx}_{anchor_key}.png"));
        encode_rgba_to_png(frame, &path)
            .is_ok()
            .then(|| path.to_string_lossy().into_owned())
    });
    let evidence = saved
        .map(|path| format!("（證據截圖：{path}）"))
        .unwrap_or_default();
    log_warn(
        "mementomori",
        format!("階段「{stage_title}」頁面門禁未通過：{reason}{evidence}"),
    );
    format!("{reason}{evidence}")
}

/// Per-step verdict of the VIP daily-gift gated flow.
enum VipGate {
    /// Preconditions hold on the current frame; this step may tap.
    Proceed,
    /// The gift is already claimed / not claimable: stop the flow with no further tap.
    AlreadyClaimed(String),
    /// An unexpected page: abort the stage rather than tap a remembered coordinate.
    Abort(String),
}

/// Decides whether one step of `VipDailyGiftClaim` may tap, based on the settled frame the
/// previous step left behind. Navigation steps only need the expected page identity; the chest
/// step additionally requires the claimable badge. Missing frame → abort (never blind-tap).
fn vip_step_gate(
    anchor_key: &str,
    frame: Option<&RgbaFrame>,
    profile: &MmAnchorProfile,
) -> VipGate {
    let Some(frame) = frame else {
        // No verified frame (verify disabled path) — fall through and let the normal guards run.
        return VipGate::Proceed;
    };
    let diag = inspect_mm_frame_with_lobby_labels(&frame.data, frame.width, frame.height, profile);
    let badge = |key: &str| diag.active_red_dot_keys.iter().any(|k| k == key);
    match anchor_key {
        // Returning to the lobby: always safe (idempotent nav).
        "nav_lobby" => VipGate::Proceed,
        // Entry into the paid-pack page: require its red dot, else treat as already claimed.
        "lobby_packs_entry" => {
            if badge("lobby_packs_entry") {
                VipGate::Proceed
            } else {
                VipGate::AlreadyClaimed(
                    "精選組合入口無紅點，每日福利視為已領取／暫不可領，跳過".into(),
                )
            }
        }
        // The shop page must be reached and show the diamond tab's badge before tapping it.
        "packs_diamond_tab" => {
            if diag.screen_state != MmScreenState::PacksShop {
                VipGate::Abort(format!(
                    "VIP：預期精選組合頁，實際「{}」，中止以免誤點",
                    diag.screen_label_zh_tw
                ))
            } else if !badge("packs_diamond_tab") {
                VipGate::AlreadyClaimed("鑽石商店頁簽無紅點，視為已領取，跳過".into())
            } else {
                VipGate::Proceed
            }
        }
        // VIP entry (lazy-loaded): still on the shop page, entry badge present.
        "vip_daily_entry" => {
            if diag.screen_state != MmScreenState::PacksShop {
                VipGate::Abort(format!(
                    "VIP：等待VIP入口時頁面為「{}」，中止",
                    diag.screen_label_zh_tw
                ))
            } else if !badge("vip_daily_entry") {
                VipGate::AlreadyClaimed("VIP入口無紅點，視為已領取，跳過".into())
            } else {
                VipGate::Proceed
            }
        }
        // The chest itself: must be on the VIP privileges page AND show the claimable badge.
        "vip_daily_gift_chest" => {
            if diag.screen_state != MmScreenState::VipPrivileges {
                VipGate::Abort(format!(
                    "VIP：預期VIP特權頁，實際「{}」，不點寶箱",
                    diag.screen_label_zh_tw
                ))
            } else if !badge("vip_daily_gift_badge") {
                VipGate::AlreadyClaimed("寶箱無可領紅點，視為已領取，不點擊".into())
            } else if let Some(center) = profile.anchor_center("vip_daily_gift_chest") {
                // Last-line guard: even with a badge, never tap if the chest centre (or a jitter
                // away) lands on a VIP-page purchase control. The chest must sit clear of them.
                if point_in_vip_purchase_zone(center).is_some() {
                    VipGate::Abort("VIP：寶箱落點誤判為購買區，已中止".into())
                } else {
                    VipGate::Proceed
                }
            } else {
                VipGate::Abort("VIP：缺少寶箱錨點，已中止".into())
            }
        }
        // Dismiss the reward popup / close the VIP page / back to lobby: allowed on whatever
        // page the claim produced (popup or the still-open VIP page); no extra precondition.
        "reward_dismiss_tap" | "vip_daily_close" | "back_button" => VipGate::Proceed,
        _ => VipGate::Proceed,
    }
}

/// What a popup handler does next, decided from the frame that is on screen.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SigninAction {
    /// The gold 「領取」 is active and holds no price: claim it, then look again.
    Claim,
    /// Nothing is claimable on the selected day, but another day card is tagged 「可領取」: select
    /// that card (the point is on the card), then look again.
    SelectCard(LogicalPoint),
    /// The button carries a price (a diamond icon inside the claim rect): close without claiming.
    /// Kept apart from [`Self::Close`] so the zero-diamond guard still counts and logs the block.
    ClosePriced,
    /// Nothing left to claim: close the popup, then look again.
    Close,
}

/// Decides the next move on an event sign-in popup (e.g. 「佳節簽到獎勵」) by the priority
/// 「領取」 → 「可領取」 → X instead of a fixed script: claim while the button is gold and free,
/// otherwise select a day card tagged 「可領取」 (only when `select_card` allows it), otherwise
/// close. The 1000-diamond icon on that page is a reward and lies outside the claim rect, so a
/// diamond inside the rect means a paid button (補簽 style) and the popup is closed without
/// touching it — a selected card whose button turns out priced is closed the same way.
///
/// Measured on the two real frames of the rc.56 run: gold claim sat 0.582 / warm 0.669 / luma 151.7
/// → `Claim`; greyed claim 0.441 / 0.507 / 82.7 → `Close` (the greyed button clears the warm
/// threshold, only its luma is below the 85 floor, so the margin there is narrow).
fn event_signin_next_action(
    norm: &RgbaFrame,
    profile: &MmAnchorProfile,
    select_card: bool,
) -> SigninAction {
    let Some(claim_rect) = profile.anchors.get("event_signin_claim").copied() else {
        return SigninAction::Close;
    };
    let priced = detect_diamond_icon_in_rect(&norm.data, norm.width, norm.height, claim_rect);
    if priced.diamond_detected {
        return SigninAction::ClosePriced;
    }
    if is_login_bonus_claim_active(&norm.data, norm.width, norm.height, claim_rect) {
        return SigninAction::Claim;
    }
    if select_card {
        if let Some(card) = event_signin_claimable_card(&norm.data, norm.width, norm.height) {
            return SigninAction::SelectCard(card);
        }
    }
    SigninAction::Close
}

/// Applies [`event_signin_next_action`] once: taps what the priority rule picks and returns the
/// settled frame that follows (`None` when the anchor is missing or the tap was refused), plus the
/// action that was taken so the caller can count claims, card selections and price blocks.
#[allow(clippy::too_many_arguments)]
async fn step_event_signin_popup(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    cfg: &MmDailyConfig,
    cancel_rx: Option<&watch::Receiver<bool>>,
    norm: &RgbaFrame,
    select_card: bool,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<(Option<RgbaFrame>, SigninAction)> {
    if cancel_rx.is_some_and(|rx| *rx.borrow()) {
        return Ok((None, SigninAction::Close));
    }
    let action = event_signin_next_action(norm, profile, select_card);
    log_info(
        "mementomori",
        format!(
            "活動簽到：{}",
            match action {
                SigninAction::Claim => "「領取」有效且無價格，點擊「領取」".to_owned(),
                SigninAction::SelectCard(card) => format!(
                    "選中的日子已無可領取，選中標有「可領取」的日子 ({:.0},{:.0})",
                    card.x, card.y
                ),
                SigninAction::ClosePriced =>
                    "零花鑽護欄攔截：「領取」區檢出鑽石圖標，不點擊，改點右上角 X 關閉".to_owned(),
                SigninAction::Close => "已無可領取，點擊右上角 X 關閉".to_owned(),
            }
        ),
    );
    let (target, key, label, settle) = match action {
        SigninAction::Claim => (
            None,
            "event_signin_claim",
            "活動簽到・領取",
            cfg.step_delay_ms + 350,
        ),
        SigninAction::SelectCard(card) => (
            Some(card),
            "event_signin_card",
            "活動簽到・選中可領取的日子",
            cfg.step_delay_ms,
        ),
        SigninAction::ClosePriced | SigninAction::Close => {
            (None, "modal_close", "活動簽到・關閉", cfg.step_delay_ms)
        }
    };
    let tapped = match target {
        Some(point) => {
            tap_guarded_point(
                driver,
                profile,
                point,
                key,
                label,
                cfg.jitter_radius_px,
                settle,
                tap_seq,
                total_executed_taps,
            )
            .await?
        }
        None => {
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
            .await?
        }
    };
    Ok((tapped, action))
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
/// - On `EventSignInModal` (event sign-in popup such as 「佳節簽到獎勵」), applies the priority
///   「領取」 → 「可領取」 → X: presses the gold `event_signin_claim` while it is active and its
///   rect holds no diamond icon, selects a day card tagged 「可領取」 once the selected day is
///   claimed, and closes the popup with the top-right X (`modal_close`) when neither is left.
/// - On the 「獲得道具」 reward overlay, taps the blank area (`reward_dismiss_tap`) — the overlay
///   swallows every other tap, so cycling X / 取消 there would only burn rounds.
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
    let mut event_claim_attempts = 0usize;
    let mut event_card_selects = 0usize;
    // Consecutive settled checks that showed a navigable screen (see `MM_PREFLIGHT_CLEAN_STREAK`).
    let mut clean_streak = 0u32;

    for attempt in 0..MAX_PREFLIGHT_DISMISS_ATTEMPTS {
        if cur_diag.bottom_nav_visible && !cur_diag.modal_backdrop_dark {
            clean_streak += 1;
            if clean_streak >= MM_PREFLIGHT_CLEAN_STREAK {
                if attempt > 0 {
                    log_info(
                        "mementomori",
                        format!(
                            "前置彈窗清理完成（共 {attempt} 輪，連續 {clean_streak} 次檢查皆為可導航畫面），已進入「{}」",
                            cur_diag.screen_label_zh_tw
                        ),
                    );
                }
                return Ok((cur_norm, cur_diag));
            }
            // One clean frame is not proof: wait and look again before declaring victory.
            tokio::time::sleep(Duration::from_millis(MM_PREFLIGHT_RECHECK_MS)).await;
            cur_norm = capture_norm_frame(driver).await?;
            cur_diag = inspect_mm_frame(&cur_norm.data, cur_norm.width, cur_norm.height, profile);
            continue;
        }
        clean_streak = 0;

        // What this round actually saw: the rc.56 failure could not be replayed because the frame
        // between the claim and the next stage was never saved.
        let seen_path = debug_dir.join(format!("mm_preflight_{ts}_r{attempt}.png"));
        let _ = encode_rgba_to_png(&cur_norm, &seen_path);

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
        let tapped: Option<RgbaFrame> = match cur_diag.screen_state {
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
                    .await?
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
                        "前置清理：偵測到登入簽到彈窗且「領取」有效，點擊「領取」",
                    );
                    let claimed = tap_guarded_anchor(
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
                    match claimed {
                        Some(after) => {
                            // Dismiss a reward popup only when one is really there — never tap blind.
                            let after_diag =
                                inspect_mm_frame(&after.data, after.width, after.height, profile);
                            if !is_cancelled()
                                && after_diag.screen_state == MmScreenState::RewardOrNoticePopup
                            {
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
                                .await?
                            } else {
                                Some(after)
                            }
                        }
                        None => None,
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
                    .await?
                }
            }
            MmScreenState::EventSignInModal => {
                // Priority block 「領取」 → 「可領取」 → X. It is re-applied every round, so a popup
                // that comes back after a clean frame is handled instead of being trusted away.
                // Claims and card selections are bounded separately: a button that never greys
                // out, or a 「可領取」 tag that selecting does not consume, would otherwise be
                // pressed once per round for ten rounds.
                let exhausted = event_claim_attempts >= MAX_EVENT_SIGNIN_CLAIMS;
                let select_card = event_card_selects < MAX_EVENT_SIGNIN_CARD_SELECTS;
                if exhausted
                    && event_signin_next_action(&cur_norm, profile, false) == SigninAction::Claim
                {
                    log_warn(
                        "mementomori",
                        format!(
                            "活動簽到：「領取」已按 {MAX_EVENT_SIGNIN_CLAIMS} 次仍未置灰，改為關閉彈窗，不再重複領取"
                        ),
                    );
                }
                if exhausted {
                    // Close it instead of claiming again.
                    tap_guarded_anchor(
                        driver,
                        profile,
                        "modal_close",
                        "活動簽到・關閉（領取次數已達上限）",
                        cfg.jitter_radius_px,
                        cfg.step_delay_ms,
                        tap_seq,
                        total_executed_taps,
                    )
                    .await?
                } else {
                    let (frame, action) = step_event_signin_popup(
                        driver,
                        profile,
                        cfg,
                        cancel_rx,
                        &cur_norm,
                        select_card,
                        tap_seq,
                        total_executed_taps,
                    )
                    .await?;
                    match action {
                        SigninAction::ClosePriced => *diamond_guard_blocks += 1,
                        SigninAction::Claim if frame.is_some() => event_claim_attempts += 1,
                        SigninAction::SelectCard(_) if frame.is_some() => event_card_selects += 1,
                        _ => {}
                    }
                    frame
                }
            }
            MmScreenState::RewardOrNoticePopup
                if reward_overlay_shown(&cur_norm.data, cur_norm.width, cur_norm.height) =>
            {
                log_info(
                    "mementomori",
                    "前置清理：「獲得道具」遮罩層，點空白處關閉 (reward_dismiss_tap)",
                );
                tap_guarded_anchor(
                    driver,
                    profile,
                    "reward_dismiss_tap",
                    "關閉「獲得道具」遮罩",
                    cfg.jitter_radius_px,
                    settle,
                    tap_seq,
                    total_executed_taps,
                )
                .await?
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
                .await?
            }
            MmScreenState::GiftBoxModal => {
                // The gift box's top-right icon is the 「？」 help button (it opens the 指南 page),
                // so only the stone 「關閉」 at the bottom centre is a safe way out. The claim-all
                // button is owned by the gift-box stage; preflight never taps it.
                log_info(
                    "mementomori",
                    "前置清理：禮物箱彈窗（右上角是幫助按鈕），點底部「關閉」退出",
                );
                tap_guarded_anchor(
                    driver,
                    profile,
                    "dialog_close",
                    "禮物箱・關閉",
                    cfg.jitter_radius_px,
                    settle,
                    tap_seq,
                    total_executed_taps,
                )
                .await?
            }
            MmScreenState::MissionsModal => {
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
                .await?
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
                .await?
            }
        };

        // Judge what the tap really produced; capture a frame only when nothing was tapped.
        cur_norm = match tapped {
            Some(frame) => frame,
            None => capture_norm_frame(driver).await?,
        };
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

/// Brings the game back from wherever a failed stage left it, checking the screen after every tap
/// instead of tapping a fixed list. Each round looks at the settled frame and:
///
/// - a popup is open: close it with the key that belongs to that popup (the event sign-in popup
///   goes through its own priority block; the gift box only leaves through its bottom 「關閉」);
/// - no popup, but not the lobby: tap the bottom-bar home slot;
/// - a navigable screen: done.
///
/// It never taps a claim or a purchase button, so a popup it cannot close simply exhausts the
/// rounds and the caller stops the run rather than carrying the popup into the next stage.
#[allow(clippy::too_many_arguments)]
async fn return_to_lobby_verified(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    cfg: &MmDailyConfig,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut frame: RgbaFrame,
    debug_dir: &Path,
    ts: i64,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<(RgbaFrame, MmFrameDiagnostic)> {
    for round in 0..MM_RECOVERY_MAX_ROUNDS {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            break;
        }
        let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, profile);
        if diag.bottom_nav_visible && !diag.modal_backdrop_dark {
            if round > 0 {
                log_info(
                    "mementomori",
                    format!(
                        "復原完成（{round} 輪），已回到「{}」",
                        diag.screen_label_zh_tw
                    ),
                );
            }
            return Ok((frame, diag));
        }
        log_info(
            "mementomori",
            format!(
                "復原：目前畫面為「{}」（第 {}/{} 輪）",
                diag.screen_label_zh_tw,
                round + 1,
                MM_RECOVERY_MAX_ROUNDS
            ),
        );
        let next = match diag.screen_state {
            MmScreenState::EventSignInModal => {
                // Recovery only claims the selected day or closes: selecting further cards would
                // spend its few rounds. A popup that comes back is handled by the next stage's
                // start check, which runs the full 「領取」 → 「可領取」 → X block.
                step_event_signin_popup(
                    driver,
                    profile,
                    cfg,
                    cancel_rx,
                    &frame,
                    false,
                    tap_seq,
                    total_executed_taps,
                )
                .await?
                .0
            }
            state => {
                let (key, label) = if state == MmScreenState::GiftBoxModal {
                    ("dialog_close", "復原・關閉禮物箱")
                } else if reward_overlay_shown(&frame.data, frame.width, frame.height) {
                    ("reward_dismiss_tap", "復原・點空白處關閉「獲得道具」遮罩")
                } else if diag.modal_backdrop_dark {
                    ("modal_close", "復原・關閉彈窗")
                } else {
                    ("nav_lobby", "復原・返回主頁")
                };
                tap_guarded_anchor(
                    driver,
                    profile,
                    key,
                    label,
                    cfg.jitter_radius_px,
                    cfg.step_delay_ms,
                    tap_seq,
                    total_executed_taps,
                )
                .await?
            }
        };
        frame = match next {
            Some(after) => after,
            None => capture_norm_frame(driver).await?,
        };
        let _ = encode_rgba_to_png(
            &frame,
            &debug_dir.join(format!("mm_recover_{ts}_r{round}.png")),
        );
    }
    let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, profile);
    let _ = encode_rgba_to_png(
        &frame,
        &debug_dir.join(format!("mm_recover_stuck_{ts}.png")),
    );
    Ok((frame, diag))
}

/// Whole-frame changed-pixel ratio (per-channel tolerance 18) below which a tap is considered to
/// have had no visible effect. Page transitions measured on a real device change ~60% of the frame;
/// the lobby's idle animation alone stays far below this.
const MM_TAP_EFFECT_MIN_DIFF: f32 = 0.015;
/// Taps whose only legitimate effect is opening a dialog. The page behind them keeps animating:
/// rc.65's tap on the spent time-cave hourglass changed 3.4% of the frame (12-22: 1.3%), passed the
/// generic threshold, and the skip confirmation plus three dismissals were then sent at a page with
/// no dialog. The real skip dialog changed 94% and 80% of the frame (12-23 logs).
const MM_DIALOG_OPEN_MIN_DIFF: f32 = 0.08;

/// The changed-pixel ratio from which a tap on `anchor_key` counts as having had an effect.
fn tap_effect_min_diff(anchor_key: &str) -> f32 {
    if anchor_key == "cave_skip" {
        MM_DIALOG_OPEN_MIN_DIFF
    } else {
        MM_TAP_EFFECT_MIN_DIFF
    }
}
/// Consecutive failed stages after which a live run is aborted (`MM-02`). A single failed stage is
/// isolated: its remaining taps are skipped (they would be blind), the game is brought back to the
/// lobby, and the next stage runs.
const MM_MAX_FAILED_STAGES: u32 = 2;
/// Poll interval while waiting for a page to finish loading after a tap.
const MM_SETTLE_POLL_MS: u64 = if cfg!(test) { 20 } else { 300 };
/// Longest a single tap may wait for its page to load before the step is declared failed. The real
/// run (rc.49) met a tower page still blank after 21s while the others took 4-14s.
const MM_SETTLE_MAX_MS: u64 = if cfg!(test) { 3_000 } else { 45_000 };
/// A page that is no longer the `Loading` screen but keeps animating (Live2D lobby, clouds) never
/// reaches "two near-identical polls"; once it has been loaded this long it counts as settled.
const MM_ANIMATED_PAGE_SETTLE_MS: u64 = if cfg!(test) { 150 } else { 2_500 };
/// How long to wait for the arena battle's `跳過` button to appear after `戰鬥開始`.
const MM_BATTLE_SKIP_WAIT_MS: u64 = 90_000;
/// How long a button located by label is waited for before its step is skipped as "not on screen".
/// A page can look settled while its server-filled panel (the guild raid's `掃蕩`, a claim list) is
/// still empty; a button that is really absent (used up, not offered today) costs this much per step.
/// Unit tests wait a token amount so they do not sleep for seconds.
const MM_BUTTON_WAIT_MS: u64 = if cfg!(test) { 120 } else { 6_000 };
const MM_BUTTON_POLL_MS: u64 = if cfg!(test) { 20 } else { 1_000 };
/// How long a guild step waits for its page: a tap sent while the game still shows its blank
/// `Loading` page is swallowed (both live runs that lost the raid entry settled on it).
const MM_PAGE_WAIT_MS: u64 = if cfg!(test) { 120 } else { 12_000 };
/// How many reward / battle-result overlays a guild page wait closes before it gives up: one per
/// sweep result is expected, a second covers a 「獲得道具」 stacked on the result page.
const MM_GUILD_OVERLAY_RETRIES: usize = 2;
/// Evidence screenshots of "button not found" skips saved per run.
const MM_MAX_SKIP_EVIDENCE: usize = 8;
/// Whole-frame changed-pixel ratio between two consecutive polls below which the page is "stable".
const MM_SETTLE_STABLE_DIFF: f32 = 0.01;
/// A frame whose content band is at least this bright (median luma) and this flat is the game's
/// blank cream `Loading` page. Calibrated on live frames: loading page flat 0.87 / grad 0.32,
/// lobby 0.11-0.15, title screen 0.17; popups over a dark backdrop are excluded by the brightness.
/// Only one loading frame has been measured, so the threshold sits between it and the sparsest
/// real page seen; sparse cream sub-pages are untested.
const MM_LOADING_MIN_MEDIAN_LUMA: u8 = 225;
const MM_LOADING_MIN_FLAT_RATIO: f32 = 0.80;
/// A real `Loading` page is almost perfectly uniform (measured std 7.8–8.5 on real frames); a
/// rendered bright page such as the 指南 help sheet (median 252, flat 0.844 but std 52.7 — it has
/// text rows) must not be mistaken for one, or the settle wait stalls 45s on a finished page.
const MM_LOADING_MAX_STD: f32 = 15.0;
/// Failure-evidence screenshot pairs saved per run (before/after PNG of the step that failed).
const MM_MAX_EVIDENCE_FAILURES: usize = 6;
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

/// `(median luma, share of content-band pixels within ±12 of that median, luma std)` of a
/// normalized frame. The band is rows 130..930 of the 1080p frame (between the title bar and the
/// bottom nav).
fn frame_flatness(frame: &RgbaFrame) -> (u8, f32, f32) {
    let (w, h) = (frame.width as usize, frame.height as usize);
    if w == 0 || h < 931 || frame.data.len() < w * h * 4 {
        return (0, 0.0, 0.0);
    }
    let (y0, y1) = (130 * h / 1080, 930 * h / 1080);
    let mut hist = [0u32; 256];
    let mut total = 0u32;
    for y in (y0..y1).step_by(2) {
        let row = y * w * 4;
        for x in (0..w).step_by(4) {
            let i = row + x * 4;
            let luma = (299 * u32::from(frame.data[i])
                + 587 * u32::from(frame.data[i + 1])
                + 114 * u32::from(frame.data[i + 2]))
                / 1000;
            hist[luma.min(255) as usize] += 1;
            total += 1;
        }
    }
    if total == 0 {
        return (0, 0.0, 0.0);
    }
    let (mut acc, mut median) = (0u32, 0usize);
    for (v, n) in hist.iter().enumerate() {
        acc += n;
        if acc * 2 >= total {
            median = v;
            break;
        }
    }
    let lo = median.saturating_sub(12);
    let hi = (median + 12).min(255);
    let flat: u32 = hist[lo..=hi].iter().sum();
    // Std over the same sampled band (two-pass on the histogram, no second frame scan).
    let mut var_sum = 0u64;
    for (v, n) in hist.iter().enumerate() {
        let d = v as i64 - median as i64;
        var_sum += (*n as u64) * (d * d) as u64;
    }
    let std = (var_sum as f64 / total as f64).sqrt() as f32;
    (median as u8, flat as f32 / total as f32, std)
}

/// `true` while the game shows its blank cream `Loading` page (or a black frame between scenes):
/// a tap's target page has not rendered yet, so the frame must not be judged or tapped on.
fn frame_looks_loading(frame: &RgbaFrame) -> bool {
    if frame_is_blank(frame) {
        return true;
    }
    let (median, flat, std) = frame_flatness(frame);
    median >= MM_LOADING_MIN_MEDIAN_LUMA
        && flat >= MM_LOADING_MIN_FLAT_RATIO
        && std <= MM_LOADING_MAX_STD
}

/// Pause between looks while the game logs back in, and the longest a re-login may take.
const MM_RELOGIN_POLL_MS: u64 = if cfg!(test) { 20 } else { 4_000 };
const MM_RELOGIN_MAX_MS: u64 = if cfg!(test) { 3_000 } else { 240_000 };

/// Why the game session is no longer usable. Seen live (2026-12-22): a tap that talks to the
/// server sometimes gets `系統錯誤 — 請檢查網路連線。系統錯誤代碼：3`; closing it sends the game
/// to its title screen, and one tap on `TAP TO START` logs back in. Repeating the failed
/// operation then works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionLoss {
    /// The `系統錯誤` dialog (connection lost).
    ErrorDialog,
    /// The title screen (after the dialog was closed, or after a restart).
    TitleScreen,
}

/// Mean and standard deviation of the luma over a (2-pixel sampled) rectangle of `frame`.
fn region_luma(frame: &RgbaFrame, x: u32, y: u32, w: u32, h: u32) -> (f32, f32) {
    let (mut sum, mut sum2, mut n) = (0f64, 0f64, 0f64);
    let mut yy = y;
    while yy < (y + h).min(frame.height) {
        let mut xx = x;
        while xx < (x + w).min(frame.width) {
            let i = ((yy * frame.width + xx) * 4) as usize;
            let l = 0.299 * f64::from(frame.data[i])
                + 0.587 * f64::from(frame.data[i + 1])
                + 0.114 * f64::from(frame.data[i + 2]);
            sum += l;
            sum2 += l * l;
            n += 1.0;
            xx += 2;
        }
        yy += 2;
    }
    if n == 0.0 {
        return (0.0, 0.0);
    }
    let mean = sum / n;
    let var = (sum2 / n - mean * mean).max(0.0);
    (mean as f32, var.sqrt() as f32)
}

/// Share of a normalized frame that is purple/magenta-tinted (the title screen art).
fn purple_fraction(frame: &RgbaFrame) -> f32 {
    let (mut purple, mut total) = (0u32, 0u32);
    for y in (0..frame.height).step_by(4) {
        for x in (0..frame.width).step_by(4) {
            let i = ((y * frame.width + x) * 4) as usize;
            let (r, g, b) = (
                i32::from(frame.data[i]),
                i32::from(frame.data[i + 1]),
                i32::from(frame.data[i + 2]),
            );
            if b > g + 12 && r > g + 8 && r.max(g).max(b) > 60 {
                purple += 1;
            }
            total += 1;
        }
    }
    if total == 0 {
        0.0
    } else {
        purple as f32 / total as f32
    }
}

/// Recognises the connection-lost dialog and the title screen on a normalized 1080p frame.
///
/// Measured on real frames (201 other screenshots, none matched):
/// - dialog: an ivory card whose two flanks beside the single centred 關閉 button are perfectly
///   flat (mean 253-254, std 1; every two-button dialog has std >= 28 there) and whose title and
///   button regions carry text/texture;
/// - title: purple art over 15% of the frame and no dark nav bar at the bottom (title 0.186-0.188,
///   lobby wallpapers at most 0.113; bottom strip luma 140 vs 59 with the nav bar).
fn detect_session_loss(frame: &RgbaFrame) -> Option<SessionLoss> {
    if frame.width != 1920 || frame.height != 1080 || frame.data.len() < 1920 * 1080 * 4 {
        return None;
    }
    let (left_mean, left_std) = region_luma(frame, 690, 640, 120, 56);
    let (right_mean, right_std) = region_luma(frame, 1110, 640, 120, 56);
    if left_mean > 245.0 && right_mean > 245.0 && left_std < 4.0 && right_std < 4.0 {
        let (card_mean, _) = region_luma(frame, 500, 330, 920, 420);
        let (_, button_std) = region_luma(frame, 850, 640, 220, 56);
        let (_, title_std) = region_luma(frame, 760, 350, 400, 60);
        if card_mean > 235.0 && button_std > 25.0 && title_std > 20.0 {
            return Some(SessionLoss::ErrorDialog);
        }
    }
    let (bottom_mean, _) = region_luma(frame, 0, 1000, 1920, 80);
    if bottom_mean > 90.0 && purple_fraction(frame) > 0.15 {
        return Some(SessionLoss::TitleScreen);
    }
    None
}

/// Gets the game back after a connection loss: closes the error dialog, taps `TAP TO START` on the
/// title screen and waits (bounded) until a normal, loaded game frame is on screen. Returns that
/// frame; errors when the game does not come back in time or the run is cancelled.
#[allow(clippy::too_many_arguments)]
async fn recover_lost_session(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    first: SessionLoss,
    cfg: &MmDailyConfig,
    cancel_rx: Option<&watch::Receiver<bool>>,
    tap_seq: &mut usize,
    total_executed_taps: &mut usize,
) -> Result<RgbaFrame> {
    let t0 = Instant::now();
    let mut pending = Some(first);
    loop {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("收到急停信號，已中止重新登入");
        }
        if t0.elapsed() > Duration::from_millis(MM_RELOGIN_MAX_MS) {
            anyhow::bail!(
                "連線中斷後 {} 秒內沒有回到遊戲畫面（系統錯誤視窗/標題畫面），已中止收菜；請手動重新登入遊戲後再試",
                MM_RELOGIN_MAX_MS / 1000
            );
        }
        if let Some(loss) = pending.take() {
            let (key, label) = match loss {
                SessionLoss::ErrorDialog => ("system_error_close", "關閉「系統錯誤」連線中斷視窗"),
                SessionLoss::TitleScreen => {
                    ("title_tap_start", "標題畫面點「TAP TO START」重新登入")
                }
            };
            log_warn("mementomori", format!("連線中斷：{label}"));
            tap_guarded_anchor(
                driver,
                profile,
                key,
                label,
                cfg.jitter_radius_px,
                cfg.step_delay_ms,
                tap_seq,
                total_executed_taps,
            )
            .await?;
        }
        tokio::time::sleep(Duration::from_millis(MM_RELOGIN_POLL_MS)).await;
        let frame = capture_norm_frame(driver).await?;
        match detect_session_loss(&frame) {
            Some(loss) => pending = Some(loss),
            None if frame_looks_loading(&frame) => {}
            None => return Ok(frame),
        }
    }
}

async fn capture_norm_frame(driver: &dyn DeviceDriver) -> Result<RgbaFrame> {
    let raw = driver.capture_rgba_frame().await?;
    let cal = ViewportCalibrator::calibrate_frame(&raw)?;
    ViewportCalibrator::normalize_frame_to_1080p(&raw, &cal.transform).map_err(anyhow::Error::from)
}

/// Polls the screen until it is neither loading nor still changing, or `max_ms` elapsed.
/// Returns `(frame, settled, waited_ms)`; `settled == false` means the wait timed out.
///
/// Replaces fixed post-tap sleeps (`MM-02`): MementoMori's sub-pages take seconds to load behind a
/// blank `Loading` screen, and a tap sequence planned for the loaded page lands on nothing.
async fn wait_for_settled_frame(
    driver: &dyn DeviceDriver,
    cancel_rx: Option<&watch::Receiver<bool>>,
    poll_ms: u64,
    max_ms: u64,
) -> Result<(RgbaFrame, bool, u64)> {
    let t0 = Instant::now();
    let mut last: Option<RgbaFrame> = None;
    let mut loaded_since: Option<Instant> = None;
    loop {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("等待頁面載入時收到急停信號");
        }
        let frame = capture_norm_frame(driver).await?;
        let loading = frame_looks_loading(&frame);
        if loading {
            loaded_since = None;
        } else if loaded_since.is_none() {
            loaded_since = Some(Instant::now());
        }
        let stable = last
            .as_ref()
            .is_some_and(|prev| frame_change_ratio(prev, &frame) < MM_SETTLE_STABLE_DIFF);
        let animated_but_loaded = loaded_since
            .is_some_and(|t| t.elapsed().as_millis() as u64 >= MM_ANIMATED_PAGE_SETTLE_MS);
        let waited = t0.elapsed().as_millis() as u64;
        if !loading && (stable || animated_but_loaded) {
            return Ok((frame, true, waited));
        }
        if waited >= max_ms {
            // Out of time: only a page that is still the blank `Loading` screen counts as unsettled.
            return Ok((frame, !loading, waited));
        }
        last = Some(frame);
        tokio::time::sleep(Duration::from_millis(poll_ms)).await;
    }
}

/// Anchors whose button is located by its label (`mm_templates`) instead of trusting the estimated
/// rect: `(template key, search padding x, search padding y)`. A button that is not found is not
/// on screen (used up, greyed, wrong page) and its step is skipped rather than tapped blind.
fn button_template_for(anchor_key: &str) -> Option<(&'static str, f32, f32)> {
    Some(match anchor_key {
        "gift_claim_all" => ("claim_all", 150.0, 80.0),
        "fountain_claim_all" => ("claim_fountain", 150.0, 80.0),
        "friends_send_receive_all" => ("claim_gift_all", 150.0, 80.0),
        // Rows move up as they are claimed, so look further down the list than the first row.
        "missions_claim_all" => ("claim_row", 150.0, 260.0),
        "guild_raid_sweep" | "guild_raid_sweep_confirm" | "tower_sweep" => ("sweep", 170.0, 80.0),
        // The main-line stage popup shows the same stone `掃蕩`: gating it by label means a popup
        // that never opened skips the step instead of tapping a map node (which starts a battle).
        "stage_sweep" => ("sweep", 170.0, 80.0),
        "adventure_fast_battle_execute" => ("fast_battle", 150.0, 80.0),
        "arena_challenge_open" => ("arena_challenge", 100.0, 90.0),
        "arena_battle_start" => ("start_battle", 150.0, 80.0),
        "dialog_cancel" => ("cancel", 120.0, 80.0),
        "dialog_close" => ("close", 120.0, 80.0),
        _ => return None,
    })
}

/// Taps after which the screen is a running battle: it animates forever and loads for seconds, so
/// there is nothing to "settle" on. The next step waits for the `跳過` button instead.
fn is_blind_tap(anchor_key: &str) -> bool {
    anchor_key == "arena_battle_start"
}

/// Anchors whose button is bright gold while a free claim is available and dim brown once it is
/// spent. Their greyed state still matches the label template, so the strict
/// [`is_gold_button_active`] probe — not the stone-button-friendly no-probe policy — applies:
/// dim means the stage has nothing to claim (COMPLETED_EMPTY), never a failed tap.
/// Stone buttons (friends 全部領取/贈送, the 掃蕩 buttons) are *not* listed: they stay probe-free.
/// Only anchors whose active and greyed colours were measured on real frames belong here (the
/// gift box so far); the event sign-in popup has its own preflight branch.
fn gold_claim_anchors() -> &'static [&'static str] {
    &[
        "gift_claim_all",
        "idle_reward_claim",
        "login_bonus_claim",
        "event_signin_claim",
        "world_reward_claim",
        "missions_claim_row",
    ]
}

/// Buttons that move around (a list of tiers/rows where only some rows are claimable) and are
/// found by scanning a search rect for a bright-gold button instead of by a fixed anchor or a
/// label template: `(search rect, button width, button height)`.
fn gold_scan_for(anchor_key: &str) -> Option<(LogicalRect, f32, f32)> {
    match anchor_key {
        // 世界獎勵: the gold 領取 sits in the right column of the tier list; claimed (「已領取」)
        // and not-yet-reached tiers are dim, so a gold window is always a claimable tier.
        "world_reward_claim" => Some((LogicalRect::new(1330.0, 240.0, 260.0, 700.0), 200.0, 64.0)),
        // 任務: every row has its own gold 領取 at the right edge of the list (rows without
        // progress show a stone 前往, finished rows a dim 已領取); the first claimable row sits
        // at the top because claimed rows sink to the bottom.
        "missions_claim_row" => Some((LogicalRect::new(1480.0, 330.0, 300.0, 640.0), 200.0, 64.0)),
        _ => None,
    }
}

/// Confirmation buttons of a dialog that the step before them is supposed to have opened. They
/// are blind fixed anchors: pressed while their dialog is absent they land on the page behind it
/// (the `掃蕩` confirm anchor sits mid-screen, over the adventure map when its popup is absent),
/// so they are only pressed when the previous step really changed the screen.
fn needs_previous_effect(anchor_key: &str) -> bool {
    matches!(
        anchor_key,
        "stage_sweep_confirm"
            | "cave_skip_confirm"
            | "fountain_auto_dispatch"
            | "tower_sweep_confirm"
            | "guild_raid_sweep_confirm"
    )
}

/// Finds the bright-gold button inside `search`: slides a `w`x`h` window over it and returns the
/// rect centred on the topmost cluster of windows that pass [`is_gold_button_active`] (the cluster
/// average is the button's centre however the windows straddled its edges). `None` when no part of
/// the rect holds a gold button.
fn locate_gold_button(
    frame: &RgbaFrame,
    search: LogicalRect,
    w: f32,
    h: f32,
) -> Option<LogicalRect> {
    let mut hits: Vec<(f32, f32)> = Vec::new();
    let mut y = search.y;
    while y + h <= search.y + search.height {
        let mut x = search.x;
        while x + w <= search.x + search.width {
            let rect = LogicalRect::new(x, y, w, h);
            // The window must be gold *and* so must its core (the middle 60%): a window that only
            // straddles a dim button and a bright row background averages into gold-looking
            // colours, but the core of such a window is still the dim button.
            let core = LogicalRect::new(x + w * 0.2, y + h * 0.2, w * 0.6, h * 0.6);
            if is_gold_button_active(&frame.data, frame.width, frame.height, rect)
                && is_gold_button_active(&frame.data, frame.width, frame.height, core)
            {
                hits.push((x + w / 2.0, y + h / 2.0));
            }
            x += 30.0;
        }
        y += 8.0;
    }
    let &(x0, y0) = hits.first()?;
    let cluster: Vec<&(f32, f32)> = hits
        .iter()
        .filter(|(x, y)| (y - y0).abs() < h && (x - x0).abs() < w)
        .collect();
    let n = cluster.len() as f32;
    let cx = cluster.iter().map(|(x, _)| x).sum::<f32>() / n;
    let cy = cluster.iter().map(|(_, y)| y).sum::<f32>() / n;
    Some(LogicalRect::new(cx - w / 2.0, cy - h / 2.0, w, h))
}

/// Where a live step should tap, judged on the latest settled frame.
enum LiveTarget {
    /// Tap here; `button` is the matched label rect when the button was located by template.
    Tap {
        point: LogicalPoint,
        button: Option<LogicalRect>,
    },
    /// The button is not on screen.
    Skip,
}

fn resolve_button(
    action: &MmTapAction,
    profile: &MmAnchorProfile,
    frame: &RgbaFrame,
) -> LiveTarget {
    if let Some((search, w, h)) = gold_scan_for(&action.anchor_key) {
        return match locate_gold_button(frame, search, w, h) {
            Some(button) => LiveTarget::Tap {
                point: LogicalPoint::new(
                    button.x + button.width / 2.0,
                    button.y + button.height / 2.0,
                ),
                button: Some(button),
            },
            None => LiveTarget::Skip,
        };
    }
    let Some((key, pad_x, pad_y)) = button_template_for(&action.anchor_key) else {
        return LiveTarget::Tap {
            point: action.target,
            button: None,
        };
    };
    let rect = profile
        .anchors
        .get(&action.anchor_key)
        .copied()
        .unwrap_or_else(|| {
            LogicalRect::new(action.target.x - 60.0, action.target.y - 30.0, 120.0, 60.0)
        });
    match locate_template(frame, key, search_window(rect, pad_x, pad_y)) {
        // The label also matches a greyed (spent / never challenged) raid sweep button.
        Some(m)
            if action.anchor_key == "guild_raid_sweep"
                && !raid_sweep_button_lit(&frame.data, frame.width, frame.height, m.center) =>
        {
            LiveTarget::Skip
        }
        Some(m) => {
            let (tw, th) = mm_template(key)
                .map(|t| t.template.size())
                .unwrap_or((120, 56));
            LiveTarget::Tap {
                point: m.center,
                button: Some(LogicalRect::new(
                    m.center.x - tw as f32 / 2.0,
                    m.center.y - th as f32 / 2.0,
                    tw as f32,
                    th as f32,
                )),
            }
        }
        None => LiveTarget::Skip,
    }
}

/// [`resolve_button`] that keeps looking for up to `max_wait_ms` when the button is not found on
/// `first`. Returns the target plus the newest frame when one was captured while waiting (the
/// caller must adopt it as its reference frame). `max_wait_ms == 0` (or a button that needs no
/// template) never captures.
async fn resolve_button_waiting(
    driver: &dyn DeviceDriver,
    action: &MmTapAction,
    profile: &MmAnchorProfile,
    first: &RgbaFrame,
    cancel_rx: Option<&watch::Receiver<bool>>,
    max_wait_ms: u64,
) -> Result<(LiveTarget, Option<RgbaFrame>)> {
    let target = resolve_button(action, profile, first);
    if max_wait_ms == 0 || !matches!(target, LiveTarget::Skip) {
        return Ok((target, None));
    }
    let t0 = Instant::now();
    let mut newest: Option<RgbaFrame> = None;
    loop {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("等待按鈕出現時收到急停信號");
        }
        if t0.elapsed().as_millis() as u64 >= max_wait_ms {
            return Ok((LiveTarget::Skip, newest));
        }
        tokio::time::sleep(Duration::from_millis(MM_BUTTON_POLL_MS)).await;
        let frame = capture_norm_frame(driver).await?;
        let target = resolve_button(action, profile, &frame);
        if !matches!(target, LiveTarget::Skip) {
            return Ok((target, Some(frame)));
        }
        newest = Some(frame);
    }
}

/// Waits (up to `max_ms`) for the battle `跳過` button and returns its centre plus the frame it
/// was seen on. `None` when it never appeared.
async fn wait_for_battle_skip(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    cancel_rx: Option<&watch::Receiver<bool>>,
    max_ms: u64,
) -> Result<Option<(LogicalPoint, RgbaFrame)>> {
    let rect = profile
        .anchors
        .get("arena_battle_skip")
        .copied()
        .unwrap_or_else(|| LogicalRect::new(1570.0, 955.0, 156.0, 92.0));
    let window = search_window(rect, 140.0, 90.0);
    let t0 = Instant::now();
    loop {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            anyhow::bail!("等待戰鬥畫面時收到急停信號");
        }
        let frame = capture_norm_frame(driver).await?;
        if let Some(m) = locate_template(&frame, "battle_skip", window) {
            return Ok(Some((m.center, frame)));
        }
        if t0.elapsed().as_millis() as u64 >= max_ms {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(1_000)).await;
    }
}

/// Presses `取消` on a gem-cost confirmation (`需要 N`, N != 0) and returns the settled frame and
/// the number of taps sent. Never presses `確定`.
async fn cancel_gem_dialog(
    driver: &dyn DeviceDriver,
    profile: &MmAnchorProfile,
    frame: &RgbaFrame,
    tap_seq: &mut usize,
    cancel_rx: Option<&watch::Receiver<bool>>,
) -> Result<(RgbaFrame, usize)> {
    let target = locate_template(
        frame,
        "cancel",
        LogicalRect::new(300.0, 300.0, 1320.0, 640.0),
    )
    .map(|m| m.center)
    .or_else(|| profile.anchor_center("dialog_cancel"));
    let mut taps = 0usize;
    if let Some(point) = target {
        *tap_seq += 1;
        let p = bounded_human_jitter(point, *tap_seq, 4.0);
        if profile.point_in_forbidden_zone(p).is_none() {
            driver.tap(p, Duration::from_millis(75)).await?;
            taps = 1;
        }
    }
    let (after, _, _) =
        wait_for_settled_frame(driver, cancel_rx, MM_SETTLE_POLL_MS, MM_SETTLE_MAX_MS).await?;
    Ok((after, taps))
}

enum TapVerdict {
    /// The screen changed after the tap and settled.
    Effect,
    /// Nothing changed, which is fine for this kind of tap (closing a popup that is not open).
    TolerableNoChange,
    /// The tap did not do what it should; the string says why.
    Failed(String),
}

/// Taps `point`, waits for the page to load and settle, and judges the result against `before`.
/// A non-tolerant tap that changed nothing is repeated once (swallowed taps happen on virtual
/// displays), except buttons guarded against spending diamonds. Returns the verdict, the settled
/// frame and the number of physical taps sent.
async fn tap_and_verify(
    driver: &dyn DeviceDriver,
    action: &MmTapAction,
    point: LogicalPoint,
    before: &RgbaFrame,
    cancel_rx: Option<&watch::Receiver<bool>>,
    poll_ms: u64,
    max_ms: u64,
) -> Result<(TapVerdict, RgbaFrame, usize)> {
    let max_attempts = if action.tolerate_no_change || action.diamond_guard_roi_key.is_some() {
        1
    } else {
        2
    };
    let mut taps = 0usize;
    let mut last_after: Option<RgbaFrame> = None;
    loop {
        driver.tap(point, Duration::from_millis(75)).await?;
        taps += 1;
        tokio::time::sleep(Duration::from_millis(action.settle_ms)).await;
        let (after, settled, waited_ms) =
            wait_for_settled_frame(driver, cancel_rx, poll_ms, max_ms)
                .await
                .with_context(|| {
                    format!(
                        "點擊「{}」後無法重新截圖，遊戲所在的虛擬螢幕可能已變更；已安全中止",
                        action.label_zh_tw
                    )
                })?;
        if !settled {
            if frame_is_blank(&after) {
                anyhow::bail!(
                    "點擊「{}」後畫面持續黑屏（{waited_ms}ms），遊戲所在的虛擬螢幕可能已變更；已安全中止",
                    action.label_zh_tw
                );
            }
            return Ok((
                TapVerdict::Failed(format!(
                    "頁面在 {waited_ms}ms 內未載入完成（仍是加載中畫面）"
                )),
                after,
                taps,
            ));
        }
        if waited_ms >= 2_500 {
            log_info(
                "mementomori",
                format!(
                    "點擊「{}」後等待 {waited_ms}ms 頁面才載入穩定",
                    action.label_zh_tw
                ),
            );
        }
        let reference = last_after.as_ref().unwrap_or(before);
        let change = frame_change_ratio(reference, &after);
        log_debug(
            "mementomori",
            format!(
                "點擊「{}」：等待 {waited_ms}ms，變化比例={change:.4}",
                action.label_zh_tw
            ),
        );
        if change >= tap_effect_min_diff(&action.anchor_key) {
            return Ok((TapVerdict::Effect, after, taps));
        }
        if action.tolerate_no_change {
            return Ok((TapVerdict::TolerableNoChange, after, taps));
        }
        if taps < max_attempts {
            log_warn(
                "mementomori",
                format!(
                    "點擊「{}」後畫面無變化 (變化比例={change:.4})，重試一次",
                    action.label_zh_tw
                ),
            );
            last_after = Some(after);
            continue;
        }
        return Ok((
            TapVerdict::Failed(format!(
                "點擊 {taps} 次後畫面仍無變化 (變化比例={change:.4})"
            )),
            after,
            taps,
        ));
    }
}

/// Saves the frames around a failed step so the next iteration can see what the screen really was.
fn save_failure_evidence(
    debug_dir: &Path,
    ts: i64,
    stage_idx: usize,
    before: &RgbaFrame,
    after: &RgbaFrame,
) -> Vec<String> {
    let mut saved = Vec::new();
    for (tag, frame) in [("before", before), ("after", after)] {
        let path = debug_dir.join(format!("mm_fail_{ts}_s{stage_idx}_{tag}.png"));
        if encode_rgba_to_png(frame, &path).is_ok() {
            saved.push(path.to_string_lossy().into_owned());
        }
    }
    saved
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
    let mut diag =
        inspect_mm_frame_with_lobby_labels(&norm.data, norm.width, norm.height, &profile);
    diag.retain_current_screen(&profile);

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
/// every tap is followed by a wait until the page has finished loading and settled
/// (`wait_for_settled_frame`), after which the result is judged against the frame before the tap:
/// a tap that should change the screen but did not is repeated once, and if it still does nothing
/// (or the page never finishes loading) the *stage* is marked `FAILED_NO_EFFECT`, evidence frames
/// are saved, the game is steered back to the lobby and the next stage runs. Two failed stages in
/// a row, a persistent black screen, or a capture failure abort the run. Without verification a
/// stale virtual display (the game's display id changes whenever it is restarted) or swallowed taps
/// turned the whole 70-tap plan into silent no-ops that were still reported as completed (`MM-01`),
/// and fixed delays tapped blind on pages that were still loading (`MM-02`).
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
    let initial_diag = inspect_mm_frame_with_lobby_labels(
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
    let mut failed_stage_streak = 0u32;
    let mut evidence_failures = 0usize;
    let mut skip_evidence = 0usize;

    let debug_dir = data_root.join("mm_debug");
    let _ = std::fs::create_dir_all(&debug_dir);
    let ts = now_epoch_ms();
    let before_overlay_path = {
        let p = debug_dir.join(format!("mm_harvest_before_{ts}.png"));
        let mut shown = initial_diag.clone();
        shown.retain_current_screen(&profile);
        if render_mm_overlay_png(&initial_norm, &shown.overlays, &p).is_ok() {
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

    // The game may be sitting on its title screen or an error dialog when the run starts.
    let (initial_norm, initial_diag) = if verify_tap_effect && !cfg.dry_run {
        match detect_session_loss(&initial_norm) {
            Some(loss) => {
                log_warn(
                    "mementomori",
                    "收菜開始時遊戲不在遊戲內畫面（系統錯誤視窗/標題畫面），先重新登入",
                );
                let frame = recover_lost_session(
                    driver,
                    &profile,
                    loss,
                    &cfg,
                    cancel_rx,
                    &mut tap_seq,
                    &mut total_executed_taps,
                )
                .await?;
                let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, &profile);
                (frame, diag)
            }
            None => (initial_norm, initial_diag),
        }
    } else {
        (initial_norm, initial_diag)
    };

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
    // The pre-flight modal clearing (live mode) already changed the screen; the stage loop below
    // re-captures a settled frame before every stage's first tap, so the reference frame is not
    // carried over from here.

    // A stage cut short by a lost connection is put back at the front once, after the game is
    // logged in again.
    let mut queue: std::collections::VecDeque<(
        usize,
        &mm_daily_routine::MmHarvestStagePlan,
        bool,
    )> = planned_stages
        .iter()
        .enumerate()
        .map(|(i, st)| (i, st, false))
        .collect();
    while let Some((idx, stage, is_retry)) = queue.pop_front() {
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
                notices: Vec::new(),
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

        // A lobby icon the events move is read where its label is (`None` when today's lobby does
        // not show it), not at its profile slot.
        let red_dot_seen = stage.red_dot_anchor_key.as_deref().and_then(|key| {
            anchor_rect_on_frame(
                &working_norm.data,
                working_norm.width,
                working_norm.height,
                &profile,
                key,
            )
            .map(|rect| {
                detect_red_dot_in_rect(
                    &working_norm.data,
                    working_norm.width,
                    working_norm.height,
                    rect,
                )
                .present
            })
        });

        if !is_retry {
            total_planned_taps += stage.actions.len();
        }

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
                notices: Vec::new(),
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
                notices: Vec::new(),
            });
            continue;
        }

        // VIP is a gated mini-flow: a missing entry badge is a normal skip; after entry each
        // prerequisite is checked on the settled frame before the next tap.
        if stage.task_id == MmDailyTaskId::VipDailyGiftClaim {
            let entry = inspect_mm_frame_with_lobby_labels(
                &working_norm.data,
                working_norm.width,
                working_norm.height,
                &profile,
            );
            if !entry
                .active_red_dot_keys
                .iter()
                .any(|key| key == "lobby_packs_entry")
            {
                completed_stages += 1;
                stage_outcomes.push(MmStageOutcomeDto {
                    task_id: stage.task_id.as_str().to_owned(),
                    title_zh_tw: stage.title_zh_tw.clone(),
                    status: "COMPLETED_EMPTY".into(),
                    planned_taps: stage.actions.len(),
                    executed_taps: 0,
                    skipped_disabled_taps: 0,
                    blocked_diamond_guard_taps: 0,
                    red_dot_seen: Some(false),
                    detail: "精選組合入口無紅點，每日福利視為已領取／暫不可領，零點擊跳過".into(),
                    notices: Vec::new(),
                });
                continue;
            }
        }

        // Live guarded execution
        // VIP flow: set once a step reports "already claimed". Subsequent navigation/chest taps are
        // skipped, but the two safe closing steps (close VIP page, back to lobby) still run so the
        // game returns to the lobby instead of being stranded on the VIP privileges page.
        let mut vip_close_out = false;
        // Guild raid: set once the current boss has no lit `掃蕩` left (or there is no second
        // boss), so its remaining sweep/confirm/dismiss steps are skipped.
        let mut guild_boss_exhausted = false;
        // Which raid boss is on screen and whether it has been swept, so a boss that cannot be
        // swept at all is reported (a spent one is not).
        let mut guild_boss_no = 1u32;
        let mut guild_boss_swept = false;
        let mut stage_notices: Vec<MmStageNoticeDto> = Vec::new();
        // Reference frame for the tap-effect check. Without `verify_tap_effect` (the plain
        // driver-injection entry) nothing is verified, exactly as before: the variable stays empty
        // and every `if tap_ref_norm.is_some()` branch below is skipped.
        let mut tap_ref_norm: Option<RgbaFrame>;
        // A startup popup can also appear between stages (rc.56: the event sign-in popup came back
        // over the adventure page and swallowed the next two stages). The frame the previous stage
        // left behind may be stale, so capture a settled one and judge it before the first tap.
        {
            let (current, _, _) =
                wait_for_settled_frame(driver, cancel_rx, MM_SETTLE_POLL_MS, MM_SETTLE_MAX_MS)
                    .await?;
            let diag = inspect_mm_frame(&current.data, current.width, current.height, &profile);
            let frame = if diag.modal_backdrop_dark || !diag.bottom_nav_visible {
                log_warn(
                    "mementomori",
                    format!(
                        "階段「{}」開始前畫面為「{}」（底欄被遮擋），先清理彈窗",
                        stage.title_zh_tw, diag.screen_label_zh_tw
                    ),
                );
                clear_blocking_modals_before_hub(
                    driver,
                    &profile,
                    &cfg,
                    &debug_dir,
                    ts,
                    cancel_rx,
                    current,
                    diag,
                    &mut tap_seq,
                    &mut total_executed_taps,
                    &mut diamond_guard_blocks,
                    &mut on_progress,
                )
                .await?
                .0
            } else {
                current
            };
            tap_ref_norm = if verify_tap_effect { Some(frame) } else { None };
        }

        let mut stage_executed = 0usize;
        let mut stage_skipped_disabled = 0usize;
        let mut stage_blocked_diamond = 0usize;
        let mut stage_notes = Vec::new();
        let mut stage_failure: Option<String> = None;
        let mut stage_gem_block: Option<String> = None;
        // Set when a gold-family claim button is probed dim (nothing left to claim): the stage
        // ends as COMPLETED_EMPTY instead of waiting for a no-effect tap and failing.
        let mut no_claim_this_stage = false;
        // Something was really claimed in this stage (a gold-gated tap went out).
        let mut claimed_any = false;
        // The claim just before was skipped (dim), so the reward popup that would follow it does
        // not exist: its dismiss tap would land on the open page for no reason.
        let mut skip_next_dismiss = false;
        // A confirmation step was skipped because its dialog never opened: every dismissal that
        // directly follows it is skipped too, up to the next non-dismiss step.
        let mut skip_dismiss_run = false;
        // Whether the step before this one really changed the screen (see
        // `needs_previous_effect`). A stage starts with a nav tap, so it begins as true.
        let mut prev_step_took_effect = true;
        // Set when the screen turns into the connection-lost dialog / title screen.
        let mut session_lost: Option<SessionLoss> = None;

        for action in &stage.actions {
            if is_cancelled() {
                stage_notes.push("中途收到急停信號".into());
                break;
            }

            if let Some(current) = tap_ref_norm.as_ref() {
                if let Some(loss) = detect_session_loss(current) {
                    session_lost = Some(loss);
                    break;
                }
            }

            if guild_boss_exhausted
                && matches!(
                    action.anchor_key.as_str(),
                    "guild_raid_sweep" | "guild_raid_sweep_confirm" | "reward_dismiss_tap"
                )
            {
                continue;
            }

            if needs_previous_effect(&action.anchor_key) && !prev_step_took_effect {
                log_info(
                    "mementomori",
                    format!(
                        "「{}」的確認視窗沒有出現（上一步未生效），跳過此步以免誤點背後頁面",
                        action.label_zh_tw
                    ),
                );
                stage_notes.push(format!("{}[確認視窗未出現，已跳過]", action.label_zh_tw));
                // Nothing was confirmed, so none of the result / reward popups the plan dismisses
                // after it will appear (rc.65: three dismissals at the time-cave map).
                skip_dismiss_run = true;
                if action.anchor_key == "cave_skip_confirm" && skip_evidence < MM_MAX_SKIP_EVIDENCE
                {
                    // The cave page without a skip dialog: evidence for an hourglass template.
                    if let Some(current) = tap_ref_norm.as_ref() {
                        skip_evidence += 1;
                        let path = debug_dir.join(format!("mm_skip_{ts}_s{idx}_cave_skip.png"));
                        if encode_rgba_to_png(current, &path).is_ok() {
                            stage_notes.push(format!("時空洞窟頁截圖：{}", path.display()));
                        }
                    }
                }
                continue;
            }
            prev_step_took_effect = false;

            if matches!(
                action.anchor_key.as_str(),
                "reward_dismiss_tap" | "popup_outside_tap"
            ) {
                if skip_dismiss_run {
                    continue;
                }
                if skip_next_dismiss {
                    skip_next_dismiss = false;
                    continue;
                }
            } else {
                skip_next_dismiss = false;
                skip_dismiss_run = false;
            }

            // A 「獲得道具」 overlay left by the previous step swallows the next tap (rc.63: it read
            // as a navigable screen, so the following taps had no effect). Dismiss it on its blank
            // area first; the planned dismiss steps keep handling the overlays they expect.
            if !matches!(
                action.anchor_key.as_str(),
                "reward_dismiss_tap" | "popup_outside_tap"
            ) && tap_ref_norm
                .as_ref()
                .is_some_and(|f| reward_overlay_shown(&f.data, f.width, f.height))
            {
                log_info(
                    "mementomori",
                    format!(
                        "「{}」之前畫面被「獲得道具」遮罩擋住，先點空白處關閉",
                        action.label_zh_tw
                    ),
                );
                let dismissed = tap_guarded_anchor(
                    driver,
                    &profile,
                    "reward_dismiss_tap",
                    "關閉「獲得道具」遮罩",
                    cfg.jitter_radius_px,
                    cfg.step_delay_ms,
                    &mut tap_seq,
                    &mut total_executed_taps,
                )
                .await?;
                tap_ref_norm = Some(match dismissed {
                    Some(frame) => {
                        stage_executed += 1;
                        frame
                    }
                    None => capture_norm_frame(driver).await?,
                });
            }

            // Mission activity chests (rc.65 item 8): every chest used to be tapped and its popup
            // dismissed whatever its state. Only a chest that carries its claim badge (reached
            // and unopened) is tapped; an unreached or already opened one is skipped together
            // with the dismiss that would follow it.
            if action.anchor_key.starts_with("missions_chest_") {
                if let (Some(current), Some(rect)) = (
                    tap_ref_norm.as_ref(),
                    profile.anchors.get(&action.anchor_key),
                ) {
                    if !mission_chest_claimable(&current.data, current.width, current.height, *rect)
                    {
                        log_info(
                            "mementomori",
                            format!(
                                "「{}」（`{}`）沒有可領取標記（未達成或已開啟），跳過",
                                action.label_zh_tw, action.anchor_key
                            ),
                        );
                        stage_notes.push(format!(
                            "{}[`{}` 未達成或已開啟，已跳過]",
                            action.label_zh_tw, action.anchor_key
                        ));
                        skip_next_dismiss = true;
                        continue;
                    }
                }
            }

            // The event sign-in stage runs the same 「領取」 → 「可領取」 → X block as the start
            // check instead of its fixed claim / dismiss / close steps: the popup can hold several
            // claimable days (rc.63: days 9 and 10), and the fixed steps only claimed the selected
            // one. The block returns once the popup is closed and the lobby is back.
            if stage.task_id == MmDailyTaskId::EventSignInClaim
                && action.anchor_key == "event_signin_claim"
            {
                if let Some(current) = tap_ref_norm.clone() {
                    let diag =
                        inspect_mm_frame(&current.data, current.width, current.height, &profile);
                    if diag.screen_state == MmScreenState::EventSignInModal {
                        match event_signin_next_action(&current, &profile, true) {
                            SigninAction::Claim | SigninAction::SelectCard(_) => claimed_any = true,
                            SigninAction::ClosePriced => {}
                            SigninAction::Close => no_claim_this_stage = true,
                        }
                        let taps_before = total_executed_taps;
                        let blocks_before = diamond_guard_blocks;
                        let (frame, _) = clear_blocking_modals_before_hub(
                            driver,
                            &profile,
                            &cfg,
                            &debug_dir,
                            ts,
                            cancel_rx,
                            current,
                            diag,
                            &mut tap_seq,
                            &mut total_executed_taps,
                            &mut diamond_guard_blocks,
                            &mut on_progress,
                        )
                        .await?;
                        stage_executed += total_executed_taps - taps_before;
                        stage_blocked_diamond += diamond_guard_blocks - blocks_before;
                        tap_ref_norm = Some(frame);
                        stage_notes.push(
                            "活動簽到已按「領取 → 可領取 → X」處理並關閉，固定的領取/關閉步驟不再執行"
                                .into(),
                        );
                        break;
                    }
                }
            }

            // Red-dot exploration (rc.65+): the whole stage is dynamic. Entries are chosen from
            // what the frame's red-dot scan returns (known or unknown), buttons are located by
            // template on the page each entry opened, and every tap goes through the guarded
            // point path with the forbidden zones still enforced — never a fixed coordinate.
            // The explorer's own failures are notes, never a stage failure: exploration is
            // probing unknown UI, and a failed probe must not be able to abort the whole run.
            if stage.task_id == MmDailyTaskId::RedDotExplore
                && action.anchor_key == RED_DOT_EXPLORE_PLACEHOLDER
            {
                let outcome = explore_red_dots(
                    driver,
                    &profile,
                    &cfg,
                    cancel_rx,
                    &debug_dir,
                    ts,
                    idx,
                    tap_ref_norm.as_ref(),
                    &mut tap_seq,
                    &mut total_executed_taps,
                )
                .await;
                match outcome {
                    Ok(res) => {
                        stage_executed += res.taps;
                        stage_blocked_diamond += res.diamond_blocks;
                        claimed_any |= res.claimed_any;
                        no_claim_this_stage |= !res.claimed_any;
                        stage_notes.extend(res.notes);
                        stage_notices.extend(res.notices);
                        if let Some(frame) = res.final_frame {
                            tap_ref_norm = Some(frame);
                        }
                    }
                    Err(e) => {
                        // Only cancellation propagates; anything else is a note. A cancelled
                        // stage still ends as COMPLETED here — the outer loop checks the
                        // cancellation flag itself.
                        stage_notes.push(format!("紅點探索提前結束：{e}"));
                        no_claim_this_stage = true;
                    }
                }
                break;
            }

            // VIP gated mini-flow: each step verifies the page the previous step should have
            // reached, on the settled frame, BEFORE its own tap. Any unexpected page stops the
            // stage immediately — no blind tap at a remembered coordinate. The stage-level early
            // exit (entry has no red dot) lives above; here the badge gate applies per-step.
            if stage.task_id == MmDailyTaskId::VipDailyGiftClaim {
                if vip_close_out {
                    // Already-claimed close-out: only the two safe closing steps still run.
                    if !matches!(
                        action.anchor_key.as_str(),
                        "vip_daily_close" | "back_button"
                    ) {
                        continue;
                    }
                } else {
                    match vip_step_gate(&action.anchor_key, tap_ref_norm.as_ref(), &profile) {
                        VipGate::Proceed => {}
                        VipGate::AlreadyClaimed(reason) => {
                            stage_notes.push(reason.clone());
                            no_claim_this_stage = true;
                            skip_next_dismiss = true;
                            vip_close_out = true;
                            // Re-enter this same iteration in close-out mode.
                            if !matches!(
                                action.anchor_key.as_str(),
                                "vip_daily_close" | "back_button"
                            ) {
                                continue;
                            }
                        }
                        VipGate::Abort(reason) => {
                            stage_failure = Some(report_gate_failure(
                                &debug_dir,
                                ts,
                                idx,
                                &stage.title_zh_tw,
                                &action.anchor_key,
                                tap_ref_norm.as_ref(),
                                &reason,
                            ));
                            break;
                        }
                    }
                }
            }

            // Guild gated flow: never tap the raid entry, a sweep or the boss switch on a page that
            // is still loading or is not the one the step belongs to.
            if stage.task_id == MmDailyTaskId::GuildCheckinAndRaid {
                let key = action.anchor_key.as_str();
                let expected = match key {
                    "guild_raid_entry" => Some(GuildPage::Hub),
                    "guild_raid_sweep" | "guild_raid_next_boss" => Some(GuildPage::Raid),
                    _ => None,
                };
                if let (Some(expected), Some(current)) = (expected, tap_ref_norm.clone()) {
                    let (mut reached, mut frame) =
                        wait_for_guild_page(driver, expected, current, cancel_rx).await?;
                    // rc.65: the first sweep's `WIN` / 戰利品 result page (「點擊畫面關閉」) was
                    // still up when the second sweep waited for the raid page, so the gate timed
                    // out and the stage ended after one attempt. Close the overlay on its blank
                    // caption and wait again; the greyed `掃蕩` check then decides whether an
                    // attempt is left.
                    let mut overlay_retries = 0;
                    while !reached
                        && overlay_retries < MM_GUILD_OVERLAY_RETRIES
                        && reward_overlay_shown(&frame.data, frame.width, frame.height)
                    {
                        overlay_retries += 1;
                        log_info(
                            "mementomori",
                            format!(
                                "「{}」之前停在戰鬥結算/獲得道具畫面，點「點擊畫面關閉」後再等待公會頁面",
                                action.label_zh_tw
                            ),
                        );
                        let dismissed = tap_guarded_anchor(
                            driver,
                            &profile,
                            "reward_dismiss_tap",
                            "關閉戰鬥結算（點擊畫面關閉）",
                            cfg.jitter_radius_px,
                            cfg.step_delay_ms,
                            &mut tap_seq,
                            &mut total_executed_taps,
                        )
                        .await?;
                        let after = match dismissed {
                            Some(settled) => {
                                stage_executed += 1;
                                settled
                            }
                            None => capture_norm_frame(driver).await?,
                        };
                        (reached, frame) =
                            wait_for_guild_page(driver, expected, after, cancel_rx).await?;
                    }
                    tap_ref_norm = Some(frame);
                    if !reached {
                        let reason = format!(
                            "「{}」：等待 {MM_PAGE_WAIT_MS}ms 仍未看到預期的公會頁面（目前為「{}」），中止以免誤點",
                            action.label_zh_tw,
                            tap_ref_norm
                                .as_ref()
                                .map(|f| inspect_mm_frame(&f.data, f.width, f.height, &profile)
                                    .screen_label_zh_tw)
                                .unwrap_or_default()
                        );
                        stage_failure = Some(report_gate_failure(
                            &debug_dir,
                            ts,
                            idx,
                            &stage.title_zh_tw,
                            &action.anchor_key,
                            tap_ref_norm.as_ref(),
                            &reason,
                        ));
                        break;
                    }
                }
                if key == "guild_raid_next_boss" {
                    guild_boss_exhausted = false;
                    if let Some(current) = tap_ref_norm.as_ref() {
                        let diag = inspect_mm_frame(
                            &current.data,
                            current.width,
                            current.height,
                            &profile,
                        );
                        if !diag.active_red_dot_keys.iter().any(|k| k == key) {
                            stage_notes.push("右箭頭無紅點，沒有其他待掃蕩的頭目".into());
                            guild_boss_exhausted = true;
                            continue;
                        }
                    }
                    guild_boss_no = 2;
                    guild_boss_swept = false;
                }
            }

            // Adventure steps tap map coordinates that overlap lobby buttons (rc.63: the fast-battle
            // opener sits on the lobby 「任務」 button and opened the missions modal), so they wait
            // for the adventure page and refuse to tap on a page that is clearly another one.
            if matches!(
                action.anchor_key.as_str(),
                "adventure_idle_bag" | "adventure_fast_battle_open"
            ) {
                if let Some(current) = tap_ref_norm.clone() {
                    let (reached, frame) = wait_for_screen_state(
                        driver,
                        &profile,
                        MmScreenState::Adventure,
                        current,
                        cancel_rx,
                        MM_PAGE_WAIT_MS,
                    )
                    .await?;
                    let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, &profile);
                    tap_ref_norm = Some(frame);
                    if !reached {
                        let clearly_elsewhere = diag.modal_backdrop_dark
                            || matches!(
                                diag.screen_state,
                                MmScreenState::Lobby
                                    | MmScreenState::TrialsHub
                                    | MmScreenState::GuildHub
                                    | MmScreenState::MissionsModal
                                    | MmScreenState::GiftBoxModal
                                    | MmScreenState::LoginBonusModal
                                    | MmScreenState::EventSignInModal
                                    | MmScreenState::RewardOrNoticePopup
                                    | MmScreenState::NetworkRetryDialog
                                    | MmScreenState::PacksShop
                                    | MmScreenState::VipPrivileges
                            );
                        if clearly_elsewhere {
                            let reason = format!(
                                "「{}」：等待 {MM_PAGE_WAIT_MS}ms 仍不在冒險頁（目前為「{}」），不點擊以免誤觸其他頁面的按鈕",
                                action.label_zh_tw, diag.screen_label_zh_tw
                            );
                            stage_failure = Some(report_gate_failure(
                                &debug_dir,
                                ts,
                                idx,
                                &stage.title_zh_tw,
                                &action.anchor_key,
                                tap_ref_norm.as_ref(),
                                &reason,
                            ));
                            break;
                        }
                        log_info(
                            "mementomori",
                            format!(
                                "「{}」：未能確認冒險頁（目前判為「{}」），按原定位繼續",
                                action.label_zh_tw, diag.screen_label_zh_tw
                            ),
                        );
                    }
                }
            }

            // Gem-cost guard (every gem spend in the game is behind a `需要 N` confirmation): if
            // one is open and N is not a confirmed 0, press 取消 and stop this stage. Nothing else
            // is tapped while it is open.
            if action.anchor_key != "dialog_cancel" {
                if let Some(current) = tap_ref_norm.as_ref() {
                    if gem_cost_state(current) == GemCostState::Paid {
                        diamond_guard_blocks += 1;
                        stage_blocked_diamond += 1;
                        log_warn(
                            "mementomori",
                            format!(
                                "花鑽護欄：「{}」之前畫面上有鑽石消費確認框（需要 ≠ 0），改點「取消」並中止本階段",
                                action.label_zh_tw
                            ),
                        );
                        let (after, taps) =
                            cancel_gem_dialog(driver, &profile, current, &mut tap_seq, cancel_rx)
                                .await?;
                        stage_executed += taps;
                        total_executed_taps += taps;
                        tap_ref_norm = Some(after);
                        stage_gem_block = Some(format!(
                            "「{}」前出現鑽石消費確認框，已取消，未花任何鑽石",
                            action.label_zh_tw
                        ));
                        break;
                    }
                }
            }

            // Labels that are located by template make the estimated rect (and its brightness
            // probe) irrelevant: the real button is probed where it was found.
            let template_mapped = tap_ref_norm.is_some()
                && (button_template_for(&action.anchor_key).is_some()
                    || gold_scan_for(&action.anchor_key).is_some());

            // Guards read a frame right before the tap. When verifying, the previous step already
            // left a settled frame (at most one poll old); otherwise capture a fresh one.
            let need_guard_frame = action.diamond_guard_roi_key.is_some()
                || (action.skip_if_button_disabled && !template_mapped);
            if need_guard_frame {
                let live_norm = match tap_ref_norm.as_ref() {
                    Some(settled) => settled.clone(),
                    None => {
                        let live_raw = driver.capture_rgba_frame().await?;
                        let live_cal = ViewportCalibrator::calibrate_frame(&live_raw)?;
                        ViewportCalibrator::normalize_frame_to_1080p(
                            &live_raw,
                            &live_cal.transform,
                        )?
                    }
                };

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

                if action.skip_if_button_disabled
                    && !template_mapped
                    && gold_claim_anchors().contains(&action.anchor_key.as_str())
                {
                    // Fixed-position gold claim button (idle reward, sign-in popups): the strict
                    // gold probe decides before the tap; dim = nothing to claim today.
                    if let Some(&btn_rect) = profile.anchors.get(&action.anchor_key) {
                        if !is_gold_button_active(
                            &live_norm.data,
                            live_norm.width,
                            live_norm.height,
                            btn_rect,
                        ) {
                            log_info(
                                "mementomori",
                                format!(
                                    "「{}」按鈕呈置灰（無可領取獎勵），跳過此步",
                                    action.label_zh_tw
                                ),
                            );
                            stage_notes.push(format!("{}[無可領取，已跳過]", action.label_zh_tw));
                            stage_skipped_disabled += 1;
                            no_claim_this_stage = true;
                            skip_next_dismiss = true;
                            continue;
                        }
                    }
                } else if action.skip_if_button_disabled && !template_mapped {
                    if let Some(&btn_rect) = profile.anchors.get(&action.anchor_key) {
                        let probe = is_button_enabled(
                            &live_norm.data,
                            live_norm.width,
                            live_norm.height,
                            btn_rect,
                        );
                        if !probe.enabled {
                            stage_skipped_disabled += 1;
                            log_info(
                                "mementomori",
                                format!("「{}」的按鈕呈置灰狀態，跳過此步", action.label_zh_tw),
                            );
                            stage_notes.push(format!("{}[按鈕置灰跳過]", action.label_zh_tw));
                            continue;
                        }
                    }
                }
            }

            // Where to tap. The battle `跳過` button only exists once the fight has loaded.
            let mut tap_point = action.target;
            if tap_ref_norm.is_some() && action.anchor_key == "arena_battle_skip" {
                match wait_for_battle_skip(driver, &profile, cancel_rx, MM_BATTLE_SKIP_WAIT_MS)
                    .await?
                {
                    Some((point, frame)) => {
                        tap_point = point;
                        tap_ref_norm = Some(frame);
                    }
                    None => {
                        stage_notes.push(format!("{}[戰鬥畫面未出現，已跳過]", action.label_zh_tw));
                        continue;
                    }
                }
            } else if let Some(frame_now) = tap_ref_norm
                .as_ref()
                .filter(|_| LOBBY_LABEL_ANCHORS.contains(&action.anchor_key.as_str()))
                .cloned()
            {
                // Lobby icons whose slot moves during events are tapped where their label is
                // found, never at the remembered slot (rc.63: that slot held 佳節簽到 instead;
                // rc.65: 活動簽到獎勵 had taken 世界獎勵's slot and 簽到獎勵 sat below 精選組合).
                let (found, frame) = wait_for_lobby_icon(
                    driver,
                    &action.anchor_key,
                    frame_now,
                    cancel_rx,
                    MM_BUTTON_WAIT_MS,
                )
                .await?;
                let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, &profile);
                tap_ref_norm = Some(frame);
                match found {
                    Some(point) => {
                        let off = ((point.x - action.target.x).powi(2)
                            + (point.y - action.target.y).powi(2))
                        .sqrt();
                        if off > 60.0 {
                            log_info(
                                "mementomori",
                                format!(
                                    "「{}」的圖標已移位 {off:.0}px，按文字定位改點 ({:.0},{:.0})",
                                    action.label_zh_tw, point.x, point.y
                                ),
                            );
                        }
                        tap_point = point;
                    }
                    None if diag.screen_state == MmScreenState::Lobby => {
                        let mut evidence_note = String::new();
                        if skip_evidence < MM_MAX_SKIP_EVIDENCE {
                            skip_evidence += 1;
                            let path = debug_dir
                                .join(format!("mm_skip_{ts}_s{idx}_{}.png", action.anchor_key));
                            if let Some(current) = tap_ref_norm.as_ref() {
                                if encode_rgba_to_png(current, &path).is_ok() {
                                    evidence_note = format!("（證據截圖：{}）", path.display());
                                }
                            }
                        }
                        log_info(
                            "mementomori",
                            format!(
                                "大廳找不到「{}」的入口文字（活動未開放，或圖標與素材不符），跳過本階段，不點固定座標{evidence_note}",
                                action.label_zh_tw
                            ),
                        );
                        stage_notes.push(format!("{}[大廳無此入口，已跳過]", action.label_zh_tw));
                        no_claim_this_stage = true;
                        break;
                    }
                    None => {
                        let reason = format!(
                            "「{}」：不在主頁大廳（目前為「{}」），無法按文字定位入口，中止以免誤點",
                            action.label_zh_tw, diag.screen_label_zh_tw
                        );
                        stage_failure = Some(report_gate_failure(
                            &debug_dir,
                            ts,
                            idx,
                            &stage.title_zh_tw,
                            &action.anchor_key,
                            tap_ref_norm.as_ref(),
                            &reason,
                        ));
                        break;
                    }
                }
            } else if let Some(frame_now) = tap_ref_norm.clone() {
                // The button may simply not have appeared yet (server-filled panel): look for it
                // for a few seconds before deciding the step has nothing to press. `取消` of the
                // fast-battle dialog is expected to be absent, so it is checked once.
                let wait_ms = if action.anchor_key == "dialog_cancel"
                    || gold_scan_for(&action.anchor_key).is_some()
                {
                    0
                } else {
                    MM_BUTTON_WAIT_MS
                };
                let (found, newer) = resolve_button_waiting(
                    driver, action, &profile, &frame_now, cancel_rx, wait_ms,
                )
                .await?;
                let current = match newer {
                    Some(frame) => {
                        tap_ref_norm = Some(frame.clone());
                        frame
                    }
                    None => frame_now,
                };
                match found {
                    LiveTarget::Skip => {
                        let mut evidence_note = String::new();
                        if wait_ms > 0 && skip_evidence < MM_MAX_SKIP_EVIDENCE {
                            skip_evidence += 1;
                            let path = debug_dir
                                .join(format!("mm_skip_{ts}_s{idx}_{}.png", action.anchor_key));
                            if encode_rgba_to_png(&current, &path).is_ok() {
                                evidence_note = format!("（證據截圖：{}）", path.display());
                            }
                        }
                        log_info(
                            "mementomori",
                            format!(
                                "「{}」的按鈕不在畫面上（等待 {wait_ms}ms 後模板仍未匹配），跳過此步{evidence_note}",
                                action.label_zh_tw
                            ),
                        );
                        if action.anchor_key == "guild_raid_sweep" {
                            guild_boss_exhausted = true;
                            if !guild_boss_swept {
                                // Outside the skip-evidence budget: this frame is the notice.
                                let path = debug_dir
                                    .join(format!("mm_notice_{ts}_guild_boss{guild_boss_no}.png"));
                                stage_notices.push(MmStageNoticeDto {
                                    message: format!(
                                        "公會討伐第 {guild_boss_no} 個頭目沒有可用的掃蕩：次數用盡，或尚未挑戰過（需手動挑戰一次）"
                                    ),
                                    screenshot_path: encode_rgba_to_png(&current, &path)
                                        .is_ok()
                                        .then(|| path.to_string_lossy().into_owned()),
                                });
                            }
                            stage_notes.push(format!(
                                "{}[掃蕩置灰或未出現：次數用盡，或尚未挑戰過（需手動挑戰一次）]",
                                action.label_zh_tw
                            ));
                        } else {
                            stage_notes.push(format!("{}[按鈕未出現，已跳過]", action.label_zh_tw));
                        }
                        if gold_scan_for(&action.anchor_key).is_some() {
                            // A scanned gold button that is not there means every row is spent:
                            // nothing was claimed, so no reward popup follows.
                            no_claim_this_stage = true;
                            skip_next_dismiss = true;
                        }
                        continue;
                    }
                    LiveTarget::Tap { point, button } => {
                        if action.anchor_key == "guild_raid_sweep" {
                            guild_boss_swept = true;
                        }
                        // A button found by its label is on screen and offering its action. No
                        // colour probe here: the grey stone buttons (friends `全部領取/贈送`, the
                        // `掃蕩` buttons) read as "disabled" to it and were skipped silently, while a
                        // genuinely greyed label does not reach the match threshold (0.46 < 0.55).
                        // Exception — the gold-family claim buttons: their *greyed* state still
                        // matches its label template, so "nothing left to claim" would otherwise be
                        // discovered only after two no-effect taps and fail the stage (rc.50 run 2,
                        // gift box). For these anchors a strict gold probe decides before tapping:
                        // gold = claim (as before), dim brown = nothing left -> the whole stage is
                        // COMPLETED_EMPTY, never a failure.
                        // (A scanned gold button was found *because* it is gold: no second look.)
                        if let Some(probe_rect) = button.filter(|_| {
                            action.skip_if_button_disabled
                                && gold_claim_anchors().contains(&action.anchor_key.as_str())
                                && gold_scan_for(&action.anchor_key).is_none()
                        }) {
                            let active = is_gold_button_active(
                                &current.data,
                                current.width,
                                current.height,
                                probe_rect,
                            );
                            if !active {
                                log_info(
                                    "mementomori",
                                    format!(
                                        "「{}」按鈕呈置灰（無可領取獎勵），本階段視為已完成",
                                        action.label_zh_tw
                                    ),
                                );
                                stage_notes
                                    .push(format!("{}[無可領取，已完成]", action.label_zh_tw));
                                stage_skipped_disabled += 1;
                                no_claim_this_stage = true;
                                skip_next_dismiss = true;
                                continue;
                            }
                        }
                        if button.is_some() {
                            let off = ((point.x - action.target.x).powi(2)
                                + (point.y - action.target.y).powi(2))
                            .sqrt();
                            if off > 60.0 {
                                log_info(
                                    "mementomori",
                                    format!(
                                        "「{}」實際位置與估算相差 {off:.0}px，改用模板定位 ({:.0},{:.0})",
                                        action.label_zh_tw, point.x, point.y
                                    ),
                                );
                            }
                        }
                        tap_point = point;
                    }
                }
            }

            tap_seq += 1;
            if gold_claim_anchors().contains(&action.anchor_key.as_str())
                || action.anchor_key.starts_with("missions_chest_")
            {
                claimed_any = true;
            }
            let jittered = bounded_human_jitter(tap_point, tap_seq, cfg.jitter_radius_px);
            if let Some(zone) = profile
                .point_in_forbidden_zone(jittered)
                .filter(|zone| !navigation_zone_permit(&action.anchor_key, &zone.id))
                .filter(|zone| {
                    let page = tap_ref_norm
                        .as_ref()
                        .and_then(|f| guild_page(&f.data, f.width, f.height));
                    !scene_zone_permit(&action.anchor_key, &zone.id, page)
                })
            {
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

            if tap_ref_norm.is_some() && is_blind_tap(&action.anchor_key) {
                // A battle loads and then animates for as long as it runs: wait a fixed time,
                // take one frame as the new reference, and let the next step find the `跳過`.
                driver.tap(jittered, Duration::from_millis(75)).await?;
                stage_executed += 1;
                total_executed_taps += 1;
                tokio::time::sleep(Duration::from_millis(action.settle_ms)).await;
                tap_ref_norm = Some(capture_norm_frame(driver).await?);
                prev_step_took_effect = true;
                continue;
            }

            if let Some(before) = tap_ref_norm.as_ref() {
                let (verdict, after, taps) = tap_and_verify(
                    driver,
                    action,
                    jittered,
                    before,
                    cancel_rx,
                    MM_SETTLE_POLL_MS,
                    MM_SETTLE_MAX_MS,
                )
                .await?;
                stage_executed += taps;
                total_executed_taps += taps;
                // Computed before the `if let`, which moves the failure reason out of `verdict`.
                let took_effect = matches!(verdict, TapVerdict::Effect);
                if let TapVerdict::Failed(reason) = verdict {
                    let mut evidence = Vec::new();
                    if evidence_failures < MM_MAX_EVIDENCE_FAILURES {
                        evidence_failures += 1;
                        evidence = save_failure_evidence(&debug_dir, ts, idx, before, &after);
                    }
                    log_warn(
                        "mementomori",
                        format!(
                            "階段「{}」在「{}」失敗：{reason}{}",
                            stage.title_zh_tw,
                            action.label_zh_tw,
                            if evidence.is_empty() {
                                String::new()
                            } else {
                                format!("（證據截圖：{}）", evidence.join(" / "))
                            }
                        ),
                    );
                    stage_failure = Some(format!("「{}」{reason}", action.label_zh_tw));
                    tap_ref_norm = Some(after);
                    break;
                }
                prev_step_took_effect = took_effect;
                tap_ref_norm = Some(after);
            } else {
                driver.tap(jittered, Duration::from_millis(75)).await?;
                stage_executed += 1;
                total_executed_taps += 1;
                tokio::time::sleep(Duration::from_millis(action.settle_ms)).await;
                prev_step_took_effect = true;
            }
        }

        if session_lost.is_none() {
            if let Some(current) = tap_ref_norm.as_ref() {
                session_lost = detect_session_loss(current);
            }
        }
        if let Some(loss) = session_lost {
            log_warn(
                "mementomori",
                format!(
                    "階段「{}」被連線中斷打斷（{}），重新登入遊戲",
                    stage.title_zh_tw,
                    match loss {
                        SessionLoss::ErrorDialog => "系統錯誤視窗",
                        SessionLoss::TitleScreen => "已回到標題畫面",
                    }
                ),
            );
            let frame = recover_lost_session(
                driver,
                &profile,
                loss,
                &cfg,
                cancel_rx,
                &mut tap_seq,
                &mut total_executed_taps,
            )
            .await?;
            let diag = inspect_mm_frame(&frame.data, frame.width, frame.height, &profile);
            // The cleared frame is not kept: the stage loop captures a settled one before the
            // retried stage's first tap.
            if !diag.bottom_nav_visible || diag.modal_backdrop_dark {
                clear_blocking_modals_before_hub(
                    driver,
                    &profile,
                    &cfg,
                    &debug_dir,
                    ts,
                    cancel_rx,
                    frame,
                    diag,
                    &mut tap_seq,
                    &mut total_executed_taps,
                    &mut diamond_guard_blocks,
                    &mut on_progress,
                )
                .await?;
            }
            if !is_retry {
                stage_outcomes.push(MmStageOutcomeDto {
                    task_id: stage.task_id.as_str().to_owned(),
                    title_zh_tw: stage.title_zh_tw.clone(),
                    status: "RECONNECTED".into(),
                    planned_taps: stage.actions.len(),
                    executed_taps: stage_executed,
                    skipped_disabled_taps: stage_skipped_disabled,
                    blocked_diamond_guard_taps: stage_blocked_diamond,
                    red_dot_seen,
                    detail: "連線中斷（系統錯誤/回到標題），已重新登入，重試本階段".into(),
                    notices: Vec::new(),
                });
                queue.push_front((idx, stage, true));
                continue;
            }
            if stage_failure.is_none() {
                stage_failure = Some("連線反覆中斷（重新登入並重試後仍被中斷）".into());
            }
        }

        if let Some(reason) = stage_gem_block {
            // Not a malfunction: the game asked for gems and the guard said no. The dialog is
            // closed, so the next stage (which starts with a nav-bar tap) can carry on.
            stage_outcomes.push(MmStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "BLOCKED_GEM_COST".into(),
                planned_taps: stage.actions.len(),
                executed_taps: stage_executed,
                skipped_disabled_taps: stage_skipped_disabled,
                blocked_diamond_guard_taps: stage_blocked_diamond,
                red_dot_seen,
                detail: format!(
                    "已執行 {stage_executed}/{} 步後中止本階段：{reason}",
                    stage.actions.len()
                ),
                notices: stage_notices,
            });
            continue;
        }

        if let Some(reason) = stage_failure {
            failed_stage_streak += 1;
            stage_outcomes.push(MmStageOutcomeDto {
                task_id: stage.task_id.as_str().to_owned(),
                title_zh_tw: stage.title_zh_tw.clone(),
                status: "FAILED_NO_EFFECT".into(),
                planned_taps: stage.actions.len(),
                executed_taps: stage_executed,
                skipped_disabled_taps: stage_skipped_disabled,
                blocked_diamond_guard_taps: stage_blocked_diamond,
                red_dot_seen,
                detail: format!(
                    "已執行 {stage_executed}/{} 步後中止本階段：{reason}",
                    stage.actions.len()
                ),
                notices: stage_notices,
            });
            if failed_stage_streak >= MM_MAX_FAILED_STAGES {
                log_error(
                    "mementomori",
                    format!(
                        "連續 {MM_MAX_FAILED_STAGES} 個階段點擊無效，中止收菜（已執行 {total_executed_taps} 次點擊）"
                    ),
                );
                anyhow::bail!(
                    "點擊無效：連續 {MM_MAX_FAILED_STAGES} 個階段的點擊均未生效（最後一個：{reason}；已執行 {total_executed_taps} 次點擊）；請確認遊戲未被重新開啟、沒有被其他視窗遮擋，並查看 mm_debug 內的 mm_fail_*.png 證據截圖"
                );
            }
            // Bring the game back to the lobby so the next stage starts from a known screen —
            // and verify it. rc.56 tapped a fixed list and moved on regardless, so the next stage
            // ran on top of a popup and the run aborted after two blind stages.
            if let Some(current) = tap_ref_norm.take() {
                // The recovered frame itself is not carried over: the stage loop re-captures a
                // settled one at the start of every stage. Only its diagnosis decides whether the
                // run may continue.
                let (_frame, diag) = return_to_lobby_verified(
                    driver,
                    &profile,
                    &cfg,
                    cancel_rx,
                    current,
                    &debug_dir,
                    ts,
                    &mut tap_seq,
                    &mut total_executed_taps,
                )
                .await?;
                if !diag.bottom_nav_visible || diag.modal_backdrop_dark {
                    anyhow::bail!(
                        "復原失敗：階段「{}」失敗後連續 {MM_RECOVERY_MAX_ROUNDS} 輪仍無法回到可導航畫面（目前為「{}」），中止收菜以免盲點；證據截圖：{}",
                        stage.title_zh_tw,
                        diag.screen_label_zh_tw,
                        debug_dir
                            .join(format!("mm_recover_stuck_{ts}.png"))
                            .display()
                    );
                }
            }
            continue;
        }
        failed_stage_streak = 0;

        completed_stages += 1;
        let status = if stage_blocked_diamond > 0 {
            "COMPLETED_WITH_DIAMOND_GUARD"
        } else if no_claim_this_stage && !claimed_any {
            // A gold claim button was probed dim: nothing to claim today. A normal, verified
            // outcome — not a failure and not counted as an executed tap.
            "COMPLETED_EMPTY"
        } else {
            "COMPLETED"
        };
        let detail = if stage_notes.is_empty() {
            format!("已執行 {stage_executed}/{} 步點擊", stage.actions.len())
        } else if no_claim_this_stage && !claimed_any {
            format!("無可領取獎勵（{}）", stage_notes.join("；"))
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
            notices: stage_notices,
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

/// [`run_live_mm_daily_harvest`] with the frames, taps and stage names it sees mirrored to `sink`.
pub async fn run_live_mm_daily_harvest_mirrored(
    params: &MmDailyHarvestParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    sink: &FrameSink,
) -> Result<MmDailyHarvestResult> {
    let opened = open_live_driver_for(&params.device_uri, &AppDisplayHint::MEMENTO_MORI)
        .await
        .with_context(|| format!("無法開啟 MementoMori 裝置 {}", params.device_uri))?;
    let driver = MirroringDriver::new(opened.driver.as_ref(), sink);
    run_mm_daily_harvest_checked(
        &driver,
        params,
        ledger,
        cancel_rx,
        |step, pct| sink.publish_step(&step, pct),
        true,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_hal::MockReplayDriver;
    use ephemeris_plugin_sdk::AccountProfileId;

    /// A driver whose screen is a small state machine: each tap advances to the next state and
    /// every capture returns the current one. Unlike the replay driver, how many frames a consumer
    /// captures does not matter — only the taps it sends — so a test can describe "claim → the
    /// popup comes back greyed → close → lobby" without counting captures.
    struct ScriptedMmDriver {
        states: Vec<RgbaFrame>,
        /// States that hand over to the next one the first time they are captured, so a test can
        /// model "the popup comes back on its own a moment later" without a tap in between.
        transient: Vec<bool>,
        captured_transient: std::sync::Mutex<Vec<bool>>,
        cursor: std::sync::atomic::AtomicUsize,
        taps: std::sync::Mutex<Vec<(f32, f32)>>,
    }

    impl ScriptedMmDriver {
        fn new(states: Vec<RgbaFrame>) -> Self {
            let transient = vec![false; states.len()];
            Self {
                captured_transient: std::sync::Mutex::new(vec![false; states.len()]),
                transient,
                states,
                cursor: std::sync::atomic::AtomicUsize::new(0),
                taps: std::sync::Mutex::new(Vec::new()),
            }
        }

        /// Marks state `index` as transient: the first capture returns it and then moves on, as a
        /// popup that reappears after a short clean-looking moment does.
        fn transient(mut self, index: usize) -> Self {
            self.transient[index] = true;
            self
        }

        fn taps(&self) -> Vec<(f32, f32)> {
            self.taps.lock().expect("poisoned taps").clone()
        }
    }

    #[async_trait::async_trait]
    impl core_hal::DeviceDriver for ScriptedMmDriver {
        async fn capture_rgba_frame(&self) -> Result<RgbaFrame, core_hal::HalError> {
            let i = self
                .cursor
                .load(std::sync::atomic::Ordering::SeqCst)
                .min(self.states.len() - 1);
            let frame = self.states[i].clone();
            if self.transient.get(i).copied().unwrap_or(false) {
                let mut seen = self.captured_transient.lock().expect("poisoned transient");
                if !seen[i] {
                    seen[i] = true;
                    self.cursor.store(
                        (i + 1).min(self.states.len() - 1),
                        std::sync::atomic::Ordering::SeqCst,
                    );
                }
            }
            Ok(frame)
        }

        async fn tap(
            &self,
            point: LogicalPoint,
            _hold: Duration,
        ) -> Result<(), core_hal::HalError> {
            self.taps
                .lock()
                .expect("poisoned taps")
                .push((point.x, point.y));
            let next = (self.cursor.load(std::sync::atomic::Ordering::SeqCst) + 1)
                .min(self.states.len() - 1);
            self.cursor.store(next, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }

        async fn swipe(
            &self,
            _start: LogicalPoint,
            _end: LogicalPoint,
            _options: core_hal::SwipeOptions,
        ) -> Result<(), core_hal::HalError> {
            Ok(())
        }

        async fn long_press_drag_polyline(
            &self,
            _waypoints: &[LogicalPoint],
            _options: core_hal::PolylineDragOptions,
        ) -> Result<(), core_hal::HalError> {
            Ok(())
        }

        fn device_info(&self) -> core_hal::DeviceInfo {
            let frame = &self.states[0];
            let cal = ViewportCalibrator::calibrate_frame(frame).expect("calibrate");
            core_hal::DeviceInfo {
                device_uri: "mock://mm-scripted".into(),
                driver: core_hal::DriverKind::MockReplay,
                display_name: "MM Scripted".into(),
                physical_size: ephemeris_plugin_sdk::PhysicalSize {
                    width: frame.width,
                    height: frame.height,
                },
                viewport: cal.transform,
                is_running: true,
                capabilities: core_hal::DriverCapabilities {
                    supports_background_capture: true,
                    supports_minimized_capture: false,
                    supports_polyline_drag: false,
                    estimated_capture_latency_ms: 1,
                },
            }
        }
    }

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
        assert_eq!(res.total_stages, 16);
        assert_eq!(res.completed_stages, 16);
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

        // Each tap advances one state, however many frames a consumer captures:
        // gold 領取 -> the 「獲得道具」 reward popup -> lobby (where it stays).
        let driver = ScriptedMmDriver::new(vec![
            synthetic_mm_login_bonus_frame(true, false),
            synthetic_mm_reward_popup_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
        ]);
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
        // The claim is followed by the reward popup, which is dismissed with the safe tap — and
        // then the screen is the lobby, so no 取消 is pressed.
        let taps = driver.taps();
        assert!(taps.len() >= 2, "{taps:?}");
        assert!((taps[0].0 - 1122.0).abs() <= 15.0, "{:?}", taps[0]);
        assert!((taps[1].0 - 960.0).abs() <= 15.0, "{:?}", taps[1]);
        assert!(
            !taps.iter().any(|(x, _)| (x - 808.0).abs() <= 15.0),
            "the lobby needs no 取消 tap: {taps:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_cancels_login_bonus_modal_when_diamond_icon_detected_on_claim() {
        let (ledger, dir) = temp_ledger("login-bonus-diamond");
        let mut prof = load_mm_anchor_profile(ledger.data_root()).unwrap();
        prof.calibrated = true;
        save_mm_anchor_profile_raw(ledger.data_root(), &prof).unwrap();

        let driver = ScriptedMmDriver::new(vec![
            synthetic_mm_login_bonus_frame(true, true),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
        ]);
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
        // First tap MUST be 取消 (~808,960), NEVER 領取 (~1122,960)
        let taps = driver.taps();
        assert!(!taps.is_empty(), "nothing was tapped");
        assert!((taps[0].0 - 808.0).abs() <= 15.0, "{:?}", taps[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Event sign-in popup (「佳節簽到獎勵」) as on the real page: ivory card, big dark title over the
    /// right panel, gold (or greyed) 「領取」 bottom-right, optionally a gem icon on the button.
    fn synthetic_mm_event_signin_frame(
        gold_claim: bool,
        paint_diamond_on_claim: bool,
    ) -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [108, 105, 103, 255];
        }
        let mut fill = |x0: u32, y0: u32, x1: u32, y1: u32, c: [u8; 4]| {
            for y in y0..y1 {
                let row = (y as usize) * (w as usize) * 4;
                for x in x0..x1 {
                    let idx = row + (x as usize) * 4;
                    data[idx..idx + 4].copy_from_slice(&c);
                }
            }
        };
        fill(0, 1045, 1920, 1080, [32, 29, 28, 255]);
        fill(60, 36, 1860, 1030, [250, 248, 245, 255]);
        for x in (1080..1480).step_by(2) {
            fill(x, 100, x + 1, 180, [40, 38, 36, 255]);
        }
        let claim = profile.anchors["event_signin_claim"];
        let claim_rgb = if gold_claim {
            [188, 151, 108, 255]
        } else {
            [178, 176, 174, 255]
        };
        let (cx0, cy0) = (claim.x as u32, claim.y as u32);
        fill(
            cx0,
            cy0,
            cx0 + claim.width as u32,
            cy0 + claim.height as u32,
            claim_rgb,
        );
        if paint_diamond_on_claim {
            fill(cx0 + 30, cy0 + 12, cx0 + 110, cy0 + 60, [75, 210, 255, 255]);
        }
        RgbaFrame {
            width: w,
            height: h,
            data,
            timestamp_ms: 1_700_000_000_000,
        }
    }

    /// The gift box as a plain full-screen ivory sheet over a dimmed backdrop (no title ink, no
    /// saturated left art, no gold button): classified `GiftBoxModal`.
    fn synthetic_mm_gift_box_modal_frame() -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [108, 105, 103, 255];
        }
        let mut fill = |x0: u32, y0: u32, x1: u32, y1: u32, c: [u8; 4]| {
            for y in y0..y1 {
                let row = (y as usize) * (w as usize) * 4;
                for x in x0..x1 {
                    let idx = row + (x as usize) * 4;
                    data[idx..idx + 4].copy_from_slice(&c);
                }
            }
        };
        fill(0, 1045, 1920, 1080, [32, 29, 28, 255]);
        fill(60, 36, 1860, 1030, [250, 248, 245, 255]);
        RgbaFrame {
            width: w,
            height: h,
            data,
            timestamp_ms: 1_700_000_000_000,
        }
    }

    /// A reward/notice popup: a bright centre panel over a dark backdrop, which is what
    /// `center_dimmed_modal` (and therefore `RewardOrNoticePopup`) keys on — bright panel, dark
    /// left and right margins.
    fn synthetic_mm_reward_popup_frame() -> RgbaFrame {
        let (w, h) = (1920u32, 1080u32);
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        for px in data.as_chunks_mut::<4>().0.iter_mut() {
            *px = [24, 22, 26, 255];
        }
        for y in 220..820 {
            let row = (y as usize) * (w as usize) * 4;
            for x in 560..1360 {
                let idx = row + (x as usize) * 4;
                data[idx..idx + 4].copy_from_slice(&[246, 243, 238, 255]);
            }
        }
        RgbaFrame {
            width: w,
            height: h,
            data,
            timestamp_ms: 1_700_000_000_000,
        }
    }

    /// Darkens a rect to 45% brightness (a greyed button keeps its shape but loses its colour).
    fn dim_region(frame: &mut RgbaFrame, x: u32, y: u32, w: u32, h: u32) {
        for yy in y..y + h {
            for xx in x..x + w {
                let i = ((yy * frame.width + xx) * 4) as usize;
                for c in 0..3 {
                    frame.data[i + c] = (u32::from(frame.data[i + c]) * 45 / 100) as u8;
                }
            }
        }
    }

    fn tap_logical(driver: &MockReplayDriver, idx: usize) -> (f32, f32) {
        match driver.recorded_inputs()[idx] {
            core_hal::RecordedInput::Tap { logical, .. } => (logical.x, logical.y),
            ref other => panic!("expected tap at {idx}, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_event_signin_popup_is_claimed_then_closed_even_when_it_returns_after_a_clean_frame(
    ) {
        let (ledger, dir) = temp_ledger("event-signin");
        mark_calibrated(&ledger);

        // The rc.56 live failure: the claim is followed by a frame that looks navigable, and the
        // popup then comes back with the button greyed out. The priority block must claim, look
        // again instead of trusting that frame, see the greyed popup and close it with the X.
        let gold = synthetic_mm_event_signin_frame(true, false);
        let grey = synthetic_mm_event_signin_frame(false, false);
        let lobby = synthetic_mm_lobby_frame(false);
        //   gold popup --claim--> a clean-looking frame that hands over on the next capture -->
        //   the popup is back, greyed --X--> lobby (where it stays).
        // The middle state is transient: it is what the run sees right after the claim, and the
        // next look must not trust it.
        let driver = ScriptedMmDriver::new(vec![
            gold.clone(),
            lobby.clone(),
            grey.clone(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
        ])
        .transient(1);

        // The rule itself, on the very frames the run uses.
        let profile = MmAnchorProfile::default_global_zh_tw();
        assert_eq!(
            event_signin_next_action(&gold, &profile, true),
            SigninAction::Claim
        );
        assert_eq!(
            event_signin_next_action(&grey, &profile, true),
            SigninAction::Close
        );

        let res = run_mm_daily_harvest_with_driver(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
        )
        .await
        .expect("live run should claim the event sign-in, close it and finish the gift box stage");
        assert_eq!(res.initial_screen_state, "event_sign_in_modal");
        assert_eq!(res.completed_stages, 1);
        assert_eq!(res.diamond_guard_blocks, 0);
        let taps = driver.taps();
        // First the gold 領取 (bottom-right), then the top-right X — never a blind second 領取.
        assert!(taps.len() >= 2, "{taps:?}");
        assert!((taps[0].0 - 1655.0).abs() <= 15.0, "{:?}", taps[0]);
        assert!((taps[0].1 - 916.0).abs() <= 15.0, "{:?}", taps[0]);
        assert!((taps[1].0 - 1800.0).abs() <= 15.0, "{:?}", taps[1]);
        assert!((taps[1].1 - 87.0).abs() <= 15.0, "{:?}", taps[1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Pastes the real 「可領取」 tag (cropped from the rc.63 frame at (1049,383)) onto a frame.
    fn with_claimable_day_tag(mut frame: RgbaFrame) -> RgbaFrame {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../plugins/game-mementomori/assets/mm_scene/signin_claimable.png");
        let tag = decode_png_to_rgba(&path, 0).expect("the 「可領取」 template decodes");
        let (x0, y0) = (1049usize, 383usize);
        for y in 0..tag.height as usize {
            for x in 0..tag.width as usize {
                let src = (y * tag.width as usize + x) * 4;
                let dst = ((y0 + y) * frame.width as usize + x0 + x) * 4;
                frame.data[dst..dst + 4].copy_from_slice(&tag.data[src..src + 4]);
            }
        }
        frame
    }

    #[test]
    fn a_claimed_day_with_another_claimable_day_selects_that_card() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let grey_with_tag = with_claimable_day_tag(synthetic_mm_event_signin_frame(false, false));
        match event_signin_next_action(&grey_with_tag, &profile, true) {
            SigninAction::SelectCard(card) => {
                assert!((card.x - 1066.0).abs() <= 3.0, "{card:?}");
                assert!((card.y - 446.0).abs() <= 3.0, "{card:?}");
            }
            other => panic!("expected the 「可領取」 card to be selected, got {other:?}"),
        }
        // Once the selections are used up, the popup is closed instead.
        assert_eq!(
            event_signin_next_action(&grey_with_tag, &profile, false),
            SigninAction::Close
        );
        // A gold claim still comes first, and a price still wins over everything.
        let gold_with_tag = with_claimable_day_tag(synthetic_mm_event_signin_frame(true, false));
        assert_eq!(
            event_signin_next_action(&gold_with_tag, &profile, true),
            SigninAction::Claim
        );
        let priced_with_tag = with_claimable_day_tag(synthetic_mm_event_signin_frame(true, true));
        assert_eq!(
            event_signin_next_action(&priced_with_tag, &profile, true),
            SigninAction::ClosePriced
        );
    }

    #[tokio::test]
    async fn the_preflight_selects_the_second_claimable_day_before_closing() {
        let (ledger, dir) = temp_ledger("event-signin-card");
        mark_calibrated(&ledger);

        // The rc.63 page: the selected day is already claimed (button grey) while another day is
        // tagged 「可領取」. Select that day, claim it, then close the popup with the X.
        let grey_with_tag = with_claimable_day_tag(synthetic_mm_event_signin_frame(false, false));
        let gold = synthetic_mm_event_signin_frame(true, false);
        let grey = synthetic_mm_event_signin_frame(false, false);
        let lobby = synthetic_mm_lobby_frame(false);
        assert_eq!(
            inspect_mm_frame(
                &grey_with_tag.data,
                grey_with_tag.width,
                grey_with_tag.height,
                &MmAnchorProfile::default_global_zh_tw()
            )
            .screen_state,
            MmScreenState::EventSignInModal
        );
        let driver = ScriptedMmDriver::new(vec![
            grey_with_tag,
            gold,
            grey,
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby,
            recolored_lobby_frame(),
        ]);
        let res = run_mm_daily_harvest_with_driver(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
        )
        .await
        .expect("live run should select the claimable day, claim it, close and continue");
        assert_eq!(res.completed_stages, 1);
        assert_eq!(res.diamond_guard_blocks, 0);
        let taps = driver.taps();
        assert!(taps.len() >= 3, "{taps:?}");
        // The 「可領取」 card, then the gold 領取, then the top-right X.
        assert!((taps[0].0 - 1066.0).abs() <= 15.0, "{:?}", taps[0]);
        assert!((taps[0].1 - 446.0).abs() <= 15.0, "{:?}", taps[0]);
        assert!((taps[1].0 - 1655.0).abs() <= 15.0, "{:?}", taps[1]);
        assert!((taps[1].1 - 916.0).abs() <= 15.0, "{:?}", taps[1]);
        assert!((taps[2].0 - 1800.0).abs() <= 15.0, "{:?}", taps[2]);
        assert!((taps[2].1 - 87.0).abs() <= 15.0, "{:?}", taps[2]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn live_run_skips_event_signin_claim_when_gem_icon_is_on_the_button() {
        let (ledger, dir) = temp_ledger("event-signin-gem");
        mark_calibrated(&ledger);

        let priced = synthetic_mm_event_signin_frame(true, true);
        let lobby = synthetic_mm_lobby_frame(false);
        assert_eq!(
            event_signin_next_action(&priced, &MmAnchorProfile::default_global_zh_tw(), true),
            SigninAction::ClosePriced,
            "a diamond inside the claim rect is a price, not a reward"
        );
        // Priced popup --X--> lobby, then alternating frames so later stages see the screen change.
        let driver = ScriptedMmDriver::new(vec![
            priced,
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
            lobby.clone(),
            recolored_lobby_frame(),
        ]);
        let res = run_mm_daily_harvest_with_driver(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
        )
        .await
        .expect("a gem on the claim button is blocked, not a failure");
        assert_eq!(res.diamond_guard_blocks, 1);
        assert_eq!(res.completed_stages, 1);
        // The very first tap is the X, never the 領取.
        let taps = driver.taps();
        assert!(!taps.is_empty(), "nothing was tapped");
        assert!(
            (taps[0].0 - 1800.0).abs() <= 15.0 && (taps[0].1 - 87.0).abs() <= 15.0,
            "{:?}",
            taps[0]
        );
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

    /// A lobby frame with an extra red dot painted at an unknown spot (no catalog anchor holds
    /// it): what the exploration stage is for.
    fn lobby_with_unknown_red_dot() -> RgbaFrame {
        let mut frame = synthetic_mm_lobby_frame(false);
        paint_test_dot(&mut frame, 260, 400);
        frame
    }

    /// Paints a crimson badge (saturating the cluster size) centred at `(cx, cy)` in 1080p space.
    fn paint_test_dot(frame: &mut RgbaFrame, cx: u32, cy: u32) {
        for dy in -4i32..=4 {
            for dx in -4i32..=4 {
                let x = cx as i32 + dx;
                let y = cy as i32 + dy;
                if x < 0 || y < 0 || x >= 1920 || y >= 1080 {
                    continue;
                }
                let i = ((y * 1920 + x) * 4) as usize;
                frame.data[i] = 238;
                frame.data[i + 1] = 36;
                frame.data[i + 2] = 40;
            }
        }
    }

    /// A non-lobby, non-modal page (classified `Unknown`) whose content band holds a real
    /// 「全部領取」 label pasted from the template, so `explore_buttons_on` can find it.
    fn unknown_page_with_claim_button() -> RgbaFrame {
        let mut frame = recolored_lobby_frame();
        // Not the lobby any more: the nav strip glow and the lobby slot glow are wiped.
        for px in frame.data.as_chunks_mut::<4>().0.iter_mut() {
            if *px == [235, 200, 120, 255] {
                *px = [96, 72, 48, 255];
            }
        }
        paste_template(&mut frame, "claim_all", 800, 400); // label centre (910, 430)
        frame
    }

    #[tokio::test]
    async fn the_explorer_enters_an_unknown_red_dot_and_presses_the_free_claim() {
        let (ledger, dir) = temp_ledger("explore-unknown");
        mark_calibrated(&ledger);
        // Taps advance the screen: lobby (unknown badge) -> entered page (free claim) -> lobby.
        let driver = MockReplayDriver::from_frames(
            "mock://mm-explore",
            "MM Explore",
            vec![
                lobby_with_unknown_red_dot(),
                unknown_page_with_claim_button(),
                synthetic_mm_lobby_frame(false),
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["red_dot_explore".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("the exploration stage must not fail the run");
        assert_eq!(res.stages[0].status, "COMPLETED", "{:?}", res.stages[0]);
        let taps: Vec<(f32, f32)> = (0..driver.recorded_inputs().len())
            .map(|i| tap_logical(&driver, i))
            .collect();
        assert_eq!(taps.len(), 2, "entry + claim only: {taps:?}");
        assert!(
            (taps[0].0 - 260.0).abs() <= 14.0 && (taps[0].1 - 400.0).abs() <= 14.0,
            "the unknown entry is entered first: {taps:?}"
        );
        assert!(
            (taps[1].0 - 910.0).abs() <= 14.0 && (taps[1].1 - 430.0).abs() <= 14.0,
            "then its free claim is pressed: {taps:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_explorer_never_enters_the_paid_packs_entrance() {
        // A badge on 精選組合 (the paid shop entrance the VIP flow uses): never entered by the
        // explorer, whatever the badge says.
        let (ledger, dir) = temp_ledger("explore-packs");
        mark_calibrated(&ledger);
        let mut frame = synthetic_mm_lobby_frame(false);
        paint_test_dot(&mut frame, 207, 242); // centre of lobby_packs_entry / paid_packs_bundle
        let driver = MockReplayDriver::from_frames(
            "mock://mm-explore-packs",
            "MM Explore Packs",
            vec![frame],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["red_dot_explore".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("nothing to explore must complete");
        assert_eq!(
            res.stages[0].status, "COMPLETED_EMPTY",
            "{:?}",
            res.stages[0]
        );
        assert!(
            driver.recorded_inputs().is_empty(),
            "zero taps: {:?}",
            driver.recorded_inputs()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_explorer_skips_entries_owned_by_dedicated_stages() {
        // The gift-box badge is lit, but the gift box has its own stage: the explorer enters
        // nothing at all (no other badge on this frame).
        let (ledger, dir) = temp_ledger("explore-dedicated");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-explore-skip",
            "MM Explore Skip",
            vec![synthetic_mm_lobby_frame(false)], // badge on lobby_gift_box only
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["red_dot_explore".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("exploration with nothing to explore must complete");
        assert_eq!(
            res.stages[0].status, "COMPLETED_EMPTY",
            "{:?}",
            res.stages[0]
        );
        assert!(
            driver.recorded_inputs().is_empty(),
            "zero taps: {:?}",
            driver.recorded_inputs()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_priced_claim_button_is_closed_not_pressed() {
        let (ledger, dir) = temp_ledger("explore-priced");
        mark_calibrated(&ledger);
        let mut page = unknown_page_with_claim_button();
        // A diamond icon in the price margin left of the label (label spans x 800..1020).
        for y in 410..450u32 {
            let row = (y as usize) * 1920 * 4;
            for x in 775..799u32 {
                let idx = row + (x as usize) * 4;
                page.data[idx] = 75;
                page.data[idx + 1] = 210;
                page.data[idx + 2] = 255;
            }
        }
        // lobby (unknown badge) -> priced page -> (the recovery's close tap) -> lobby.
        let driver = MockReplayDriver::from_frames(
            "mock://mm-explore-priced",
            "MM Explore Priced",
            vec![
                lobby_with_unknown_red_dot(),
                page,
                synthetic_mm_lobby_frame(false),
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["red_dot_explore".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("the priced page must be left, not failed");
        assert_eq!(
            res.stages[0].status, "COMPLETED_WITH_DIAMOND_GUARD",
            "{:?}",
            res.stages[0]
        );
        assert_eq!(
            res.stages[0].blocked_diamond_guard_taps, 1,
            "{:?}",
            res.stages[0]
        );
        let claim_pressed = (0..driver.recorded_inputs().len())
            .map(|i| tap_logical(&driver, i))
            .any(|(x, y)| (x - 910.0).abs() <= 14.0 && (y - 430.0).abs() <= 14.0);
        assert!(
            !claim_pressed,
            "the priced claim was pressed: {:?}",
            driver.recorded_inputs()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_explore_task_id_round_trips_through_parse_id() {
        assert_eq!(
            MmDailyTaskId::parse_id("red_dot_explore"),
            Some(MmDailyTaskId::RedDotExplore)
        );
        assert_eq!(MmDailyTaskId::RedDotExplore.as_str(), "red_dot_explore");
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

    fn loading_page_frame() -> RgbaFrame {
        // The game's blank cream `Loading` page: bright and almost perfectly flat.
        RgbaFrame::solid(1920, 1080, [252, 250, 244, 255], 0)
    }

    fn tap_action(anchor: &str, tolerate: bool, guarded: bool) -> MmTapAction {
        MmTapAction {
            label_zh_tw: format!("測試點擊 {anchor}"),
            anchor_key: anchor.to_owned(),
            target: LogicalPoint::new(960.0, 540.0),
            settle_ms: 5,
            diamond_guard_roi_key: guarded.then(|| "adventure_fast_battle_price_roi".to_owned()),
            skip_if_button_disabled: false,
            tolerate_no_change: tolerate,
        }
    }

    #[test]
    fn blank_loading_and_change_helpers_tell_pages_apart() {
        let black = RgbaFrame::solid(1920, 1080, [0, 0, 0, 255], 0);
        let lobby = synthetic_mm_lobby_frame(false);
        let other = recolored_lobby_frame();
        assert!(frame_is_blank(&black));
        assert!(!frame_is_blank(&lobby));
        assert!(!frame_is_blank(&other));
        assert!(frame_change_ratio(&lobby, &lobby) < MM_TAP_EFFECT_MIN_DIFF);
        assert!(frame_change_ratio(&lobby, &other) > 0.5);
        // `Loading` page and black frames between scenes are "not loaded yet"; real pages, including
        // a dark-backdrop popup page, are not.
        assert!(frame_looks_loading(&loading_page_frame()));
        assert!(frame_looks_loading(&black));
        assert!(!frame_looks_loading(&lobby));
        assert!(!frame_looks_loading(&other));
        // A bright page that has *rendered* — the 指南 help sheet is white with rows of text
        // (real frame: median 252, flat share 0.84, but luma std 53 against 8 for `Loading`) — is
        // a page, not a transition. rc.50 waited 45s on it and failed the stage.
        let mut guide = loading_page_frame();
        for y in (200..900).step_by(100) {
            for row in y..y + 12 {
                for x in 240..1700u32 {
                    let i = ((row * guide.width + x) * 4) as usize;
                    guide.data[i..i + 4].copy_from_slice(&[40, 40, 40, 255]);
                }
            }
        }
        let (_, flat, std) = frame_flatness(&guide);
        assert!(
            flat >= MM_LOADING_MIN_FLAT_RATIO && std > MM_LOADING_MAX_STD,
            "{flat} {std}"
        );
        assert!(!frame_looks_loading(&guide));
    }

    #[tokio::test]
    async fn settle_wait_rides_out_the_loading_page_and_returns_the_loaded_one() {
        // Loading, loading, page, page: two stable loading frames must not count as settled.
        let page = recolored_lobby_frame();
        let driver = MockReplayDriver::from_frames(
            "mock://mm-settle",
            "MM Settle",
            vec![
                loading_page_frame(),
                loading_page_frame(),
                page.clone(),
                page.clone(),
            ],
            false,
        )
        .unwrap();
        let (frame, settled, _) = wait_for_settled_frame(&driver, None, 1, 5_000)
            .await
            .unwrap();
        assert!(settled);
        assert!(!frame_looks_loading(&frame));
        assert!(frame_change_ratio(&frame, &page) < 0.001);
    }

    #[tokio::test]
    async fn settle_wait_times_out_on_a_page_that_never_finishes_loading() {
        let driver = MockReplayDriver::from_frames(
            "mock://mm-never",
            "MM Never",
            vec![loading_page_frame()],
            true,
        )
        .unwrap();
        let (frame, settled, waited) = wait_for_settled_frame(&driver, None, 5, 120).await.unwrap();
        assert!(!settled);
        assert!(frame_looks_loading(&frame));
        assert!(waited >= 120);
    }

    #[tokio::test]
    async fn verified_tap_reports_effect_when_the_screen_changes() {
        let (a, b) = (synthetic_mm_lobby_frame(false), recolored_lobby_frame());
        let driver = MockReplayDriver::from_frames(
            "mock://mm-effect",
            "MM Effect",
            vec![a.clone(), b],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let action = tap_action("lobby_gift_box", false, false);
        let (verdict, _, taps) =
            tap_and_verify(&driver, &action, action.target, &a, None, 1, 2_000)
                .await
                .unwrap();
        assert!(matches!(verdict, TapVerdict::Effect));
        assert_eq!(taps, 1);
    }

    #[tokio::test]
    async fn verified_tap_tolerates_no_change_for_dismiss_style_taps() {
        let a = synthetic_mm_lobby_frame(false);
        let driver =
            MockReplayDriver::from_frames("mock://mm-tol", "MM Tolerate", vec![a.clone()], true)
                .unwrap();
        let action = tap_action("modal_close", true, false);
        let (verdict, _, taps) =
            tap_and_verify(&driver, &action, action.target, &a, None, 1, 2_000)
                .await
                .unwrap();
        assert!(matches!(verdict, TapVerdict::TolerableNoChange));
        assert_eq!(taps, 1);
    }

    #[tokio::test]
    async fn verified_tap_retries_once_then_fails_on_a_dead_button() {
        let a = synthetic_mm_lobby_frame(false);
        let driver =
            MockReplayDriver::from_frames("mock://mm-dead", "MM Dead", vec![a.clone()], true)
                .unwrap();
        let action = tap_action("lobby_gift_box", false, false);
        let (verdict, _, taps) =
            tap_and_verify(&driver, &action, action.target, &a, None, 1, 2_000)
                .await
                .unwrap();
        assert!(matches!(verdict, TapVerdict::Failed(_)));
        assert_eq!(taps, 2, "a swallowed tap is repeated exactly once");
    }

    #[tokio::test]
    async fn verified_tap_never_repeats_a_diamond_guarded_button() {
        let a = synthetic_mm_lobby_frame(false);
        let driver =
            MockReplayDriver::from_frames("mock://mm-guarded", "MM Guarded", vec![a.clone()], true)
                .unwrap();
        let action = tap_action("adventure_fast_battle_execute", false, true);
        let (verdict, _, taps) =
            tap_and_verify(&driver, &action, action.target, &a, None, 1, 2_000)
                .await
                .unwrap();
        assert!(matches!(verdict, TapVerdict::Failed(_)));
        assert_eq!(taps, 1);
    }

    #[tokio::test]
    async fn verified_tap_fails_a_step_whose_page_never_loads() {
        let a = synthetic_mm_lobby_frame(false);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-slowpage",
            "MM Slow Page",
            vec![loading_page_frame()],
            true,
        )
        .unwrap();
        let action = tap_action("nav_guild", true, false);
        let (verdict, _, taps) = tap_and_verify(&driver, &action, action.target, &a, None, 5, 150)
            .await
            .unwrap();
        match verdict {
            TapVerdict::Failed(reason) => assert!(reason.contains("未載入完成"), "{reason}"),
            _ => panic!("a page stuck on Loading must fail the step"),
        }
        assert_eq!(taps, 1);
    }

    #[tokio::test]
    async fn verified_live_run_aborts_after_two_consecutive_failed_stages() {
        // MM-01 / MM-02: taps that never change the screen must not be reported as a completed run.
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
        // Far fewer than the full 70-tap plan: two failed stages, then abort. The first two stages
        // are on the adventure page; the page gate refuses their map taps on this lobby frame, so
        // each stage spends only its nav tap (before the gate, 3 taps each went to the lobby).
        let taps = driver.recorded_inputs().len();
        assert!((2..=16).contains(&taps), "unexpected tap count {taps}");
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
        // Every tap flips between two pages, so every step has a visible effect.
        let driver = MockReplayDriver::from_frames(
            "mock://mm-effect-run",
            "MM Effect Run",
            vec![synthetic_mm_lobby_frame(false), recolored_lobby_frame()],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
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
        assert!(res.stages.iter().all(|s| s.status != "FAILED_NO_EFFECT"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// RGBA of an embedded template PNG.
    fn template_rgba(name: &str) -> RgbaFrame {
        let bytes: &[u8] = match name {
            "sweep" => include_bytes!("../assets/mm_templates/sweep.png") as &[u8],
            "claim_gift_all" => {
                include_bytes!("../assets/mm_templates/claim_gift_all.png") as &[u8]
            }
            "claim_all" => include_bytes!("../assets/mm_templates/claim_all.png") as &[u8],
            "need" => include_bytes!("../assets/mm_templates/need.png") as &[u8],
            "cancel" => include_bytes!("../assets/mm_templates/cancel.png") as &[u8],
            other => panic!("no test bytes for {other}"),
        };
        core_hal::decode_png_bytes_to_rgba(bytes, 0).unwrap()
    }

    fn paste_template(frame: &mut RgbaFrame, name: &str, x: u32, y: u32) {
        let t = template_rgba(name);
        for ty in 0..t.height {
            for tx in 0..t.width {
                let s = ((ty * t.width + tx) * 4) as usize;
                let d = (((y + ty) * frame.width + x + tx) * 4) as usize;
                frame.data[d..d + 4].copy_from_slice(&t.data[s..s + 4]);
            }
        }
    }

    #[test]
    fn every_mapped_anchor_has_a_loaded_template_and_navigation_anchors_have_none() {
        for key in [
            "gift_claim_all",
            "fountain_claim_all",
            "friends_send_receive_all",
            "missions_claim_all",
            "guild_raid_sweep",
            "guild_raid_sweep_confirm",
            "tower_sweep",
            "stage_sweep",
            "adventure_fast_battle_execute",
            "arena_challenge_open",
            "arena_battle_start",
            "dialog_cancel",
            "dialog_close",
        ] {
            let (tpl, _, _) = button_template_for(key).unwrap_or_else(|| panic!("{key} unmapped"));
            assert!(
                mm_template(tpl).is_some(),
                "template `{tpl}` for `{key}` missing"
            );
        }
        for key in [
            "nav_lobby",
            "lobby_gift_box",
            "tower_floor_below",
            "reward_dismiss_tap",
        ] {
            assert!(
                button_template_for(key).is_none(),
                "{key} must stay a fixed anchor"
            );
        }
        assert!(is_blind_tap("arena_battle_start") && !is_blind_tap("tower_sweep"));
    }

    #[test]
    fn button_is_located_where_it_really_is_and_skipped_when_absent() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let action = tap_action("tower_sweep", false, true);
        // The label sits ~60px left and ~10px below the estimated anchor centre (1638, 895).
        let mut frame = RgbaFrame::solid(1920, 1080, [150, 148, 146, 255], 0);
        paste_template(&mut frame, "sweep", 1520, 877);
        match resolve_button(&action, &profile, &frame) {
            LiveTarget::Tap { point, button } => {
                assert!((point.x - 1580.0).abs() <= 2.0 && (point.y - 905.0).abs() <= 2.0);
                assert!(button.is_some());
            }
            LiveTarget::Skip => panic!("a button on screen must be found"),
        }
        let empty = RgbaFrame::solid(1920, 1080, [150, 148, 146, 255], 0);
        assert!(matches!(
            resolve_button(&action, &profile, &empty),
            LiveTarget::Skip
        ));
        // Anchors without a template keep their estimated centre.
        let nav = tap_action("nav_lobby", true, false);
        assert!(matches!(
            resolve_button(&nav, &profile, &empty),
            LiveTarget::Tap { button: None, .. }
        ));
    }

    #[tokio::test]
    async fn a_late_button_is_waited_for_and_a_missing_one_is_skipped_after_the_wait() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let action = tap_action("tower_sweep", false, true);
        let empty = synthetic_mm_lobby_frame(false);
        let mut with_button = empty.clone();
        paste_template(&mut with_button, "sweep", 1520, 877);

        // Not on the first look (the panel is still empty), there on the third capture.
        let driver = MockReplayDriver::from_frames(
            "mock://mm-late",
            "MM Late Button",
            vec![empty.clone(), empty.clone(), with_button],
            false,
        )
        .unwrap();
        let (found, newer) =
            resolve_button_waiting(&driver, &action, &profile, &empty, None, 5_000)
                .await
                .unwrap();
        assert!(matches!(found, LiveTarget::Tap { .. }));
        assert!(
            newer.is_some(),
            "the frame the button was found on is handed back"
        );

        // Never there: skipped once the wait is over, with the newest frame for the evidence shot.
        let never = MockReplayDriver::from_frames(
            "mock://mm-never-button",
            "MM Never Button",
            vec![empty.clone()],
            true,
        )
        .unwrap();
        let (found, newer) = resolve_button_waiting(&never, &action, &profile, &empty, None, 100)
            .await
            .unwrap();
        assert!(matches!(found, LiveTarget::Skip));
        assert!(newer.is_some());

        // No wait budget: looks once and never captures (this driver has no frame left to give).
        let spent = MockReplayDriver::from_frames(
            "mock://mm-spent",
            "MM Spent",
            vec![empty.clone()],
            false,
        )
        .unwrap();
        spent.capture_rgba_frame().await.unwrap();
        let (found, newer) = resolve_button_waiting(&spent, &action, &profile, &empty, None, 0)
            .await
            .unwrap();
        assert!(matches!(found, LiveTarget::Skip) && newer.is_none());
    }

    #[tokio::test]
    async fn the_friends_claim_is_pressed_although_it_is_a_grey_stone_button() {
        // rc.49 skipped this step silently: the colour probe took the grey stone button for a
        // disabled one. A label found by template is on screen and is pressed.
        let (ledger, dir) = temp_ledger("friends-claim");
        mark_calibrated(&ledger);
        let mut friends_page = recolored_lobby_frame();
        paste_template(&mut friends_page, "claim_gift_all", 1556, 868); // label centre (1676, 896)
        let driver = MockReplayDriver::from_frames(
            "mock://mm-friends",
            "MM Friends",
            vec![
                synthetic_mm_lobby_frame(false),
                synthetic_mm_lobby_frame(false),
                friends_page,
                synthetic_mm_lobby_frame(false),
                recolored_lobby_frame(),
                synthetic_mm_lobby_frame(false),
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["friend_points".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("the friends stage must run");
        assert_eq!(res.stages[0].status, "COMPLETED", "{:?}", res.stages[0]);
        let taps = driver.recorded_inputs();
        let pressed = (0..taps.len())
            .map(|i| tap_logical(&driver, i))
            .any(|(x, y)| (x - 1676.0).abs() <= 12.0 && (y - 896.0).abs() <= 12.0);
        assert!(pressed, "全部領取/贈送 was never tapped: {taps:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_spent_gift_box_completes_empty_instead_of_failing_the_stage() {
        // rc.50 run 2: everything in the gift box was already claimed, 「全部領取」 sat there dim,
        // the tap changed nothing and the stage failed twice — which aborted the whole run. A dim
        // gold button now ends the stage as COMPLETED_EMPTY before any tap on it.
        let (ledger, dir) = temp_ledger("gift-empty");
        mark_calibrated(&ledger);
        let mut gift_page = recolored_lobby_frame();
        paste_template(&mut gift_page, "claim_all", 1528, 837); // label centre (1638, 867)
        dim_region(&mut gift_page, 1528, 837, 220, 60);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-gift-empty",
            "MM Gift Empty",
            vec![
                synthetic_mm_lobby_frame(false),
                synthetic_mm_lobby_frame(false),
                gift_page.clone(),
                gift_page,
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("a spent gift box is not an error");
        assert_eq!(
            res.stages[0].status, "COMPLETED_EMPTY",
            "{:?}",
            res.stages[0]
        );
        assert!(
            res.stages[0].detail.contains("無可領取"),
            "{:?}",
            res.stages[0]
        );
        assert_eq!(res.completed_stages, 1);
        let n = driver.recorded_inputs().len();
        let claim_pressed = (0..n)
            .map(|i| tap_logical(&driver, i))
            .any(|(x, y)| (x - 1638.0).abs() <= 60.0 && (y - 867.0).abs() <= 40.0);
        assert!(!claim_pressed, "the dim 全部領取 must not be tapped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn paint_rect(frame: &mut RgbaFrame, x: u32, y: u32, w: u32, h: u32, rgb: [u8; 4]) {
        for yy in y..(y + h).min(frame.height) {
            for xx in x..(x + w).min(frame.width) {
                let i = ((yy * frame.width + xx) * 4) as usize;
                frame.data[i..i + 4].copy_from_slice(&rgb);
            }
        }
    }

    #[test]
    fn the_gold_scan_finds_the_claimable_tier_and_ignores_dim_ones() {
        // 世界獎勵: tiers are rows, only some hold a gold 領取. The scan returns the topmost gold
        // button's centre; a list of spent (dim) buttons yields nothing.
        let (search, w, h) = gold_scan_for("world_reward_claim").expect("scan anchor");
        let mut list = RgbaFrame::solid(1920, 1080, [200, 196, 188, 255], 0);
        paint_rect(&mut list, 1363, 395, 200, 64, [110, 108, 104, 255]); // 已領取 (dim)
        paint_rect(&mut list, 1363, 755, 200, 64, [100, 76, 56, 255]); // 未達標 (dim brown)
        assert!(locate_gold_button(&list, search, w, h).is_none());

        paint_rect(&mut list, 1363, 575, 200, 64, [212, 178, 92, 255]); // 可領取 (gold)
        let found = locate_gold_button(&list, search, w, h).expect("gold tier must be found");
        let (cx, cy) = (found.x + found.width / 2.0, found.y + found.height / 2.0);
        assert!(
            (cx - 1463.0).abs() <= 30.0 && (cy - 607.0).abs() <= 24.0,
            "centre ({cx},{cy})"
        );

        // Two gold tiers: the topmost one first (the list reflows after each claim).
        paint_rect(&mut list, 1363, 755, 200, 64, [212, 178, 92, 255]);
        let first = locate_gold_button(&list, search, w, h).unwrap();
        assert!(first.y + first.height / 2.0 < 700.0);
    }

    /// The adventure map with the 報酬領取提示 popup open: a recoloured page whose 「領取」 button
    /// (`idle_reward_claim`) is painted in `claim_rgb`.
    /// The `系統錯誤` dialog: grey scene, ivory card, a single stone 關閉 button in the middle,
    /// text (stripes) in the title and button bands, flat ivory flanks.
    fn synthetic_system_error_frame() -> RgbaFrame {
        let mut f = synthetic_mm_lobby_frame(false);
        paint_rect(&mut f, 0, 0, 1920, 1080, [120, 116, 116, 255]);
        paint_rect(&mut f, 500, 330, 920, 420, [250, 249, 244, 255]);
        for k in 0..40u32 {
            paint_rect(&mut f, 760 + k * 10, 350, 4, 60, [60, 50, 45, 255]);
        }
        for k in 0..22u32 {
            paint_rect(&mut f, 850 + k * 10, 640, 4, 56, [140, 140, 140, 255]);
        }
        f
    }

    fn synthetic_title_frame() -> RgbaFrame {
        let mut f = synthetic_mm_lobby_frame(false);
        paint_rect(&mut f, 0, 0, 1920, 1080, [150, 100, 170, 255]);
        f
    }

    #[test]
    fn the_connection_lost_dialog_and_the_title_screen_are_recognised_and_nothing_else_is() {
        assert_eq!(
            detect_session_loss(&synthetic_system_error_frame()),
            Some(SessionLoss::ErrorDialog)
        );
        assert_eq!(
            detect_session_loss(&synthetic_title_frame()),
            Some(SessionLoss::TitleScreen)
        );
        assert_eq!(detect_session_loss(&synthetic_mm_lobby_frame(false)), None);
        assert_eq!(detect_session_loss(&recolored_lobby_frame()), None);
        // A two-button dialog on the same card (取消 / 確認 flanking the middle) is not the error
        // dialog: its flanks are stone buttons, not flat ivory.
        let mut two = synthetic_system_error_frame();
        paint_rect(&mut two, 690, 640, 160, 56, [150, 150, 150, 255]);
        paint_rect(&mut two, 1070, 640, 160, 56, [150, 150, 150, 255]);
        assert_eq!(detect_session_loss(&two), None);
    }

    #[test]
    fn the_mission_row_scan_finds_the_first_claimable_row_only() {
        let (search, w, h) = gold_scan_for("missions_claim_row").expect("scan anchor");
        assert!(gold_claim_anchors().contains(&"missions_claim_row"));
        let mut list = RgbaFrame::solid(1920, 1080, [200, 196, 188, 255], 0);
        // 前往 (stone), 已領取 (dim) rows: nothing to claim.
        paint_rect(&mut list, 1522, 490, 200, 58, [130, 140, 150, 255]);
        paint_rect(&mut list, 1522, 650, 200, 58, [110, 108, 104, 255]);
        assert!(locate_gold_button(&list, search, w, h).is_none());
        // A gold 領取 on the first row is found at its centre (1622, 379).
        paint_rect(&mut list, 1522, 350, 200, 58, [212, 178, 92, 255]);
        let found = locate_gold_button(&list, search, w, h).expect("gold row");
        let (cx, cy) = (found.x + found.width / 2.0, found.y + found.height / 2.0);
        assert!(
            (cx - 1622.0).abs() <= 30.0 && (cy - 379.0).abs() <= 24.0,
            "centre ({cx},{cy})"
        );
    }

    #[tokio::test]
    async fn a_lost_connection_is_logged_back_in_and_the_stage_is_retried() {
        // rc.55 live run: the game threw `系統錯誤 代碼 3`, fell back to its title screen, and the
        // runner kept tapping the wrong pages. Now: close the dialog, tap TAP TO START, wait for the
        // game, then run the interrupted stage again.
        let (ledger, dir) = temp_ledger("session-loss");
        mark_calibrated(&ledger);
        let mut friends_page = recolored_lobby_frame();
        paste_template(&mut friends_page, "claim_gift_all", 1556, 868);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-session-loss",
            "MM Session Loss",
            vec![
                synthetic_mm_lobby_frame(false), // 0: initial
                synthetic_system_error_frame(),  // 1: after nav_lobby the connection is lost
                synthetic_title_frame(),         // 2: after closing the dialog
                synthetic_mm_lobby_frame(false), // 3: after TAP TO START
                synthetic_mm_lobby_frame(false), // 4: retry, nav_lobby
                friends_page,                    // 5: lobby_friends
                synthetic_mm_lobby_frame(false), // 6: claim
                recolored_lobby_frame(),         // 7: dismiss
                synthetic_mm_lobby_frame(false), // 8: back
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["friend_points".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("the run must survive a lost connection");
        assert!(
            res.stages.iter().any(|s| s.status == "RECONNECTED"),
            "{:?}",
            res.stages
        );
        let last = res.stages.last().unwrap();
        assert_eq!(last.status, "COMPLETED", "{last:?}");
        assert_eq!(res.completed_stages, 1);
        let (x1, y1) = tap_logical(&driver, 1);
        assert!(
            (x1 - 960.0).abs() <= 12.0 && (y1 - 676.0).abs() <= 12.0,
            "the dialog 關閉 was not tapped: ({x1},{y1})"
        );
        let (x2, y2) = tap_logical(&driver, 2);
        assert!(
            (x2 - 960.0).abs() <= 12.0 && (y2 - 960.0).abs() <= 12.0,
            "TAP TO START was not tapped: ({x2},{y2})"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn idle_popup_frame(claim_rgb: [u8; 4]) -> RgbaFrame {
        let mut frame = recolored_lobby_frame();
        paint_rect(&mut frame, 830, 900, 260, 74, claim_rgb);
        frame
    }

    /// The adventure page as the classifier sees it: the recoloured lobby (so the nav tap visibly
    /// changes the screen) with the warm glow on the adventure slot instead of the lobby slot.
    fn synthetic_mm_adventure_frame() -> RgbaFrame {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let mut frame = recolored_lobby_frame();
        let lobby = profile.anchors["nav_lobby"];
        for y in (lobby.y as u32)..((lobby.y + lobby.height) as u32) {
            for x in (lobby.x as u32)..((lobby.x + lobby.width) as u32) {
                let shade = if (x / 10) % 2 == 0 { 92 } else { 40 };
                let idx = ((y * frame.width + x) * 4) as usize;
                frame.data[idx..idx + 4].copy_from_slice(&[shade, shade, shade + 10, 255]);
            }
        }
        let adv = profile.anchors["nav_adventure"];
        paint_rect(
            &mut frame,
            adv.x as u32,
            adv.y as u32,
            adv.width as u32,
            adv.height as u32,
            [235, 200, 120, 255],
        );
        frame
    }

    #[test]
    fn the_synthetic_adventure_page_is_classified_as_adventure() {
        let profile = MmAnchorProfile::default_global_zh_tw();
        let adv = synthetic_mm_adventure_frame();
        let diag = inspect_mm_frame(&adv.data, adv.width, adv.height, &profile);
        assert_eq!(diag.screen_state, MmScreenState::Adventure);
        let lobby = recolored_lobby_frame();
        let diag = inspect_mm_frame(&lobby.data, lobby.width, lobby.height, &profile);
        assert_eq!(diag.screen_state, MmScreenState::Lobby);
    }

    #[tokio::test]
    async fn adventure_steps_never_tap_while_the_lobby_is_still_on_screen() {
        // rc.63: the nav tap to the adventure page did not land, and the fast-battle opener —
        // which sits on the lobby 「任務」 button — opened the missions modal instead.
        let (ledger, dir) = temp_ledger("adventure-gate");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-adventure-gate",
            "MM Adventure Gate",
            vec![
                synthetic_mm_lobby_frame(false),
                recolored_lobby_frame(),
                synthetic_mm_lobby_frame(false),
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["free_fast_battle".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("a single refused stage does not abort the run");
        let stage = &res.stages[0];
        assert_eq!(stage.status, "FAILED_NO_EFFECT", "{stage:?}");
        assert!(stage.detail.contains("不在冒險頁"), "{}", stage.detail);
        let missions = MmAnchorProfile::default_global_zh_tw()
            .anchor_center("adventure_fast_battle_open")
            .expect("anchor");
        for i in 0..driver.recorded_inputs().len() {
            let (x, y) = tap_logical(&driver, i);
            assert!(
                (x - missions.x).abs() > 40.0 || (y - missions.y).abs() > 40.0,
                "the fast-battle opener was tapped on the lobby: ({x},{y})"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn run_idle_reward(claim_rgb: [u8; 4]) -> (MmDailyHarvestResult, Vec<(f32, f32)>) {
        let (ledger, dir) = temp_ledger("idle-reward");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-idle",
            "MM Idle Reward",
            vec![
                synthetic_mm_lobby_frame(false),
                synthetic_mm_adventure_frame(),
                idle_popup_frame(claim_rgb),
                synthetic_mm_lobby_frame(false),
            ],
            true,
        )
        .unwrap()
        .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["auto_battle_claim".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("the idle reward stage must run");
        let taps = (0..driver.recorded_inputs().len())
            .map(|i| tap_logical(&driver, i))
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        (res, taps)
    }

    #[tokio::test]
    async fn the_idle_reward_is_claimed_when_its_button_is_gold() {
        let (res, taps) = run_idle_reward([212, 178, 92, 255]).await;
        assert_eq!(res.stages[0].status, "COMPLETED", "{:?}", res.stages[0]);
        assert!(
            taps.iter()
                .any(|(x, y)| (x - 960.0).abs() <= 20.0 && (y - 940.0).abs() <= 20.0),
            "the gold 領取 was never tapped: {taps:?}"
        );
    }

    #[tokio::test]
    async fn a_spent_idle_reward_completes_empty_without_tapping_the_button() {
        let (res, taps) = run_idle_reward([100, 76, 56, 255]).await;
        assert_eq!(
            res.stages[0].status, "COMPLETED_EMPTY",
            "{:?}",
            res.stages[0]
        );
        assert!(
            !taps
                .iter()
                .any(|(x, y)| (x - 960.0).abs() <= 20.0 && (y - 940.0).abs() <= 20.0),
            "a dim 領取 must not be tapped: {taps:?}"
        );
    }

    #[test]
    fn dependent_confirm_steps_are_exactly_the_blind_dialog_confirmations() {
        for key in [
            "stage_sweep_confirm",
            "cave_skip_confirm",
            "fountain_auto_dispatch",
            "tower_sweep_confirm",
            "guild_raid_sweep_confirm",
        ] {
            assert!(needs_previous_effect(key), "{key}");
        }
        // Ordinary steps are never gated on the one before them.
        for key in [
            "nav_lobby",
            "stage_sweep",
            "idle_reward_claim",
            "back_button",
        ] {
            assert!(!needs_previous_effect(key), "{key}");
        }
    }

    fn paste_png(frame: &mut RgbaFrame, png: &[u8], x: u32, y: u32) {
        let t = core_hal::decode_png_bytes_to_rgba(png, 0).unwrap();
        for ty in 0..t.height {
            for tx in 0..t.width {
                let s = ((ty * t.width + tx) * 4) as usize;
                let d = (((y + ty) * frame.width + x + tx) * 4) as usize;
                frame.data[d..d + 4].copy_from_slice(&t.data[s..s + 4]);
            }
        }
    }

    fn guild_hub_frame() -> RgbaFrame {
        let mut frame = synthetic_mm_lobby_frame(false);
        paste_png(
            &mut frame,
            include_bytes!("../../../plugins/game-mementomori/assets/mm_scene/guild_hub_title.png"),
            265,
            10,
        );
        frame
    }

    /// The first boss's page is the one with a pending second boss. The two bosses get different
    /// backgrounds (as do the pages around them) so that every tap has a visible effect.
    fn guild_raid_frame(sweep_lit: bool, second_boss_pending: bool) -> RgbaFrame {
        let mut frame = if second_boss_pending {
            recolored_lobby_frame()
        } else {
            synthetic_mm_lobby_frame(false)
        };
        paste_png(
            &mut frame,
            include_bytes!(
                "../../../plugins/game-mementomori/assets/mm_scene/guild_raid_title.png"
            ),
            132,
            12,
        );
        let button: &[u8] = if sweep_lit {
            include_bytes!(
                "../../../plugins/game-mementomori/tests/fixtures/guild_raid/sweep_lit.png"
            )
        } else {
            include_bytes!(
                "../../../plugins/game-mementomori/tests/fixtures/guild_raid/sweep_spent.png"
            )
        };
        paste_png(&mut frame, button, 1258, 856);
        if second_boss_pending {
            paste_png(
                &mut frame,
                include_bytes!(
                    "../../../plugins/game-mementomori/tests/fixtures/guild_raid/next_boss_arrow.png"
                ),
                1836,
                470,
            );
        }
        frame
    }

    fn guild_confirm_frame() -> RgbaFrame {
        let mut frame = synthetic_mm_lobby_frame(false);
        paste_png(
            &mut frame,
            include_bytes!(
                "../../../plugins/game-mementomori/tests/fixtures/guild_raid/confirm_sweep.png"
            ),
            986,
            703,
        );
        frame
    }

    async fn run_guild_stage(frames: Vec<RgbaFrame>) -> (MmDailyHarvestResult, Vec<(f32, f32)>) {
        let (ledger, dir) = temp_ledger("guild-raid");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames("mock://mm-guild", "MM Guild", frames, true)
            .unwrap()
            .with_advance_on_tap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["guild_checkin_and_raid".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("the guild stage must not error");
        let taps = (0..driver.recorded_inputs().len())
            .map(|i| tap_logical(&driver, i))
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        (res, taps)
    }

    fn near(tap: &(f32, f32), x: f32, y: f32) -> bool {
        (tap.0 - x).abs() <= 25.0 && (tap.1 - y).abs() <= 25.0
    }

    #[tokio::test]
    async fn guild_raid_sweeps_are_confirmed_and_a_spent_boss_is_left_alone() {
        let (res, taps) = run_guild_stage(vec![
            guild_hub_frame(),              // 0: nav_guild
            guild_hub_frame(),              // 1: raid entry
            guild_raid_frame(true, true),   // 2: sweep 1
            guild_confirm_frame(),          // 3: confirm 1
            guild_raid_frame(true, true),   // 4: dismiss
            guild_raid_frame(true, true),   // 5: sweep 2
            guild_confirm_frame(),          // 6: confirm 2
            guild_raid_frame(false, true),  // 7: dismiss
            guild_raid_frame(false, true),  // 8: next boss
            guild_raid_frame(false, false), // 9: greyed, nothing to sweep
            guild_hub_frame(),              // 10: after back
        ])
        .await;
        let sweeps = taps.iter().filter(|t| near(t, 1389.0, 895.0)).count();
        let confirms = taps.iter().filter(|t| near(t, 1118.0, 742.0)).count();
        let switches = taps.iter().filter(|t| near(t, 1871.0, 540.0)).count();
        assert_eq!((sweeps, confirms, switches), (2, 2, 1), "{taps:?} {res:?}");
        // `挑戰` (right of the sweep button) is never touched.
        assert!(!taps.iter().any(|t| near(t, 1670.0, 895.0)), "{taps:?}");
        assert_eq!(res.completed_stages, 1, "{res:?}");
        // The first boss was swept, so only the second one is reported, with its page.
        let notices = &res.stages[0].notices;
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].message.contains("第 2 個頭目"), "{notices:?}");
        assert!(notices[0].screenshot_path.is_some(), "{notices:?}");
    }

    #[tokio::test]
    async fn guild_raid_bosses_that_cannot_be_swept_are_each_reported() {
        let (res, taps) = run_guild_stage(vec![
            guild_hub_frame(),              // 0: nav_guild
            guild_hub_frame(),              // 1: raid entry
            guild_raid_frame(false, true),  // 2: boss 1 greyed, on to boss 2
            guild_raid_frame(false, false), // 3: boss 2 greyed, back
            guild_hub_frame(),              // 4: after back
        ])
        .await;
        assert!(!taps.iter().any(|t| near(t, 1389.0, 895.0)), "{taps:?}");
        let messages: Vec<&str> = res.stages[0]
            .notices
            .iter()
            .map(|n| n.message.as_str())
            .collect();
        assert_eq!(messages.len(), 2, "{messages:?} {res:?}");
        assert!(messages[0].contains("第 1 個頭目"), "{messages:?}");
        assert!(messages[1].contains("第 2 個頭目"), "{messages:?}");
    }

    #[tokio::test]
    async fn guild_raid_entry_is_not_tapped_when_the_hub_never_loads() {
        let (res, taps) = run_guild_stage(vec![synthetic_mm_lobby_frame(false)]).await;
        // Only the navigation to the guild page went out.
        assert!(!taps.iter().any(|t| near(t, 1160.0, 675.0)), "{taps:?}");
        assert_eq!(res.completed_stages, 0, "{res:?}");
    }

    #[tokio::test]
    async fn a_sweep_confirm_is_not_pressed_when_the_stage_popup_never_opened() {
        // Pressing the confirm anchor over the bare adventure map would tap whatever is behind the
        // missing popup (a map node). With no 「掃蕩」 label on screen (the popup is not
        // open) the sweep step is skipped, and the confirm that depends on it must be skipped
        // too instead of being tapped blind.
        let (ledger, dir) = temp_ledger("sweep-no-popup");
        mark_calibrated(&ledger);
        let driver = MockReplayDriver::from_frames(
            "mock://mm-sweep-no-popup",
            "MM Sweep No Popup",
            vec![synthetic_mm_lobby_frame(false)],
            true,
        )
        .unwrap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["stage_sweep".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("a missing popup is a skip, not an error");
        assert!(
            res.stages[0].detail.contains("確認視窗未出現"),
            "{:?}",
            res.stages[0]
        );
        let confirm = (1116.0, 700.0);
        let pressed = (0..driver.recorded_inputs().len())
            .map(|i| tap_logical(&driver, i))
            .any(|(x, y)| (x - confirm.0).abs() <= 25.0 && (y - confirm.1).abs() <= 25.0);
        assert!(!pressed, "the confirm anchor was tapped blind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_open_gift_box_is_closed_with_the_bottom_close_never_the_help_icon() {
        // The gift box's top-right icon is 「？」 (opens the 指南 page). Preflight used the shared
        // top-right `modal_close` there; it must press the stone 「關閉」 at the bottom centre.
        let (ledger, dir) = temp_ledger("gift-preflight");
        mark_calibrated(&ledger);
        let driver = ScriptedMmDriver::new(vec![
            synthetic_mm_gift_box_modal_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
            synthetic_mm_lobby_frame(false),
            recolored_lobby_frame(),
        ]);
        let res = run_mm_daily_harvest_with_driver(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
        )
        .await
        .expect("preflight must clear the open gift box");
        assert_eq!(res.initial_screen_state, "gift_box_modal");
        let taps = driver.taps();
        assert!(!taps.is_empty(), "nothing was tapped");
        let (x0, y0) = taps[0];
        assert!(
            (x0 - 959.0).abs() <= 25.0 && (y0 - 960.0).abs() <= 25.0,
            "first tap must be the bottom 關閉, got ({x0},{y0})"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn paid_confirmation_dialog_is_cancelled_and_never_confirmed() {
        // The game shows `需要 N` (N != 0) + 取消/確定 before anything costs gems. The run must
        // press 取消 only, spend nothing, and carry on instead of failing.
        let (ledger, dir) = temp_ledger("gem");
        mark_calibrated(&ledger);
        let mut frame = synthetic_mm_lobby_frame(false);
        paste_template(&mut frame, "need", 628, 597); // label only: no `0` in the first-digit slot
        paste_template(&mut frame, "cancel", 745, 794); // 取消 centred at (805, 822)
        let driver =
            MockReplayDriver::from_frames("mock://mm-gem", "MM Gem", vec![frame], true).unwrap();
        let res = run_mm_daily_harvest_checked(
            &driver,
            &live_params(vec!["gift_box_claim".into()]),
            &ledger,
            None,
            |_, _| {},
            true,
        )
        .await
        .expect("a gem dialog is blocked, not a failure");
        assert_eq!(res.stages[0].status, "BLOCKED_GEM_COST");
        assert_eq!(res.diamond_guard_blocks, 1);
        let taps = driver.recorded_inputs();
        assert_eq!(taps.len(), 1, "only 取消 may be tapped: {taps:?}");
        match &taps[0] {
            core_hal::RecordedInput::Tap { logical, .. } => {
                assert!((logical.x - 805.0).abs() <= 8.0 && (logical.y - 822.0).abs() <= 8.0);
            }
            other => panic!("unexpected input {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
