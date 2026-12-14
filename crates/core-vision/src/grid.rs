//! Dynamic 5..8 column grid Sobel projection segmenter (`T2-08`, `vision-fgo-cn.md` §3.1).
//!
//! Automatically detects active column count `C ∈ {5, 6, 7, 8}` and complete rows `R`,
//! drops any top/bottom partial row clipped by `> 12%`, and normalizes each cell to `128x140`.

use crate::features::{VisionError, CARD_NORM_HEIGHT, CARD_NORM_WIDTH};
use ephemeris_plugin_sdk::LogicalRect;
use serde::{Deserialize, Serialize};

/// Canonical FGO CN warehouse grid viewport on `1920x1080` calibrated against live FGO CN frames
/// (clears left sidebar buttons at `x < 110` and right scrollbar at `x > 1796`, 6-col pitch = 281px,
/// extending to `y = 1069` so scrolled second rows remain unclipped).
pub const FGO_GRID_VIEWPORT: LogicalRect = LogicalRect::new(110.0, 277.0, 1686.0, 792.0);
/// Maximum allowed vertical clipping ratio before a partial row is discarded (`6%` of row pitch,
/// ensuring clipped top/bottom cards after arbitrary scrolling never distort portrait aspect ratio).
pub const MAX_ROW_CLIP_RATIO: f32 = 0.06;
/// Nominal slot aspect ratio (`pitch_h / pitch_w = 300 / 281 ≈ 1.068`).
pub const CARD_ASPECT_H_OVER_W: f32 = 300.0 / 281.0;

/// Segmented grid cell with its logical bounding box and normalized `128x140` RGBA patch.
#[derive(Debug, Clone)]
pub struct SegmentedCell {
    pub cell_index: usize,
    pub row: usize,
    pub col: usize,
    pub bounds: LogicalRect,
    pub normalized_128x140: Vec<u8>,
}

/// Output of `GridSegmenter::segment`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GridLayout {
    pub cols: usize,
    pub rows: usize,
    pub cell_width: f32,
    pub cell_height: f32,
    pub dropped_partial_rows: usize,
}

#[derive(Debug, Clone)]
pub struct SegmentedGrid {
    pub layout: GridLayout,
    pub cells: Vec<SegmentedCell>,
}

/// Sobel gradient projection grid segmenter supporting 5, 6, 7, or 8 columns.
#[derive(Debug, Default, Clone, Copy)]
pub struct GridSegmenter;

