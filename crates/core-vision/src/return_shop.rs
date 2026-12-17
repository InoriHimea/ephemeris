//! Read-only geometry and scrolling helpers for FGO CN's `灵基变还` (return / sell) screen.
//!
//! The sell screen shows a 5-column card grid whose order is **unlocked cards first**, followed by
//! every locked card. Locked cards carry a padlock drawn outside the card's left frame edge (the
//! same icon the warehouse shows), so a lock audit can stop at the first locked row instead of
//! scrolling the whole list.
//!
//! Nothing in this module taps anything. It only lays out cards and measures how far the list moved
//! between two frames. On this screen a tap on a card selects it for sale, so callers must only ever
//! drag the list and never tap a card.
//!
//! All coordinates are canonical `1920x1080` logical pixels, measured on live frames.

use crate::features::VisionError;
use ephemeris_plugin_sdk::LogicalRect;

/// Grid area of the sell screen's card list (5 columns, right of the left sidebar and left of the
/// reward panel). Cards may be clipped at its top and bottom edges.
pub const FGO_RETURN_SHOP_VIEWPORT: LogicalRect = LogicalRect::new(110.0, 238.0, 1440.0, 842.0);

/// Card columns: `x = 118 + 281 * col` (card width `246`).
const CARD_X0: f32 = 118.0;
const CARD_PITCH_X: f32 = 281.0;
const CARD_WIDTH: f32 = 246.0;
/// Rows are `300` px apart on every tab.
const CARD_PITCH_Y: f32 = 300.0;
/// Number of card columns on the sell screen.
pub const RETURN_SHOP_COLS: usize = 5;

/// Card geometry of one sell-screen tab. Craft essences are tall cards (`268` px) and command codes
/// short ones (`198` px) in the same `300` px row pitch, so the first row starts at a different `y`
/// on each tab. Measured on live frames with the list at its top (1920x1080 canonical space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReturnShopGeometry {
    /// Top edge of the first row's cards when the list is scrolled to its top.
    pub card_top: f32,
    pub card_height: f32,
    /// Padlock strip, as offsets from a card's top edge, outside the card's left frame edge.
    pub padlock_y0: f32,
    pub padlock_y1: f32,
}

/// Craft essences: card top `284`, height `268`; the padlock sits `+115..+149` below the card top
/// (live: 846 cards, locked `0.42-0.47` bright ratio in the strip, unlocked `0.00`).
pub const RETURN_SHOP_GEOMETRY_CRAFT_ESSENCE: ReturnShopGeometry = ReturnShopGeometry {
    card_top: 284.0,
    card_height: 268.0,
    padlock_y0: 102.0,
    padlock_y1: 172.0,
};

/// Command codes: card top `239`, height `198`; the padlock sits `+42..+72` below the card top.
pub const RETURN_SHOP_GEOMETRY_COMMAND_CODE: ReturnShopGeometry = ReturnShopGeometry {
    card_top: 239.0,
    card_height: 198.0,
    padlock_y0: 30.0,
    padlock_y1: 84.0,
};

/// One card slot of the sell screen, positioned by its absolute list index.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReturnShopCard {
    /// Absolute row index in the list (`0` = first row at the top of the list).
    pub row: usize,
    pub col: usize,
    pub bounds: LogicalRect,
}

/// Returns the absolute list index (`row * 5 + col`) of a card.
pub fn return_shop_card_index(card: &ReturnShopCard) -> usize {
    card.row * RETURN_SHOP_COLS + card.col
}

/// Lays out every card slot that is fully visible in a frame of the sell screen.
///
/// `shift_px` is how far the list is scrolled down from its top, in logical pixels (`0` at the top
/// of the list). It must come from a pixel measurement (see [`estimate_vertical_shift`]), not from
/// the drag distance: the same 430 px drag moved the list 385–459 px across 98 live steps.
///
/// Partially clipped rows at the top or bottom edge are dropped, so every returned card can be
/// matched against the feature pack with the same crop the warehouse scan uses.
pub fn layout_return_shop_cards(
    shift_px: u32,
    geometry: ReturnShopGeometry,
) -> Vec<ReturnShopCard> {
    let shift = shift_px as f32;
    // Row r's top edge in the frame is card_top + PITCH * r - shift. Keep only rows whose top edge
    // is at or below the viewport top and whose bottom edge is inside the viewport.
    let r_min =
        ((shift + FGO_RETURN_SHOP_VIEWPORT.y - geometry.card_top) / CARD_PITCH_Y).ceil() as usize;
    let r_max = (((shift + FGO_RETURN_SHOP_VIEWPORT.y + FGO_RETURN_SHOP_VIEWPORT.height
        - geometry.card_top
        - geometry.card_height)
        / CARD_PITCH_Y)
        .floor() as usize)
        .max(r_min);
    let mut cards = Vec::with_capacity((r_max - r_min + 1) * RETURN_SHOP_COLS);
    for row in r_min..=r_max {
        let y = geometry.card_top + CARD_PITCH_Y * row as f32 - shift;
        for col in 0..RETURN_SHOP_COLS {
            cards.push(ReturnShopCard {
                row,
                col,
                bounds: LogicalRect::new(
                    CARD_X0 + CARD_PITCH_X * col as f32,
                    y,
                    CARD_WIDTH,
                    geometry.card_height,
                ),
            });
        }
    }
    cards
}

