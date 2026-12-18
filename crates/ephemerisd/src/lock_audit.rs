//! Read-only lock audit: cross-checks the ledger's lock flags against the in-game `灵基变还` page.
//!
//! The sell page lists every **unlocked** card first, followed by every locked one, and draws a
//! padlock outside the left frame edge of locked cards. The audit drags the list from its top until a
//! full padlocked row appears, identifies each unlocked card, and compares the per-`asset_id` counts
//! with the unlocked rows of the latest completed ledger snapshot.
//!
//! Safety invariants:
//! 1. **Drag only**: the only device input is a vertical `swipe` over the grid. On this page a tap on
//!    a card selects it for sale and `决定` sells the selection, so nothing here ever taps.
//! 2. **Fail closed**: the run aborts unless every frame is recognised as the sell page, and it never
//!    touches the ledger.
//! 3. **Same recognition gates as the warehouse scan**: no threshold is relaxed; a card that does not
//!    pass is reported as unknown and the audit result is marked inconclusive.

use crate::live_runner::{
    auto_discover_default_ephpack, LoadedFeaturePack, MICRO_SHIFT_RETRY_OFFSETS,
};
use crate::runtime_log::{log_error, log_info};
use anyhow::{bail, Context, Result};
use core_hal::{open_live_driver, DeviceDriver, RgbaFrame, SwipeOptions, ViewportCalibrator};
use core_ipc::{InventoryLockAuditParams, InventoryLockAuditResult, LockAuditItemDto};
use core_ledger::LedgerStore;
use core_vision::{
    check_card_frame_presence, compute_center_dhash64, crop_and_resize_rgba,
    detect_fgo_screen_state, detect_return_shop_padlock, estimate_scrollbar_thumb_y_at_x,
    estimate_vertical_shift, extract_center_embedding_128, layout_return_shop_cards,
    return_shop_active_tab, return_shop_card_index, FgoUiScreenState, MatchDecision,
    ReturnShopGeometry, ReturnShopTab, CARD_NORM_HEIGHT, CARD_NORM_WIDTH, MIN_SIMILARITY_MARGIN,
    MIN_SIMILARITY_THRESHOLD, RETURN_SHOP_COLS, RETURN_SHOP_GEOMETRY, RETURN_SHOP_SCROLLBAR_X,
    RETURN_SHOP_THUMB_AT_END_MIN_Y, RETURN_SHOP_THUMB_AT_TOP_MAX_Y, SCROLL_END_HOLD_MS,
};
use ephemeris_plugin_sdk::{AssetRecord, LogicalPoint, LogicalRect};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Drag distance per step (logical px): about 1.4 card rows, so consecutive frames always overlap by
/// at least one full row and no card is skipped.
const DRAG_PX: f32 = 430.0;
/// Largest scroll distance a single step may report (the drag plus Unity's elastic overscroll).
const MAX_SHIFT_PX: u32 = 620;
/// A frame pair whose best alignment is no better than this is not trusted (list still moving or an
/// unexpected screen change). Live steps measured `3–9`.
const MAX_ALIGN_DIFF: f32 = 14.0;
/// A drag that moved the list less than this did not move it (frame noise and elastic overscroll
/// settle within a few pixels; a real drag moves 385-459).
const STILL_PX: u32 = 8;
/// Downward drags allowed while bringing the list back to its first row (about 560 px each).
const MAX_RESET_DRAGS: u32 = 80;
/// Consecutive drags that may leave the list unmoved (away from its end) before the run is aborted.
const MAX_STALLED_DRAGS: u32 = 3;
/// Hard cap on drag steps regardless of `params.max_steps`.
const MAX_STEPS_CAP: u32 = 200;
/// Row-phase correction search window (logical px) used to stop per-step rounding from drifting.
const PHASE_SEARCH_PX: i32 = 8;

/// One card of the sell page as seen by the audit.
#[derive(Debug, Clone)]
struct SeenCard {
    index: usize,
    locked: bool,
    /// Empty grid slot after the last card of the list (neither locked nor unlocked).
    empty: bool,
    /// Unlocked enhancement material (`exp:*` / `fou:*`) seen on the `servant` tab and excluded
    /// from the servant-only ledger comparison.
    skipped_material: bool,
    asset_id: Option<String>,
}

