//! Inertia-free scroll deduplicator (`T2-11`, `vision-fgo-cn.md` §4.1).
//!
//! - Terminal dwell `150ms` parameter for scroll gestures
//! - Static-frame convergence check (`pixel_diff_ratio < 0.001`)
//! - Tail-to-head row alignment using `(asset_id, level, is_locked)` signatures

use ephemeris_plugin_sdk::{LogicalRect, UNKNOWN_ASSET_ID};
use serde::{Deserialize, Serialize};

/// Required terminal hold duration before pointer-up to cancel Android list fling (`150ms`).
pub const SCROLL_END_HOLD_MS: u64 = 150;
/// Maximum pixel difference ratio between two consecutive frames to consider screen stationary (`0.1%`).
pub const STATIC_FRAME_MAX_DIFF_RATIO: f32 = 0.001;
/// Minimum LCS similarity between two rows to consider them overlapping (`0.65` => allows 4/6
/// match when 1–2 cards have transient shimmer blinks on a 6-column FGO grid, requiring at least
/// 3 known-asset matches for rows with >= 4 cells).
pub const ROW_OVERLAP_MIN_SIMILARITY: f32 = 0.65;

/// Row-cell signature used for cross-screen row overlap deduplication.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CellRowSignature {
    pub asset_id: String,
    pub level: Option<u32>,
    pub is_locked: bool,
}

/// Computes fraction of pixels differing by more than `channel_tolerance` across two RGBA frames.
pub fn frame_diff_ratio(frame_a: &[u8], frame_b: &[u8], channel_tolerance: u8) -> f32 {
    if frame_a.len() != frame_b.len() || frame_a.is_empty() {
        return 1.0;
    }
    let mut changed = 0usize;
    let total = frame_a.len() / 4;
    for (pa, pb) in frame_a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(frame_b.as_chunks::<4>().0)
    {
        if pa[0].abs_diff(pb[0]) > channel_tolerance
            || pa[1].abs_diff(pb[1]) > channel_tolerance
            || pa[2].abs_diff(pb[2]) > channel_tolerance
        {
            changed += 1;
        }
    }
    changed as f32 / total.max(1) as f32
}

/// Computes fraction of pixels inside `viewport` differing by more than `channel_tolerance`
/// across two canonical RGBA frames.
pub fn viewport_diff_ratio(
    frame_a: &[u8],
    frame_b: &[u8],
    width: u32,
    height: u32,
    viewport: LogicalRect,
    channel_tolerance: u8,
) -> f32 {
    let expected = (width as usize) * (height as usize) * 4;
    if frame_a.len() != expected || frame_b.len() != expected || expected == 0 {
        return 1.0;
    }
    let vx = (viewport.x.round() as u32).min(width.saturating_sub(1));
    let vy = (viewport.y.round() as u32).min(height.saturating_sub(1));
    let vw = (viewport.width.round() as u32).min(width.saturating_sub(vx));
    let vh = (viewport.height.round() as u32).min(height.saturating_sub(vy));
    if vw == 0 || vh == 0 {
        return 1.0;
    }
    let mut changed = 0usize;
    let total = (vw as usize) * (vh as usize);
    for y in vy..(vy + vh) {
        let row_base = (y as usize) * (width as usize) * 4;
        for x in vx..(vx + vw) {
            let idx = row_base + (x as usize) * 4;
            if frame_a[idx].abs_diff(frame_b[idx]) > channel_tolerance
                || frame_a[idx + 1].abs_diff(frame_b[idx + 1]) > channel_tolerance
                || frame_a[idx + 2].abs_diff(frame_b[idx + 2]) > channel_tolerance
            {
                changed += 1;
            }
        }
    }
    changed as f32 / total.max(1) as f32
}