/// Region compared by [`estimate_vertical_shift`]: the card grid, excluding the fixed header and the
/// reward panel, sampled every 3rd column and every 2nd row.
const SHIFT_REGION: LogicalRect = LogicalRect::new(120.0, 258.0, 1380.0, 800.0);

/// Measures how far the sell-screen list moved between two consecutive frames.
///
/// `prev` is the frame before a drag and `cur` the frame after it. Returns the vertical shift (in
/// whole logical pixels) for which the grid region of the two frames lines up best, together with
/// the mean absolute luma difference at that shift. Every candidate `0..=max_shift` is tried, so a
/// drag that could not move the list (end of list) is reported as a shift near `0` rather than the
/// distance that was requested.
pub fn estimate_vertical_shift(
    prev: &[u8],
    cur: &[u8],
    width: u32,
    height: u32,
    max_shift: u32,
) -> Result<Option<(u32, f32)>, VisionError> {
    let expected = (width as usize) * (height as usize) * 4;
    if prev.len() != expected || cur.len() != expected {
        return Err(VisionError::InvalidBufferLength {
            expected,
            actual: if prev.len() != expected {
                prev.len()
            } else {
                cur.len()
            },
        });
    }
    let x0 = SHIFT_REGION.x.round() as u32;
    let x1 = (x0 + SHIFT_REGION.width.round() as u32).min(width);
    let y0 = SHIFT_REGION.y.round() as u32;
    let y1 = (y0 + SHIFT_REGION.height.round() as u32).min(height);
    let max_shift = max_shift.min(y1.saturating_sub(y0).saturating_sub(64));
    let to_luma = |buf: &[u8]| -> Vec<u8> {
        buf.as_chunks::<4>()
            .0
            .iter()
            .map(|p| ((299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32) / 1000) as u8)
            .collect()
    };
    let prev_l = to_luma(prev);
    let cur_l = to_luma(cur);
    let mut best: Option<(u32, f32)> = None;
    for shift in 0..=max_shift {
        let mut sum_abs = 0u64;
        let mut n = 0u64;
        // The list moved up by `shift`: `cur[y]` shows what was at `y + shift` in `prev`.
        let mut y = y0;
        while y + shift < y1 {
            let pr = ((y + shift) * width) as usize;
            let cr = (y * width) as usize;
            let mut x = x0;
            while x < x1 {
                let a = prev_l[pr + x as usize] as i32;
                let b = cur_l[cr + x as usize] as i32;
                sum_abs += (a - b).unsigned_abs() as u64;
                n += 1;
                x += 3;
            }
            y += 2;
        }
        if n == 0 {
            continue;
        }
        let diff = sum_abs as f32 / n as f32;
        if best.is_none_or(|(_, d)| diff < d) {
            best = Some((shift, diff));
        }
    }
    Ok(best)
}

/// Scrollbar track of the sell-screen list (thumb centre column, measured on live frames).
pub const RETURN_SHOP_SCROLLBAR_X: u32 = 1531;
/// Thumb centre `y` when the list is at its very top (live: `280` craft essences, `297` command
/// codes, whose shorter list gives a longer thumb).
pub const RETURN_SHOP_THUMB_AT_TOP_MAX_Y: f32 = 330.0;
/// Thumb centre `y` when the list is at its very end (live: `987`; shorter lists end higher).
pub const RETURN_SHOP_THUMB_AT_END_MIN_Y: f32 = 930.0;

/// Which tab of the sell screen is active. The active tab is orange; inactive tabs are blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnShopTab {
    Servant,
    CraftEssence,
    CommandCode,
}