/// Outcome of looking at one card without a padlock.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Identified {
    /// Background of an unused grid slot (the last row is rarely full).
    Empty,
    /// A real card that did not pass the recognition gates.
    Unknown,
    Card(String),
}

/// Index of the first row whose five cards are all padlocked, if one has been seen.
///
/// The boundary between unlocked and locked cards usually falls in the middle of a row, so this
/// looks for any fully padlocked row rather than the first row that holds a padlock.
fn first_fully_locked_row(seen: &BTreeMap<usize, SeenCard>) -> Option<usize> {
    let rows: std::collections::BTreeSet<usize> =
        seen.keys().map(|i| i / RETURN_SHOP_COLS).collect();
    rows.into_iter().find(|&row| {
        (0..RETURN_SHOP_COLS).all(|c| {
            seen.get(&(row * RETURN_SHOP_COLS + c))
                .is_some_and(|card| card.locked)
        })
    })
}

/// Opens the device and runs the lock audit. See [`run_lock_audit_with_driver`].
pub async fn run_live_lock_audit<F>(
    params: &InventoryLockAuditParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    mut on_progress: F,
) -> Result<InventoryLockAuditResult>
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
        .context("lock audit requires a verified .ephpack feature pack")?;

    run_lock_audit_with_driver(
        opened.driver.as_ref(),
        pack,
        params,
        ledger,
        cancel_rx,
        &mut on_progress,
    )
    .await
}

async fn capture_norm(driver: &dyn DeviceDriver) -> Result<RgbaFrame> {
    let frame = driver.capture_rgba_frame().await?;
    let cal = ViewportCalibrator::calibrate_frame(&frame)?;
    Ok(ViewportCalibrator::normalize_frame_to_1080p(
        &frame,
        &cal.transform,
    )?)
}

/// The grid-centre x used for drags. The 35 px gutter between card columns 1 and 2 is used rather
/// than the middle of a card so a drag never starts on a card.
fn drag_x() -> f32 {
    662.0
}

/// Drags the list upward (towards later rows) by [`DRAG_PX`]. With [`drag_down`], the only device
/// input the audit performs.
async fn drag_up(driver: &dyn DeviceDriver) -> Result<()> {
    driver
        .swipe(
            LogicalPoint::new(drag_x(), 860.0),
            LogicalPoint::new(drag_x(), 860.0 - DRAG_PX),
            SwipeOptions {
                duration_ms: 480,
                end_hold_ms: SCROLL_END_HOLD_MS,
                steps: 24,
            },
        )
        .await?;
    Ok(())
}

/// Drags the list downward (towards the first row).
async fn drag_down(driver: &dyn DeviceDriver) -> Result<()> {
    driver
        .swipe(
            LogicalPoint::new(drag_x(), 340.0),
            LogicalPoint::new(drag_x(), 900.0),
            SwipeOptions {
                duration_ms: 400,
                end_hold_ms: SCROLL_END_HOLD_MS,
                steps: 20,
            },
        )
        .await?;
    Ok(())
}

fn require_return_shop(norm: &RgbaFrame) -> Result<()> {
    match detect_fgo_screen_state(&norm.data, norm.width, norm.height) {
        FgoUiScreenState::ReturnShop => Ok(()),
        _ => bail!("lock audit left the 灵基变还 page; aborted without touching anything further"),
    }
}

fn thumb_at_top(norm: &RgbaFrame) -> bool {
    estimate_scrollbar_thumb_y_at_x(&norm.data, norm.width, norm.height, RETURN_SHOP_SCROLLBAR_X)
        .is_none_or(|y| y <= RETURN_SHOP_THUMB_AT_TOP_MAX_Y)
}

fn thumb_at_end(norm: &RgbaFrame) -> bool {
    estimate_scrollbar_thumb_y_at_x(&norm.data, norm.width, norm.height, RETURN_SHOP_SCROLLBAR_X)
        .is_some_and(|y| y >= RETURN_SHOP_THUMB_AT_END_MIN_Y)
}