/// Estimates the vertical center `y` of a bright silver/white scrollbar thumb around horizontal
/// track center `track_x` restricted to vertical scan range `[y_min, y_max)` on `1920x1080`.
/// Use `y_min = 145, y_max = 885` for the `筛选设定` modal (`track_x = 1706`) so the bright white
/// `决定` pill button at `y = 915..985` is never mistaken for the scrollbar thumb.
pub fn estimate_scrollbar_thumb_y_in_range(
    rgba: &[u8],
    width: u32,
    height: u32,
    track_x: u32,
    y_min: u32,
    y_max: u32,
) -> Option<f32> {
    if width < 1900 || height < 1060 || rgba.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let x0 = track_x.saturating_sub(19);
    let x1 = (track_x + 19).min(width);
    let y0 = y_min.min(height);
    let y1 = y_max.min(height);
    if y1 <= y0 + 10 {
        return None;
    }

    let mut weighted_y = 0.0f64;
    let mut weight_sum = 0.0f64;
    let mut bright_rows = 0usize;

    for y in y0..y1 {
        let mut row_bright = 0u32;
        for x in x0..x1 {
            let idx = ((y * width + x) * 4) as usize;
            let r = rgba[idx] as f32;
            let g = rgba[idx + 1] as f32;
            let b = rgba[idx + 2] as f32;
            let lum = 0.299 * r + 0.587 * g + 0.114 * b;
            let sat = r.max(g).max(b) - r.min(g).min(b);
            if lum > 185.0 && sat < 65.0 {
                row_bright += 1;
            }
        }
        if row_bright >= 6 {
            let w = row_bright as f64;
            weighted_y += (y as f64) * w;
            weight_sum += w;
            bright_rows += 1;
        }
    }

    if bright_rows >= 8 && weight_sum > 0.0 {
        Some((weighted_y / weight_sum) as f32)
    } else {
        None
    }
}

/// Estimates the vertical center `y` of FGO CN's bright silver/white scrollbar thumb around
/// horizontal track center `track_x` (`1857` for `灵基一览`, `1522` for `灵基保管室`) on `1920x1080`.
pub fn estimate_scrollbar_thumb_y_at_x(
    rgba: &[u8],
    width: u32,
    height: u32,
    track_x: u32,
) -> Option<f32> {
    estimate_scrollbar_thumb_y_in_range(rgba, width, height, track_x, 245, 1045)
}

/// Estimates the vertical center `y` of FGO CN's bright silver/white right-edge scrollbar thumb
/// on a canonical `1920x1080` RGBA frame (`x ∈ [1838..1876]`, `y ∈ [245..1045]`).
pub fn estimate_scrollbar_thumb_y(rgba: &[u8], width: u32, height: u32) -> Option<f32> {
    estimate_scrollbar_thumb_y_at_x(rgba, width, height, 1857)
}

/// Returns `true` if two consecutive frames have settled (`diff < 0.1%`).
pub fn is_frame_settled(prev: &[u8], curr: &[u8]) -> bool {
    frame_diff_ratio(prev, curr, 6) < STATIC_FRAME_MAX_DIFF_RATIO
}

/// Stateful cross-screen deduplicator tracking committed rows and detecting end-of-list.
#[derive(Debug, Default)]
pub struct ScrollDeduplicator<T> {
    committed_rows: Vec<(Vec<CellRowSignature>, Vec<T>)>,
    consecutive_empty_scrolls: u32,
}

impl<T> ScrollDeduplicator<T> {
    pub fn new() -> Self {
        Self {
            committed_rows: Vec::new(),
            consecutive_empty_scrolls: 0,
        }
    }

    /// Aligns the new screen's top rows against the previously committed tail rows via exact
    /// longest suffix-prefix overlap (with LCS similarity fallback >= 80%) and appends only new rows.
    /// Returns the number of newly appended rows.
    pub fn merge_screen(&mut self, screen_rows: Vec<(Vec<CellRowSignature>, Vec<T>)>) -> usize {
        self.merge_screen_with_motion(screen_rows, false)
    }