/// Returns the tab that is currently selected on the sell screen, or `None` when no tab is
/// highlighted (unexpected screen layout).
pub fn return_shop_active_tab(rgba: &[u8], width: u32, height: u32) -> Option<ReturnShopTab> {
    let orange = |x0: u32, x1: u32| -> f32 {
        let mut hit = 0u32;
        let mut total = 0u32;
        for y in 140u32..210.min(height) {
            for x in x0..x1.min(width) {
                let p = ((y * width + x) * 4) as usize;
                let (r, g, b) = (rgba[p], rgba[p + 1], rgba[p + 2]);
                if r > 180 && g < 150 && b < 110 {
                    hit += 1;
                }
                total += 1;
            }
        }
        hit as f32 / total.max(1) as f32
    };
    let scores = [
        (ReturnShopTab::Servant, orange(30, 290)),
        (ReturnShopTab::CraftEssence, orange(300, 560)),
        (ReturnShopTab::CommandCode, orange(620, 880)),
    ];
    let (tab, best) = scores.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    (best >= 0.25).then_some(tab)
}

/// Detects the padlock FGO CN draws outside the left frame edge of a locked card on the sell screen.
///
/// Samples the strip `x ∈ [card.x − 7.5%w .. card.x − 1.2%w]` at the tab's padlock offsets below the
/// card top. Only the part outside the frame is read, where an unlocked card has nothing but the dark
/// backdrop: over 846 live craft essences every padlocked card scored `0.42–0.47` and every unlocked
/// card `0.00`.
pub fn detect_return_shop_padlock(
    rgba: &[u8],
    width: u32,
    height: u32,
    card: LogicalRect,
    geometry: ReturnShopGeometry,
) -> bool {
    let x0 = (card.x - card.width * 0.075).max(0.0).round() as u32;
    let x1 = ((card.x - card.width * 0.012).max(0.0).round() as u32).min(width);
    let y0 = (card.y + geometry.padlock_y0).max(0.0).round() as u32;
    let y1 = ((card.y + geometry.padlock_y1).round() as u32).min(height);
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut bright = 0u32;
    let mut total = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let p = ((y * width + x) * 4) as usize;
            let luma =
                0.299 * rgba[p] as f32 + 0.587 * rgba[p + 1] as f32 + 0.114 * rgba[p + 2] as f32;
            if luma > 165.0 {
                bright += 1;
            }
            total += 1;
        }
    }
    total > 0 && (bright as f32 / total as f32) >= RETURN_SHOP_PADLOCK_MIN_BRIGHT_RATIO
}