/// Sum of vertical gradient strength along the top edge of the rows laid out for `base_shift`, with
/// the edges assumed `delta` px lower than predicted. The row set is fixed by `base_shift` so the
/// energies of different `delta` values are comparable.
fn row_edge_energy(
    norm: &RgbaFrame,
    base_shift: u32,
    delta: i32,
    geometry: ReturnShopGeometry,
) -> f64 {
    let luma = |x: u32, y: u32| -> f64 {
        let p = ((y * norm.width + x) * 4) as usize;
        0.299 * norm.data[p] as f64
            + 0.587 * norm.data[p + 1] as f64
            + 0.114 * norm.data[p + 2] as f64
    };
    let mut energy = 0.0;
    for card in layout_return_shop_cards(base_shift, geometry) {
        if card.col != 0 && card.col != RETURN_SHOP_COLS - 1 {
            continue;
        }
        let y = card.bounds.y.round() as i32 + delta;
        if y < 3 || y + 3 >= norm.height as i32 {
            continue;
        }
        let x0 = card.bounds.x.round() as u32 + 24;
        let x1 = (card.bounds.x + card.bounds.width).round() as u32 - 24;
        for x in (x0..x1.min(norm.width)).step_by(2) {
            energy += (luma(x, (y + 2) as u32) - luma(x, (y - 2) as u32)).abs();
        }
    }
    energy
}

/// Corrects `shift` by up to ±[`PHASE_SEARCH_PX`] so the predicted row edges sit on the real ones.
///
/// The row edges sit `delta` px lower than predicted when the list is scrolled `delta` px less than
/// measured, so the corrected shift is `shift - delta`.
fn refine_shift(norm: &RgbaFrame, shift: u32, geometry: ReturnShopGeometry) -> u32 {
    if shift == 0 {
        return 0;
    }
    let mut best = (0i32, row_edge_energy(norm, shift, 0, geometry));
    for delta in -PHASE_SEARCH_PX..=PHASE_SEARCH_PX {
        let e = row_edge_energy(norm, shift, delta, geometry);
        if e > best.1 * 1.02 {
            best = (delta, e);
        }
    }
    (shift as i32 - best.0).max(0) as u32
}

/// Matches one `128x140` card patch against the feature pack. `None` when the patch cannot be
/// described (malformed buffer), which callers treat as unknown.
fn match_patch(
    patch: &[u8],
    pack: &LoadedFeaturePack,
    allowed_prefixes: &[&str],
) -> Option<MatchDecision> {
    let phash = compute_center_dhash64(patch, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).ok()?;
    let emb = extract_center_embedding_128(patch, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).ok()?;
    Some(
        pack.feature_index
            .search_with_prefixes(phash, &emb, allowed_prefixes),
    )
}

/// `true` when the decision passes the same Fail-Closed gates the warehouse scan applies.
fn decision_accepted(decision: &MatchDecision) -> bool {
    !decision.is_unknown
        && decision.top1_similarity >= MIN_SIMILARITY_THRESHOLD
        && decision.margin >= MIN_SIMILARITY_MARGIN
}

/// Looks at a card without a padlock: empty slot, unrecognised card, or the identified asset. The
/// recognition gates are the same as the warehouse scan's, including its micro-shift retry: a card
/// whose first crop is rejected is re-cropped at the [`MICRO_SHIFT_RETRY_OFFSETS`] and accepted only
/// if a jittered crop passes the identical gates. Command code artwork is small and its similarity
/// moves several points with a 2-3 px offset, so without the retry the audit would reject cards the
/// scan recognises.
fn identify(
    norm: &RgbaFrame,
    bounds: LogicalRect,
    pack: &LoadedFeaturePack,
    allowed_prefixes: &[&str],
) -> Identified {
    let crop = |rect: LogicalRect| {
        crop_and_resize_rgba(
            &norm.data,
            norm.width,
            norm.height,
            rect,
            CARD_NORM_WIDTH,
            CARD_NORM_HEIGHT,
        )
    };
    let patch = crop(bounds);
    if check_card_frame_presence(&patch).is_ok_and(|p| p.is_empty_background) {
        return Identified::Empty;
    }
    let Some(mut decision) = match_patch(&patch, pack, allowed_prefixes) else {
        return Identified::Unknown;
    };
    if !decision_accepted(&decision) {
        for (dx, dy) in MICRO_SHIFT_RETRY_OFFSETS {
            if (dx.abs() > 4.0 || dy.abs() > 4.0) && decision.top1_similarity < 0.80 {
                break;
            }
            let shifted = LogicalRect::new(
                (bounds.x + dx).clamp(0.0, norm.width.saturating_sub(16) as f32),
                (bounds.y + dy).clamp(0.0, norm.height.saturating_sub(16) as f32),
                bounds.width,
                bounds.height,
            );
            let Some(candidate) = match_patch(&crop(shifted), pack, allowed_prefixes) else {
                continue;
            };
            if decision_accepted(&candidate) {
                decision = candidate;
                break;
            } else if candidate.top1_similarity > decision.top1_similarity {
                decision = candidate;
            }
        }
    }
    if decision_accepted(&decision) {
        Identified::Card(decision.asset_id)
    } else {
        Identified::Unknown
    }
}