    /// Variant of `merge_screen` that also accepts an external pixel/scrollbar motion signal.
    /// When `viewport_clearly_moved` is `true` (e.g. scrolling through consecutive rows of
    /// identical 4★/5★ EXP or Fou cards), a full-screen overlap match is capped to `rows - 1`
    /// so homogeneous material walls never trigger premature end-of-list while still scrolling.
    pub fn merge_screen_with_motion(
        &mut self,
        screen_rows: Vec<(Vec<CellRowSignature>, Vec<T>)>,
        viewport_clearly_moved: bool,
    ) -> usize {
        if screen_rows.is_empty() {
            self.consecutive_empty_scrolls += 1;
            return 0;
        }
        if self.committed_rows.is_empty() {
            let added = screen_rows.len();
            self.committed_rows.extend(screen_rows);
            self.consecutive_empty_scrolls = 0;
            return added;
        }

        let max_overlap = self.committed_rows.len().min(screen_rows.len());
        let mut best_overlap = 0usize;
        for overlap in (1..=max_overlap).rev() {
            let tail = &self.committed_rows[self.committed_rows.len() - overlap..];
            let head = &screen_rows[..overlap];
            let all_match = tail
                .iter()
                .zip(head.iter())
                .all(|((sig_a, _), (sig_b, _))| {
                    let min_known = if sig_a.len().max(sig_b.len()) >= 4 {
                        3
                    } else {
                        1
                    };
                    let lcs_ok = row_lcs_known_matches(sig_a, sig_b) >= min_known
                        && row_lcs_similarity(sig_a, sig_b) >= ROW_OVERLAP_MIN_SIMILARITY;
                    lcs_ok || row_positional_overlap_match(sig_a, sig_b)
                });
            if all_match {
                best_overlap = overlap;
                break;
            }
        }

        if viewport_clearly_moved && best_overlap >= screen_rows.len() && screen_rows.len() >= 2 {
            best_overlap = screen_rows.len() - 1;
        }

        let mut incoming = screen_rows.into_iter();
        // Self-healing overlap merge: if a committed overlapping row had an `__unknown__` slot
        // (e.g. transient gold shimmer) that resolved cleanly on the next page, upgrade that slot!
        if best_overlap > 0 {
            let tail_start = self.committed_rows.len() - best_overlap;
            for offset in 0..best_overlap {
                if let Some((new_sigs, new_items)) = incoming.next() {
                    let (old_sigs, old_items) = &mut self.committed_rows[tail_start + offset];
                    if old_sigs.len() == new_sigs.len() && old_items.len() == new_items.len() {
                        for (idx, (ns, ni)) in new_sigs.into_iter().zip(new_items).enumerate() {
                            if old_sigs[idx].asset_id == UNKNOWN_ASSET_ID
                                && ns.asset_id != UNKNOWN_ASSET_ID
                            {
                                old_sigs[idx] = ns;
                                old_items[idx] = ni;
                            }
                        }
                    }
                }
            }
        }

        let new_rows: Vec<_> = incoming.collect();
        let added = new_rows.len();
        if added == 0 {
            // An empty merge only counts toward end-of-list when the viewport did NOT clearly
            // move. A moved page that merely re-shows already committed rows (e.g. a partial
            // `6x1` page after a swallowed swipe) is not evidence of the bottom: counting it made
            // `stalled swipe + partial page` look like 2 empty scrolls and ended a servant scan
            // at 16% (48 of ~340 items).
            if !viewport_clearly_moved {
                self.consecutive_empty_scrolls += 1;
            }
        } else {
            self.consecutive_empty_scrolls = 0;
            self.committed_rows.extend(new_rows);
        }
        added
    }

    /// Returns `true` once 2 consecutive scrolls yield zero new rows (`vision-fgo-cn.md` §4.1).
    pub fn is_at_end(&self) -> bool {
        self.consecutive_empty_scrolls >= 2
    }

