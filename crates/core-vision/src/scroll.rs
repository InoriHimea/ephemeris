//! Inertia-free scroll deduplicator (`T2-11`, `vision-fgo-cn.md` §4.1).
//!
//! - Terminal dwell `150ms` parameter for scroll gestures
//! - Static-frame convergence check (`pixel_diff_ratio < 0.001`)
//! - Tail-to-head row alignment using `(asset_id, level, is_locked)` signatures

use ephemeris_plugin_sdk::UNKNOWN_ASSET_ID;
use serde::{Deserialize, Serialize};

/// Required terminal hold duration before pointer-up to cancel Android list fling (`150ms`).
pub const SCROLL_END_HOLD_MS: u64 = 150;
/// Maximum pixel difference ratio between two consecutive frames to consider screen stationary (`0.1%`).
pub const STATIC_FRAME_MAX_DIFF_RATIO: f32 = 0.001;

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
    /// longest suffix-prefix overlap (with LCS similarity fallback >= 85%) and appends only new rows.
    /// Returns the number of newly appended rows.
    pub fn merge_screen(&mut self, screen_rows: Vec<(Vec<CellRowSignature>, Vec<T>)>) -> usize {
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
                .all(|((sig_a, _), (sig_b, _))| row_lcs_similarity(sig_a, sig_b) >= 0.85);
            if all_match {
                best_overlap = overlap;
                break;
            }
        }

        let new_rows: Vec<_> = screen_rows.into_iter().skip(best_overlap).collect();
        let added = new_rows.len();
        if added == 0 {
            self.consecutive_empty_scrolls += 1;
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

/// Computes normalized Longest Common Subsequence similarity `[0.0, 1.0]` between two row signatures.
/// Unknown (`__unknown__`) cells never match each other so unrecognized rows cannot cause false
/// deduplication or premature end-of-list detection.
pub fn row_lcs_similarity(a: &[CellRowSignature], b: &[CellRowSignature]) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let max_len = a.len().max(b.len());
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
    dp[a.len()][b.len()] as f32 / max_len as f32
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
}