/// Core audit loop. Works identically on real devices and replay/mock drivers.
pub async fn run_lock_audit_with_driver<F>(
    driver: &dyn DeviceDriver,
    pack: &LoadedFeaturePack,
    params: &InventoryLockAuditParams,
    ledger: &LedgerStore,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: &mut F,
) -> Result<InventoryLockAuditResult>
where
    F: FnMut(String, u8),
{
    let t0 = Instant::now();
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let max_steps = params.max_steps.clamp(1, MAX_STEPS_CAP);
    let (allowed_prefixes, expected_tab, skip_materials): (&[&str], ReturnShopTab, bool) =
        match params.asset_category.as_str() {
            "servant" => (&["svt:", "exp:", "fou:"], ReturnShopTab::Servant, true),
            "craft_essence" => (&["ce:"], ReturnShopTab::CraftEssence, false),
            "command_code" => (&["cc:"], ReturnShopTab::CommandCode, false),
            other => bail!("lock audit does not support asset category `{other}`"),
        };
    let geometry = RETURN_SHOP_GEOMETRY;
    let ledger_rows = ledger.query_latest_assets(
        &params.account_profile_id,
        &params.container_id,
        Some(&params.asset_category),
    )?;
    let Some(ledger_snapshot_id) = ledger_rows.first().map(|r| r.snapshot_id.clone()) else {
        bail!(
            "no completed ledger snapshot for {}/{}/{}; run a warehouse scan first",
            params.container_id,
            params.asset_category,
            params.account_profile_id
        );
    };

    // The list must start at its top so the first unlocked card is list index 0. The scrollbar thumb
    // only says "near the top" (one thumb pixel is ~70 list pixels), so once it is there one more
    // downward drag must leave the frame unchanged before the list is accepted as being at its top.
    on_progress("lock_audit:resetting_top".to_owned(), 4);
    let mut at_top = false;
    for _ in 0..MAX_RESET_DRAGS {
        if is_cancelled() {
            bail!("lock audit cancelled by stop/panic-stop");
        }
        let norm = capture_norm(driver).await?;
        require_return_shop(&norm)?;
        if return_shop_active_tab(&norm.data, norm.width, norm.height) != Some(expected_tab) {
            bail!(
                "the sell page is not on the tab for `{}`; switch tab and retry",
                params.asset_category
            );
        }
        let near_top = thumb_at_top(&norm);
        drag_down(driver).await?;
        tokio::time::sleep(Duration::from_millis(600)).await;
        if near_top {
            let after = capture_norm(driver).await?;
            require_return_shop(&after)?;
            // `after` is `norm` scrolled towards the top: aligning `after` onto `norm` measures it.
            let moved = estimate_vertical_shift(
                &after.data,
                &norm.data,
                norm.width,
                norm.height,
                MAX_SHIFT_PX,
            )?
            .map_or(u32::MAX, |(m, _)| m);
            if moved < STILL_PX {
                at_top = true;
                break;
            }
        }
    }
    if !at_top {
        bail!("could not bring the sell page list back to its first row");
    }
    // Let the elastic overscroll of the last downward drag settle before the baseline frame.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let mut seen: BTreeMap<usize, SeenCard> = BTreeMap::new();
    let mut prev = capture_norm(driver).await?;
    require_return_shop(&prev)?;
    if !thumb_at_top(&prev) {
        bail!("sell page list is no longer at its first row; aborted without touching anything");
    }
    let mut shift: u32 = 0;
    let mut steps = 0u32;
    let mut reached_locked_block = false;
    let mut truncated = true;
    let mut locked_seen = 0u32;
    let mut unknown = 0u32;
    let mut stalled = 0u32;

    on_progress("lock_audit:reading".to_owned(), 20);
    loop {
        if is_cancelled() {
            bail!("lock audit cancelled by stop/panic-stop");
        }
        for card in layout_return_shop_cards(shift, geometry) {
            let index = return_shop_card_index(&card);
            if seen.contains_key(&index) {
                continue;
            }
            let locked = detect_return_shop_padlock(
                &prev.data,
                prev.width,
                prev.height,
                card.bounds,
                geometry,
            );
            let mut empty = false;
            let mut skipped_material = false;
            let asset_id = if locked {
                locked_seen += 1;
                None
            } else {
                match identify(&prev, card.bounds, pack, allowed_prefixes) {
                    Identified::Card(id) => {
                        if skip_materials && (id.starts_with("exp:") || id.starts_with("fou:")) {
                            skipped_material = true;
                            None
                        } else {
                            Some(id)
                        }
                    }
                    Identified::Empty => {
                        empty = true;
                        None
                    }
                    Identified::Unknown => {
                        unknown += 1;
                        None
                    }
                }
            };
            seen.insert(
                index,
                SeenCard {
                    index,
                    locked,
                    empty,
                    skipped_material,
                    asset_id,
                },
            );
        }
        // Everything below the first fully padlocked row is locked too.
        if first_fully_locked_row(&seen).is_some() {
            reached_locked_block = true;
            truncated = false;
            break;
        }
        if steps >= max_steps {
            log_error(
                "lock_audit",
                format!("超过最大步数 {max_steps} 仍未到达锁定区，比对结果不完整"),
            );
            break;
        }

        drag_up(driver).await?;
        tokio::time::sleep(Duration::from_millis(700)).await;
        let cur = capture_norm(driver).await?;
        require_return_shop(&cur)?;
        let Some((moved, align_diff)) =
            estimate_vertical_shift(&prev.data, &cur.data, cur.width, cur.height, MAX_SHIFT_PX)?
        else {
            bail!("could not measure the list position on the sell page");
        };
        if align_diff > MAX_ALIGN_DIFF {
            bail!(
                "sell page frames do not align after a drag (diff {align_diff:.1}); the list may still be moving"
            );
        }
        steps += 1;
        if moved < STILL_PX {
            if thumb_at_end(&cur) {
                // The list cannot scroll further: its end was reached.
                truncated = false;
                break;
            }
            // A drag that did nothing in the middle of the list (for example right after the page
            // opened) must not be mistaken for the end of the list: try again, then give up.
            stalled += 1;
            if stalled >= MAX_STALLED_DRAGS {
                bail!("the sell page list stopped responding to drags before reaching its end");
            }
            prev = cur;
            continue;
        }
        // Any real movement is integrated, including a last short one near the end of the list.
        stalled = 0;
        shift = refine_shift(&cur, shift + moved, geometry);
        prev = cur;
        on_progress(
            format!("lock_audit:step:{steps}"),
            (20 + steps.min(70)) as u8,
        );
    }

    let result = build_result(
        seen,
        &ledger_rows,
        pack,
        params,
        ledger_snapshot_id,
        steps,
        locked_seen,
        unknown,
        reached_locked_block,
        truncated,
        t0.elapsed().as_millis() as u64,
    );
    log_info(
        "lock_audit",
        format!(
            "锁定比对完成: steps={} 页面未锁={} 未知={} 账本未锁={} 差异={} 结论={}",
            result.steps,
            result.shop_unlocked_total,
            result.shop_unknown_count,
            result.ledger_unlocked_total,
            result.items.len(),
            if result.matches {
                "一致"
            } else {
                "存在差异或不确定"
            }
        ),
    );
    on_progress("lock_audit:completed".to_owned(), 100);
    Ok(result)
}