    /// Consumes the deduplicator and flattens all committed items in scan order.
    pub fn into_items(self) -> Vec<T> {
        self.committed_rows
            .into_iter()
            .flat_map(|(_, items)| items)
            .collect()
    }
}

/// Positional column-by-column overlap check for rows of identical column count that contain
/// partial `__unknown__` slots (e.g. a 6-card row with 2–3 known cards and 3–4 unrecognized cards).
/// Prevents duplicating the same row across consecutive scrolled pages while strictly rejecting any
/// row that has conflicting known cards in the same column.
fn row_positional_overlap_match(a: &[CellRowSignature], b: &[CellRowSignature]) -> bool {
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    let mut known_matches = 0usize;
    let mut known_mismatches = 0usize;
    let mut compatible_slots = 0usize;
    for (ca, cb) in a.iter().zip(b.iter()) {
        let a_known = ca.asset_id != UNKNOWN_ASSET_ID;
        let b_known = cb.asset_id != UNKNOWN_ASSET_ID;
        match (a_known, b_known) {
            (true, true) => {
                if ca == cb {
                    known_matches += 1;
                    compatible_slots += 1;
                } else {
                    known_mismatches += 1;
                }
            }
            (false, false) => {
                if ca.is_locked == cb.is_locked {
                    compatible_slots += 1;
                }
            }
            // One side resolved while the other was transiently unknown: compatible if lock agrees
            (true, false) | (false, true) => {
                if ca.is_locked == cb.is_locked {
                    compatible_slots += 1;
                }
            }
        }
    }
    let min_known = if a.len() >= 4 { 2 } else { 1 };
    known_mismatches == 0
        && known_matches >= min_known
        && (compatible_slots as f32 / a.len() as f32) >= 0.80
}

/// Counts Longest Common Subsequence matches between two row signatures where `asset_id` is known.
pub fn row_lcs_known_matches(a: &[CellRowSignature], b: &[CellRowSignature]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let is_known_match = a[i - 1].asset_id != UNKNOWN_ASSET_ID && a[i - 1] == b[j - 1];
            if is_known_match {
                dp[i][j] = dp[i - 1][j - 1] + 1;
            } else {
                dp[i][j] = dp[i - 1][j].max(dp[i][j - 1]);
            }
        }
    }
    dp[a.len()][b.len()]
}