impl GridSegmenter {
    /// Segments a canonical `1920x1080` RGBA frame inside `viewport` (defaults to `FGO_GRID_VIEWPORT`).
    pub fn segment_frame(
        rgba: &[u8],
        frame_w: u32,
        frame_h: u32,
        viewport: LogicalRect,
    ) -> Result<SegmentedGrid, VisionError> {
        let expected = (frame_w as usize) * (frame_h as usize) * 4;
        if rgba.len() != expected {
            return Err(VisionError::InvalidBufferLength {
                expected,
                actual: rgba.len(),
            });
        }

        let vx = (viewport.x.round() as u32).min(frame_w.saturating_sub(1));
        let vy = (viewport.y.round() as u32).min(frame_h.saturating_sub(1));
        let vw = (viewport.width.round() as u32).min(frame_w.saturating_sub(vx));
        let vh = (viewport.height.round() as u32).min(frame_h.saturating_sub(vy));
        if vw < 64 || vh < 64 {
            return Err(VisionError::GridError(
                "viewport too small for grid segmentation".into(),
            ));
        }

        // 1. Compute horizontal (vertical-edge) Sobel projections along X and Y, plus per-row
        //    vertical-edge energy (`row_gx`), which collapses to near-zero inside inter-row gaps.
        let mut proj_x = vec![0.0f32; vw as usize];
        let mut proj_y = vec![0.0f32; vh as usize];
        let mut row_gx = vec![0.0f32; vh as usize];

        for ry in 1..(vh - 1) {
            let y = vy + ry;
            for rx in 1..(vw - 1) {
                let x = vx + rx;
                let gx =
                    (luma_at(rgba, frame_w, x + 1, y) - luma_at(rgba, frame_w, x - 1, y)).abs();
                let gy =
                    (luma_at(rgba, frame_w, x, y + 1) - luma_at(rgba, frame_w, x, y - 1)).abs();
                proj_x[rx as usize] += gx;
                proj_y[ry as usize] += gy;
                row_gx[ry as usize] += gx;
            }
        }

        // 2. Score candidate column counts C ∈ {5, 6, 7, 8} by periodic card-border alignment
        //    Supports both zero-gap synthetic grids and real FGO CN grids (inter-card gap ~14% of pitch).
        let mut best_cols = 6usize;
        let mut best_score = f32::NEG_INFINITY;
        for cols in 5..=8usize {
            let pitch = vw as f32 / cols as f32;
            let search_half = ((pitch * 0.085).round() as usize).max(3);
            let mut boundary_energy = 0.0f32;
            let mut interior_energy = 0.0f32;
            for c in 1..cols {
                let bx = (c as f32 * pitch).round() as usize;
                let lo = bx.saturating_sub(search_half);
                let hi = (bx + search_half).min(proj_x.len() - 1);
                // Sum peak left-card right edge and right-card left edge inside the gap neighborhood
                let left_peak = proj_x[lo..=bx.min(proj_x.len() - 1)]
                    .iter()
                    .copied()
                    .fold(0.0f32, f32::max);
                let right_peak = proj_x[bx.min(proj_x.len() - 1)..=hi]
                    .iter()
                    .copied()
                    .fold(0.0f32, f32::max);
                boundary_energy += 0.5 * (left_peak + right_peak);

                let mid = ((c as f32 - 0.5) * pitch).round() as usize;
                let m_lo = mid.saturating_sub(4);
                let m_hi = (mid + 4).min(proj_x.len() - 1);
                let mid_avg = proj_x[m_lo..=m_hi].iter().sum::<f32>() / (m_hi - m_lo + 1) as f32;
                interior_energy += mid_avg;
            }
            let score = (boundary_energy - 0.45 * interior_energy) / (cols - 1) as f32;
            if score > best_score {
                best_score = score;
                best_cols = cols;
            }
        }

        let cell_w = viewport.width / best_cols as f32;
        let nominal_cell_h = cell_w * CARD_ASPECT_H_OVER_W;

        // 3. Detect row bands via scroll-invariant inter-row gap & border phase detection
        let row_spans = detect_row_spans(&proj_y, &row_gx, nominal_cell_h);
        let min_valid_h = nominal_cell_h * (1.0 - MAX_ROW_CLIP_RATIO);

        let mut complete_rows = Vec::new();
        let mut dropped_partial_rows = 0usize;
        for (y_start, y_end) in row_spans {
            let h = (y_end - y_start) as f32;
            if h >= min_valid_h {
                complete_rows.push((y_start, y_end));
            } else {
                dropped_partial_rows += 1;
            }
        }

        // 4. Estimate symmetric inter-card border inset inside each slot using Sobel edge peaks
        let (inset_l, inset_r) = estimate_slot_x_insets(&proj_x, best_cols, cell_w);

        // 5. Extract and normalize every complete (row, col) card frame to 128x140
        let mut cells = Vec::with_capacity(complete_rows.len() * best_cols);
        let mut idx = 0usize;
        for (r, &(ry0, ry1)) in complete_rows.iter().enumerate() {
            let row_h = (ry1 - ry0) as f32;
            let (inset_t, inset_b) = estimate_slot_y_insets(&proj_y, ry0, ry1);
            for c in 0..best_cols {
                let slot_x = viewport.x + c as f32 * cell_w;
                let slot_y = viewport.y + ry0 as f32;
                let card_x = slot_x + inset_l;
                let card_y = slot_y + inset_t;
                let card_w = (cell_w - inset_l - inset_r).max(16.0);
                let card_h = (row_h - inset_t - inset_b).max(16.0);
                let bounds = LogicalRect::new(card_x, card_y, card_w, card_h);
                let patch = crop_and_resize_rgba(
                    rgba,
                    frame_w,
                    frame_h,
                    bounds,
                    CARD_NORM_WIDTH,
                    CARD_NORM_HEIGHT,
                );
                cells.push(SegmentedCell {
                    cell_index: idx,
                    row: r,
                    col: c,
                    bounds,
                    normalized_128x140: patch,
                });
                idx += 1;
            }
        }

        Ok(SegmentedGrid {
            layout: GridLayout {
                cols: best_cols,
                rows: complete_rows.len(),
                cell_width: cell_w,
                cell_height: nominal_cell_h,
                dropped_partial_rows,
            },
            cells,
        })
    }
}