#[allow(clippy::too_many_arguments)]
fn build_result(
    seen: BTreeMap<usize, SeenCard>,
    ledger_rows: &[AssetRecord],
    pack: &LoadedFeaturePack,
    params: &InventoryLockAuditParams,
    ledger_snapshot_id: String,
    steps: u32,
    locked_seen: u32,
    unknown: u32,
    reached_locked_block: bool,
    truncated: bool,
    elapsed_ms: u64,
) -> InventoryLockAuditResult {
    let mut shop: BTreeMap<String, u32> = BTreeMap::new();
    let mut shop_unlocked_total = 0u32;
    let mut shop_skipped_materials = 0u32;
    let mut first_locked: Option<usize> = None;
    let mut last_unlocked: Option<usize> = None;
    for card in seen.values().filter(|c| !c.empty) {
        if card.locked {
            first_locked = first_locked.or(Some(card.index));
        } else if card.skipped_material {
            shop_skipped_materials += 1;
            last_unlocked = Some(card.index);
        } else {
            shop_unlocked_total += 1;
            last_unlocked = Some(card.index);
            if let Some(id) = &card.asset_id {
                *shop.entry(id.clone()).or_default() += 1;
            }
        }
    }
    let order_consistent = match (first_locked, last_unlocked) {
        (Some(l), Some(u)) => l > u,
        _ => true,
    };

    let mut ledger: BTreeMap<String, u32> = BTreeMap::new();
    let mut ledger_unlocked_total = 0u32;
    let mut ledger_locked_total = 0u32;
    for row in ledger_rows {
        if row.asset_id == "__unknown__" {
            // Unrecognised ledger rows are locked by the fail-closed rule, not a lock reading.
            ledger_locked_total += 1;
            continue;
        }
        if row.is_locked {
            ledger_locked_total += 1;
        } else {
            ledger_unlocked_total += 1;
            *ledger.entry(row.asset_id.clone()).or_default() += 1;
        }
    }

    let mut asset_ids: Vec<&String> = shop.keys().chain(ledger.keys()).collect();
    asset_ids.sort();
    asset_ids.dedup();
    let mut items = Vec::new();
    for id in asset_ids {
        let s = *shop.get(id).unwrap_or(&0);
        let l = *ledger.get(id).unwrap_or(&0);
        if s != l {
            items.push(LockAuditItemDto {
                asset_id: id.clone(),
                display_name: pack.catalog.get(id).map(|c| c.display_name.clone()),
                shop_unlocked: s,
                ledger_unlocked: l,
                delta: l as i64 - s as i64,
            });
        }
    }
    items.sort_by(|a, b| {
        a.delta
            .cmp(&b.delta)
            .then_with(|| a.asset_id.cmp(&b.asset_id))
    });

    let matches = !truncated && unknown == 0 && order_consistent && items.is_empty();
    InventoryLockAuditResult {
        account_profile_id: params.account_profile_id.clone(),
        device_uri: params.device_uri.clone(),
        container_id: params.container_id.clone(),
        asset_category: params.asset_category.clone(),
        ledger_snapshot_id: Some(ledger_snapshot_id),
        ledger_captured_at_ms: ledger_rows.first().map(|r| r.captured_at),
        steps,
        shop_unlocked_total,
        shop_skipped_materials,
        shop_unknown_count: unknown,
        shop_locked_seen: locked_seen,
        ledger_unlocked_total,
        ledger_locked_total,
        reached_locked_block,
        order_consistent,
        truncated,
        items,
        matches,
        elapsed_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(index: usize, locked: bool) -> (usize, SeenCard) {
        (
            index,
            SeenCard {
                index,
                locked,
                empty: false,
                skipped_material: false,
                asset_id: (!locked).then(|| format!("ce:{index}")),
            },
        )
    }

    #[test]
    fn servant_audit_skips_unlocked_enhancement_materials_in_ledger_comparison() {
        let mut seen = BTreeMap::new();
        seen.insert(
            0,
            SeenCard {
                index: 0,
                locked: false,
                empty: false,
                skipped_material: true,
                asset_id: None,
            },
        );
        seen.insert(
            1,
            SeenCard {
                index: 1,
                locked: false,
                empty: false,
                skipped_material: false,
                asset_id: Some("svt:100100".into()),
            },
        );
        for i in 5..10 {
            seen.insert(
                i,
                SeenCard {
                    index: i,
                    locked: true,
                    empty: false,
                    skipped_material: false,
                    asset_id: None,
                },
            );
        }
        let ledger_rows = vec![AssetRecord {
            instance_uid: "uid-1".into(),
            snapshot_id: "snap-1".into(),
            account_profile_id: ephemeris_plugin_sdk::AccountProfileId::new("acc-test"),
            game_id: "game-fgo-cn".into(),
            container_id: "inventory".into(),
            asset_id: "svt:100100".into(),
            asset_category: "servant".into(),
            rarity: 3,
            is_locked: false,
            confidence: 0.999,
            grid_order_index: 0,
            attrs_json: serde_json::json!({}),
            captured_at: 1,
        }];
        let pack = LoadedFeaturePack {
            pack_version: "test".into(),
            path: std::path::PathBuf::from("test.ephpack"),
            catalog: std::collections::HashMap::new(),
            catalog_order: Vec::new(),
            feature_index: core_vision::FeatureIndex::new(Vec::new(), Vec::new()),
            thumbs: BTreeMap::new(),
        };
        let params = InventoryLockAuditParams {
            account_profile_id: ephemeris_plugin_sdk::AccountProfileId::new("acc-test"),
            game_id: "game-fgo-cn".into(),
            device_uri: "mock://test".into(),
            container_id: "inventory".into(),
            asset_category: "servant".into(),
            max_steps: 20,
            pack_path: None,
        };
        let res = build_result(
            seen,
            &ledger_rows,
            &pack,
            &params,
            "snap-1".into(),
            1,
            5,
            0,
            true,
            false,
            10,
        );
        assert!(res.matches);
        assert_eq!(res.shop_unlocked_total, 1);
        assert_eq!(res.shop_skipped_materials, 1);
        assert_eq!(res.ledger_unlocked_total, 1);
        assert!(res.items.is_empty());
    }

    #[test]
    fn locked_block_is_found_even_when_the_boundary_is_mid_row() {
        // Row 0 is unlocked, row 1 holds 2 unlocked + 3 locked cards (the boundary), row 2 is
        // fully locked. The first row that merely contains a padlock (row 1) is not fully locked,
        // so the audit must look at row 2 instead of scanning on forever.
        let mut seen = BTreeMap::new();
        for i in 0..5 {
            seen.extend([card(i, false)]);
        }
        for i in 5..7 {
            seen.extend([card(i, false)]);
        }
        for i in 7..10 {
            seen.extend([card(i, true)]);
        }
        assert_eq!(first_fully_locked_row(&seen), None);
        for i in 10..15 {
            seen.extend([card(i, true)]);
        }
        assert_eq!(first_fully_locked_row(&seen), Some(2));
    }

    #[test]
    fn partial_rows_never_count_as_fully_locked() {
        let mut seen = BTreeMap::new();
        for i in 0..4 {
            seen.extend([card(i, true)]);
        }
        assert_eq!(first_fully_locked_row(&seen), None);
    }

    #[test]
    fn micro_shift_retry_stays_within_the_warehouse_scan_window() {
        // The audit retries rejected crops at the same offsets as the warehouse scan. They must stay
        // small enough never to reach a neighbouring card (35 px gutter) and be distinct.
        assert_eq!(MICRO_SHIFT_RETRY_OFFSETS.len(), 12);
        for (dx, dy) in MICRO_SHIFT_RETRY_OFFSETS {
            assert!(
                dx.abs() <= 6.0 && dy.abs() <= 6.0,
                "offset ({dx}, {dy}) too large"
            );
        }
        for (i, a) in MICRO_SHIFT_RETRY_OFFSETS.iter().enumerate() {
            for b in &MICRO_SHIFT_RETRY_OFFSETS[i + 1..] {
                assert_ne!(a, b, "duplicate retry offset");
            }
        }
    }

    #[test]
    fn decision_gate_requires_a_known_confident_margin() {
        let accepted = MatchDecision {
            asset_id: "cc:8400030".to_owned(),
            is_unknown: false,
            force_locked: false,
            top1_similarity: MIN_SIMILARITY_THRESHOLD,
            top2_similarity: 0.0,
            margin: MIN_SIMILARITY_MARGIN,
        };
        assert!(decision_accepted(&accepted));
        let mut unknown = accepted.clone();
        unknown.is_unknown = true;
        assert!(!decision_accepted(&unknown));
        let mut thin = accepted.clone();
        thin.margin = MIN_SIMILARITY_MARGIN - 0.001;
        assert!(!decision_accepted(&thin));
        let mut weak = accepted;
        weak.top1_similarity = MIN_SIMILARITY_THRESHOLD - 0.001;
        assert!(!decision_accepted(&weak));
    }

    #[test]
    fn drag_starts_in_the_gutter_between_card_columns() {
        // Card columns occupy x = 118 + 281k .. +246, leaving 35 px gutters; the drag x must fall
        // outside every card.
        for col in 0..RETURN_SHOP_COLS {
            let x0 = 118.0 + 281.0 * col as f32;
            assert!(
                !(x0..=x0 + 246.0).contains(&drag_x()),
                "drag x {} starts on card column {col}",
                drag_x()
            );
        }
    }
}