/// Minimum fraction of bright pixels in the outside-left strip for a padlock.
pub const RETURN_SHOP_PADLOCK_MIN_BRIGHT_RATIO: f32 = 0.20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_follows_measured_geometry() {
        let ce = RETURN_SHOP_GEOMETRY_CRAFT_ESSENCE;
        let top = layout_return_shop_cards(0, ce);
        assert_eq!(top.len(), 2 * RETURN_SHOP_COLS);
        assert_eq!(top[0].row, 0);
        assert_eq!(top[0].bounds.y, ce.card_top);
        assert_eq!(top[0].bounds.x, CARD_X0);
        assert_eq!(top[4].bounds.x, CARD_X0 + 4.0 * CARD_PITCH_X);
        // Scrolled exactly one row: row 1 is now at the top. Only two rows fit fully on screen
        // (284..552 and 584..852); the third starts at 884 and is clipped by the 1080 px frame.
        let one = layout_return_shop_cards(CARD_PITCH_Y as u32, ce);
        assert_eq!(one[0].row, 1);
        assert_eq!(one.len(), 2 * RETURN_SHOP_COLS);
        // A drag of 385..459 px never skips a row: the next frame's first row is at most one past
        // the previous frame's last row.
        for geometry in [ce, RETURN_SHOP_GEOMETRY_COMMAND_CODE] {
            for shift in 0..4000u32 {
                let last = layout_return_shop_cards(shift, geometry)
                    .last()
                    .unwrap()
                    .row;
                for moved in 385..=459u32 {
                    let next_first = layout_return_shop_cards(shift + moved, geometry)[0].row;
                    assert!(next_first <= last + 1, "row skipped at {shift}+{moved}");
                }
            }
        }
        // Command codes start higher (239) than craft essences (284) and their first row is fully
        // visible at the top of the list.
        let cc = layout_return_shop_cards(0, RETURN_SHOP_GEOMETRY_COMMAND_CODE);
        assert_eq!(cc[0].row, 0);
        assert_eq!(cc[0].bounds.y, RETURN_SHOP_GEOMETRY_COMMAND_CODE.card_top);
    }

    #[test]
    fn shift_is_measured_from_pixels_not_drag_distance() {
        let (w, h) = (1920u32, 1080u32);
        let mut prev = vec![0u8; (w * h * 4) as usize];
        // Paint a striped grid: one bright band per row pitch, offset per column.
        for row in 0..3 {
            for col in 0..RETURN_SHOP_COLS {
                let x = (CARD_X0 + CARD_PITCH_X * col as f32) as u32;
                let y = (RETURN_SHOP_GEOMETRY_CRAFT_ESSENCE.card_top + CARD_PITCH_Y * row as f32)
                    as u32;
                for dy in 0..40 {
                    for dx in 0..200 {
                        let p = (((y + dy) * w + x + dx) * 4) as usize;
                        prev[p..p + 4].copy_from_slice(&[200, 120, 60, 255]);
                    }
                }
            }
        }
        // `cur` is `prev` scrolled up by 430 px (the content moves up).
        let mut cur = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let src = y + 430;
            if src < h {
                let d = (y * w * 4) as usize;
                let s = (src * w * 4) as usize;
                cur[d..d + (w * 4) as usize].copy_from_slice(&prev[s..s + (w * 4) as usize]);
            }
        }
        let (shift, diff) = estimate_vertical_shift(&prev, &cur, w, h, 700)
            .unwrap()
            .unwrap();
        assert_eq!(shift, 430);
        assert!(
            diff < 1.0,
            "aligned frames must match almost exactly, got {diff}"
        );
        // At the end of the list the frame does not move: the best shift is 0.
        let (shift, diff) = estimate_vertical_shift(&cur, &cur, w, h, 700)
            .unwrap()
            .unwrap();
        assert_eq!(shift, 0);
        assert_eq!(diff, 0.0);
    }

    #[test]
    fn active_tab_is_the_orange_one() {
        let (w, h) = (1920u32, 1080u32);
        let mut rgba = vec![20u8; (w * h * 4) as usize];
        for p in rgba.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        assert_eq!(return_shop_active_tab(&rgba, w, h), None);
        let paint = |buf: &mut [u8], x0: u32, x1: u32, color: [u8; 3]| {
            for y in 140..210u32 {
                for x in x0..x1 {
                    let p = ((y * w + x) * 4) as usize;
                    buf[p..p + 3].copy_from_slice(&color);
                }
            }
        };
        paint(&mut rgba, 300, 560, [220, 130, 60]);
        assert_eq!(
            return_shop_active_tab(&rgba, w, h),
            Some(ReturnShopTab::CraftEssence)
        );
        paint(&mut rgba, 300, 560, [40, 110, 160]);
        paint(&mut rgba, 620, 880, [220, 130, 60]);
        assert_eq!(
            return_shop_active_tab(&rgba, w, h),
            Some(ReturnShopTab::CommandCode)
        );
    }

    #[test]
    fn padlock_strip_separates_locked_from_unlocked_cards() {
        let (w, h) = (1920u32, 1080u32);
        let geometry = RETURN_SHOP_GEOMETRY_CRAFT_ESSENCE;
        let card = layout_return_shop_cards(0, geometry).remove(0);
        let mut rgba = vec![30u8; (w * h * 4) as usize];
        assert!(!detect_return_shop_padlock(
            &rgba,
            w,
            h,
            card.bounds,
            geometry
        ));
        // Padlock: bright pixels filling about 45% of the outside-left strip.
        let x0 = (card.bounds.x - card.bounds.width * 0.075).round() as u32;
        let x1 = (card.bounds.x - card.bounds.width * 0.012).round() as u32;
        let y0 = (card.bounds.y + geometry.padlock_y0).round() as u32;
        let y1 = (card.bounds.y + geometry.padlock_y1).round() as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                if x < x0 + (x1 - x0) / 2 {
                    let p = ((y * w + x) * 4) as usize;
                    rgba[p..p + 3].copy_from_slice(&[250, 240, 210]);
                }
            }
        }
        assert!(detect_return_shop_padlock(
            &rgba,
            w,
            h,
            card.bounds,
            geometry
        ));
        // Bright pixels inside the frame (silver border, pale artwork) must not count.
        let mut inside = vec![30u8; (w * h * 4) as usize];
        for y in y0..y1 {
            for x in x1..x1 + 30 {
                let p = ((y * w + x) * 4) as usize;
                inside[p..p + 3].copy_from_slice(&[250, 250, 250]);
            }
        }
        assert!(!detect_return_shop_padlock(
            &inside,
            w,
            h,
            card.bounds,
            geometry
        ));
    }
}