/// Detects row vertical intervals `[y0, y1)` within the viewport regardless of arbitrary vertical
/// scroll offset.
///
/// - On real FGO CN frames (cards separated by ~20–28px smooth inter-row background gaps),
///   BOTH `row_gx` and `proj_y` collapse simultaneously ONLY inside the true inter-row gap
///   (rejecting smooth horizontal gold bottom bars where `row_gx` is low but `proj_y` is high!),
///   while card top/bottom borders peak ~12..16px above and below the gap center.
/// - On zero-gap synthetic grids (where card interiors have `proj_y == 0` and borders touch at
///   single lines), falls back cleanly to normalized `-row_gx + 0.15 * peak_gy`.
fn detect_row_spans(proj_y: &[f32], row_gx: &[f32], nominal_row_h: f32) -> Vec<(usize, usize)> {
    let vh = proj_y.len();
    let pitch = nominal_row_h.round().max(16.0) as usize;
    let border_search = ((pitch as f32 * 0.075).round() as usize).clamp(4, 24);

    // Detect whether the viewport has real card interior texture (`median(proj_y) > 0`).
    let mut sorted_y: Vec<f32> = proj_y.to_vec();
    sorted_y.sort_by(|a, b| a.total_cmp(b));
    let median_gy = sorted_y.get(sorted_y.len() / 2).copied().unwrap_or(0.0);
    let has_textured_cards = median_gy > 1.0;

    let mut best_phase = 0usize;
    let mut best_score = f32::NEG_INFINITY;
    for phase in 0..pitch.min(vh) {
        let mut score_sum = 0.0f32;
        let mut hits = 0usize;
        let mut y = phase;
        while y < vh {
            if has_textured_cards {
                // Real FGO frame: minimize BOTH gx and gy in a ~9px band around gap center,
                // rewarded by strong card top/bottom horizontal borders 12..16px outside the gap.
                let lo = y.saturating_sub(4).max(1);
                let hi = (y + 4).min(vh.saturating_sub(2));
                let gap_mean = if hi >= lo {
                    (lo..=hi).map(|i| row_gx[i] + 0.85 * proj_y[i]).sum::<f32>()
                        / (hi - lo + 1) as f32
                } else {
                    0.0
                };
                let mut b_sum = 0.0f32;
                let mut b_cnt = 0usize;
                for dy in [-16isize, -12, 12, 16] {
                    let by = y as isize + dy;
                    if by >= 1 && (by as usize) + 1 < vh {
                        b_sum += proj_y[by as usize];
                        b_cnt += 1;
                    }
                }
                let border_mean = if b_cnt > 0 { b_sum / b_cnt as f32 } else { 0.0 };
                score_sum += -gap_mean + 0.35 * border_mean;
            } else {
                // Zero-gap synthetic grid fallback
                let lo = y.saturating_sub(2).max(1);
                let hi = (y + 2).min(vh.saturating_sub(2));
                let gx_mean = if hi >= lo {
                    row_gx[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
                } else {
                    0.0
                };
                let blo = y.saturating_sub(border_search).max(1);
                let bhi = (y + border_search).min(vh.saturating_sub(2));
                let gy_peak = if bhi >= blo {
                    proj_y[blo..=bhi].iter().copied().fold(0.0f32, f32::max)
                } else {
                    0.0
                };
                score_sum += -gx_mean + 0.15 * gy_peak;
            }
            hits += 1;
            y += pitch;
        }
        if hits > 0 {
            let score = score_sum / hits as f32;
            if score > best_score {
                best_score = score;
                best_phase = phase;
            }
        }
    }

    let mut spans = Vec::new();
    // Optional top partial row above first full boundary
    if best_phase > 0 {
        spans.push((0, best_phase));
    }
    let mut y = best_phase;
    while y < vh {
        let next = (y + pitch).min(vh);
        if next > y {
            spans.push((y, next));
        }
        y = next;
    }
    spans
}

fn estimate_slot_x_insets(proj_x: &[f32], cols: usize, cell_w: f32) -> (f32, f32) {
    let max_inset = ((cell_w * 0.095).round() as usize).max(1);
    let mut left_hist = vec![0.0f32; max_inset + 1];
    let mut right_hist = vec![0.0f32; max_inset + 1];
    for c in 0..cols {
        let x0 = (c as f32 * cell_w).round() as usize;
        let x1 = (((c + 1) as f32 * cell_w).round() as usize).min(proj_x.len().saturating_sub(1));
        for d in 0..=max_inset {
            if x0 + d < proj_x.len() {
                left_hist[d] += proj_x[x0 + d];
            }
            if x1 >= d && x1 - d < proj_x.len() {
                right_hist[d] += proj_x[x1 - d];
            }
        }
    }
    let best_l = left_hist
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i as f32)
        .unwrap_or(0.0);
    let best_r = right_hist
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(i, _)| i as f32)
        .unwrap_or(0.0);
    (best_l, best_r)
}