/// Computes normalized Longest Common Subsequence similarity `[0.0, 1.0]` between two row signatures.
/// Unknown (`__unknown__`) cells never match each other so unrecognized rows cannot cause false
/// deduplication or premature end-of-list detection.
pub fn row_lcs_similarity(a: &[CellRowSignature], b: &[CellRowSignature]) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let max_len = a.len().max(b.len());
    row_lcs_known_matches(a, b) as f32 / max_len as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id_prefix: &str) -> (Vec<CellRowSignature>, Vec<String>) {
        let sigs: Vec<_> = (0..7)
            .map(|c| CellRowSignature {
                asset_id: format!("{id_prefix}:{c}"),
                level: Some(1),
                is_locked: false,
            })
            .collect();
        let items: Vec<_> = (0..7).map(|c| format!("{id_prefix}:{c}")).collect();
        (sigs, items)
    }

    #[test]
    fn deduplicates_overlapping_screens_and_stops_at_end() {
        let mut dedup = ScrollDeduplicator::new();
        // Page 1: rows 0, 1, 2
        assert_eq!(dedup.merge_screen(vec![row("r0"), row("r1"), row("r2")]), 3);
        // Page 2: overlaps row 2, adds rows 3, 4
        assert_eq!(dedup.merge_screen(vec![row("r2"), row("r3"), row("r4")]), 2);
        // Bottom reached: same screen twice
        assert_eq!(dedup.merge_screen(vec![row("r2"), row("r3"), row("r4")]), 0);
        assert!(!dedup.is_at_end());
        assert_eq!(dedup.merge_screen(vec![row("r2"), row("r3"), row("r4")]), 0);
        assert!(dedup.is_at_end());

        let items = dedup.into_items();
        assert_eq!(items.len(), 5 * 7);
    }

    #[test]
    fn settled_frame_check_respects_0_1_percent_threshold() {
        let a = vec![100u8; 1000 * 4];
        let b = a.clone();
        assert!(is_frame_settled(&a, &b));

        let mut c = a.clone();
        // Change 10 pixels out of 1000 => 1% > 0.1%
        for i in 0..10 {
            c[i * 4] = 200;
        }
        assert!(!is_frame_settled(&a, &c));
    }

    #[test]
    fn unknown_rows_never_falsely_match_or_trigger_end_of_list() {
        let unk_row = || {
            let sigs: Vec<_> = (0..6)
                .map(|_| CellRowSignature {
                    asset_id: UNKNOWN_ASSET_ID.to_owned(),
                    level: None,
                    is_locked: true,
                })
                .collect();
            let items: Vec<_> = (0..6).map(|i| format!("u{i}")).collect();
            (sigs, items)
        };
        assert_eq!(row_lcs_similarity(&unk_row().0, &unk_row().0), 0.0);
        let mut dedup = ScrollDeduplicator::new();
        assert_eq!(dedup.merge_screen(vec![unk_row()]), 1);
        assert_eq!(dedup.merge_screen(vec![unk_row()]), 1);
        assert!(!dedup.is_at_end());
    }

    #[test]
    fn five_of_six_row_overlap_deduplicates_single_shimmer_blink() {
        let make_row = |ids: [&str; 6]| {
            let sigs = ids
                .iter()
                .map(|id| CellRowSignature {
                    asset_id: (*id).to_owned(),
                    level: None,
                    is_locked: true,
                })
                .collect();
            let items = ids.iter().map(|id| (*id).to_owned()).collect();
            (sigs, items)
        };
        let mut dedup = ScrollDeduplicator::new();
        let r0 = make_row(["a", "b", "c", "d", "e", "f"]);
        let r1 = make_row(["g", "h", "i", "j", "k", "l"]);
        let r1_blink = make_row(["g", "h", UNKNOWN_ASSET_ID, "j", "k", "l"]);
        let r2 = make_row(["m", "n", "o", "p", "q", "r"]);
        assert_eq!(dedup.merge_screen(vec![r0, r1]), 2);
        assert_eq!(dedup.merge_screen(vec![r1_blink, r2]), 1);
        assert_eq!(dedup.into_items().len(), 18);
    }

    #[test]
    fn four_of_six_overlap_deduplicates_and_heals_unknown_slots() {
        let make_row = |ids: [&str; 6]| {
            let sigs = ids
                .iter()
                .map(|id| CellRowSignature {
                    asset_id: (*id).to_owned(),
                    level: None,
                    is_locked: true,
                })
                .collect();
            let items = ids.iter().map(|id| (*id).to_owned()).collect();
            (sigs, items)
        };
        let mut dedup = ScrollDeduplicator::new();
        let r0 = make_row(["a", "b", "c", "d", "e", "f"]);
        let r1_blinks = make_row(["g", UNKNOWN_ASSET_ID, "i", "j", UNKNOWN_ASSET_ID, "l"]);
        let r1_clean = make_row(["g", "h", "i", "j", "k", "l"]);
        let r2 = make_row(["m", "n", "o", "p", "q", "r"]);
        assert_eq!(dedup.merge_screen(vec![r0, r1_blinks]), 2);
        assert_eq!(dedup.merge_screen(vec![r1_clean, r2]), 1);
        let items = dedup.into_items();
        assert_eq!(items.len(), 18);
        assert_eq!(items[7], "h");
        assert_eq!(items[10], "k");
    }

    #[test]
    fn homogeneous_exp_wall_advances_when_viewport_moved() {
        let exp_row = || {
            let sigs = (0..6)
                .map(|_| CellRowSignature {
                    asset_id: "exp:9700400".to_owned(),
                    level: None,
                    is_locked: false,
                })
                .collect();
            let items = (0..6).map(|_| "exp:9700400".to_owned()).collect();
            (sigs, items)
        };
        let mut dedup = ScrollDeduplicator::new();
        assert_eq!(
            dedup.merge_screen_with_motion(vec![exp_row(), exp_row()], true),
            2
        );
        // Viewport moved through a wall of identical 4* EXP cards -> adds 1 new row, does NOT stop!
        assert_eq!(
            dedup.merge_screen_with_motion(vec![exp_row(), exp_row()], true),
            1
        );
        assert!(!dedup.is_at_end());
        // Once viewport stops moving -> 0 new rows, triggers end-of-list on 2nd stationary frame
        assert_eq!(
            dedup.merge_screen_with_motion(vec![exp_row(), exp_row()], false),
            0
        );
        assert_eq!(
            dedup.merge_screen_with_motion(vec![exp_row(), exp_row()], false),
            0
        );
        assert!(dedup.is_at_end());
    }

    #[test]
    fn stalled_swipe_plus_moved_partial_page_is_not_end_of_list() {
        let mut dedup = ScrollDeduplicator::new();
        assert_eq!(dedup.merge_screen(vec![row("r0"), row("r1")]), 2);
        // Swipe swallowed: identical page, viewport did not move -> 1 empty scroll.
        assert_eq!(
            dedup.merge_screen_with_motion(vec![row("r0"), row("r1")], false),
            0
        );
        // Next swipe moved the list but only one complete row (already committed) is visible.
        assert_eq!(dedup.merge_screen_with_motion(vec![row("r1")], true), 0);
        assert!(
            !dedup.is_at_end(),
            "a moved partial page must not complete the end signal"
        );
        // The list keeps going afterwards.
        assert_eq!(
            dedup.merge_screen_with_motion(vec![row("r1"), row("r2")], true),
            1
        );
        assert!(!dedup.is_at_end());
        // A genuine bottom (two stationary frames) still ends the scan.
        assert_eq!(
            dedup.merge_screen_with_motion(vec![row("r1"), row("r2")], false),
            0
        );
        assert_eq!(
            dedup.merge_screen_with_motion(vec![row("r1"), row("r2")], false),
            0
        );
        assert!(dedup.is_at_end());
    }

    #[test]
    fn positional_overlap_deduplicates_rows_with_four_unknowns() {
        let make_row = |ids: [&str; 6]| {
            let sigs = ids
                .iter()
                .map(|id| CellRowSignature {
                    asset_id: (*id).to_owned(),
                    level: None,
                    is_locked: true,
                })
                .collect();
            let items = ids.iter().map(|id| (*id).to_owned()).collect();
            (sigs, items)
        };
        let mut dedup = ScrollDeduplicator::new();
        let r0 = make_row([
            "ce:1",
            UNKNOWN_ASSET_ID,
            UNKNOWN_ASSET_ID,
            UNKNOWN_ASSET_ID,
            UNKNOWN_ASSET_ID,
            "ce:6",
        ]);
        let r0_dup = make_row([
            "ce:1",
            UNKNOWN_ASSET_ID,
            UNKNOWN_ASSET_ID,
            UNKNOWN_ASSET_ID,
            UNKNOWN_ASSET_ID,
            "ce:6",
        ]);
        let r1 = make_row(["ce:7", "ce:8", "ce:9", "ce:10", "ce:11", "ce:12"]);
        assert_eq!(dedup.merge_screen(vec![r0]), 1);
        assert_eq!(dedup.merge_screen(vec![r0_dup, r1]), 1);
        assert_eq!(dedup.into_items().len(), 12);
    }
}