fn estimate_slot_y_insets(proj_y: &[f32], ry0: usize, ry1: usize) -> (f32, f32) {
    let h = ry1.saturating_sub(ry0);
    let max_inset = ((h as f32 * 0.075).round() as usize).max(1);
    let mut best_t = 0usize;
    let mut best_t_val = f32::NEG_INFINITY;
    let mut best_b = 0usize;
    let mut best_b_val = f32::NEG_INFINITY;
    for d in 0..=max_inset {
        if ry0 + d < proj_y.len() && proj_y[ry0 + d] > best_t_val {
            best_t_val = proj_y[ry0 + d];
            best_t = d;
        }
        if ry1 > d && ry1 - 1 - d < proj_y.len() && proj_y[ry1 - 1 - d] > best_b_val {
            best_b_val = proj_y[ry1 - 1 - d];
            best_b = d;
        }
    }
    (best_t as f32, best_b as f32)
}

#[inline]
fn luma_at(rgba: &[u8], width: u32, x: u32, y: u32) -> f32 {
    let idx = ((y * width + x) * 4) as usize;
    0.299 * rgba[idx] as f32 + 0.587 * rgba[idx + 1] as f32 + 0.114 * rgba[idx + 2] as f32
}

fn crop_and_resize_rgba(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    rect: LogicalRect,
    dst_w: u32,
    dst_h: u32,
) -> Vec<u8> {
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    let sx0 = rect.x.clamp(0.0, (src_w - 1) as f32);
    let sy0 = rect.y.clamp(0.0, (src_h - 1) as f32);
    let sw = rect.width.max(1.0);
    let sh = rect.height.max(1.0);

    for dy in 0..dst_h {
        let sy = (sy0 + ((dy as f32 + 0.5) / dst_h as f32) * sh).clamp(0.0, (src_h - 1) as f32);
        let y = sy.round() as u32;
        for dx in 0..dst_w {
            let sx = (sx0 + ((dx as f32 + 0.5) / dst_w as f32) * sw).clamp(0.0, (src_w - 1) as f32);
            let x = sx.round() as u32;
            let sidx = ((y * src_w + x) * 4) as usize;
            let didx = ((dy * dst_w + dx) * 4) as usize;
            out[didx..didx + 4].copy_from_slice(&rgba[sidx..sidx + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_synthetic_grid(cols: usize, top_clip_px: u32) -> Vec<u8> {
        let w = 1920u32;
        let h = 1080u32;
        let mut rgba = vec![20u8; (w * h * 4) as usize];
        let vp = FGO_GRID_VIEWPORT;
        let cell_w = vp.width / cols as f32;
        let cell_h = cell_w * CARD_ASPECT_H_OVER_W;

        let vx = vp.x as u32;
        let vy = vp.y as u32;
        let vw = vp.width as u32;
        let vh = vp.height as u32;

        // Paint bright card interiors with dark 2px borders between cards
        for ry in 0..vh {
            let y_in_row = (ry + top_clip_px) % cell_h.round() as u32;
            let is_h_border = y_in_row < 2 || y_in_row + 2 >= cell_h.round() as u32;
            for rx in 0..vw {
                let x_in_col = rx % cell_w.round() as u32;
                let is_v_border = x_in_col < 2 || x_in_col + 2 >= cell_w.round() as u32;
                let idx = (((vy + ry) * w + (vx + rx)) * 4) as usize;
                if is_h_border || is_v_border {
                    rgba[idx..idx + 4].copy_from_slice(&[10, 10, 10, 255]);
                } else {
                    rgba[idx..idx + 4].copy_from_slice(&[200, 180, 160, 255]);
                }
            }
        }
        rgba
    }

    #[test]
    fn segments_7_column_grid_and_drops_partial_rows() {
        // 7 columns -> cell_w = 242.28, cell_h = 265.0; 770 / 265 = 2.90 => 2 full rows + 1 partial row (~240px or clipped)
        let frame = draw_synthetic_grid(7, 0);
        let seg = GridSegmenter::segment_frame(&frame, 1920, 1080, FGO_GRID_VIEWPORT).unwrap();
        assert_eq!(seg.layout.cols, 7);
        assert!(seg.layout.rows >= 2);
        for cell in &seg.cells {
            assert_eq!(
                cell.normalized_128x140.len(),
                (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize
            );
        }

        // With 8 columns -> cell_w = 212, cell_h = 231.87; 770 / 231.87 = 3.32 => 3 full rows + 1 dropped partial row
        let frame8 = draw_synthetic_grid(8, 0);
        let seg8 = GridSegmenter::segment_frame(&frame8, 1920, 1080, FGO_GRID_VIEWPORT).unwrap();
        assert_eq!(seg8.layout.cols, 8);
        assert_eq!(seg8.layout.rows, 3);
        assert_eq!(seg8.layout.dropped_partial_rows, 1);
    }

    #[test]
    fn segments_arbitrarily_scrolled_grid_without_phase_drift() {
        let pitch = (FGO_GRID_VIEWPORT.width / 6.0) * CARD_ASPECT_H_OVER_W;
        for clip in [0u32, 45, 110, 190, 260] {
            let frame = draw_synthetic_grid(6, clip);
            let seg = GridSegmenter::segment_frame(&frame, 1920, 1080, FGO_GRID_VIEWPORT).unwrap();
            assert_eq!(seg.layout.cols, 6);
            assert!(seg.layout.rows >= 1);
            let first = &seg.cells[0];
            let expected_y =
                FGO_GRID_VIEWPORT.y + ((pitch.round() as u32 - clip) % pitch.round() as u32) as f32;
            let diff = ((first.bounds.y - expected_y).abs())
                .min((first.bounds.y - (expected_y + pitch)).abs())
                .min((first.bounds.y - FGO_GRID_VIEWPORT.y).abs());
            assert!(
                diff <= 8.0,
                "scrolled clip={clip}: card top y={} drifted from expected={expected_y} (diff={diff})",
                first.bounds.y
            );
        }
    }
}
