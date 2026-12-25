//! Automatic UI element detection and region cropping on `1920x1080` game frames.
//!
//! Extracts actionable UI elements and visual condition anchors from normalized `16:9` frames:
//! - **Buttons (`Button`)**: Chromatic/gold primary buttons, stone/framed dialog & list buttons,
//!   and corner close (`X`) / back (`<`) icon buttons -> primarily for `ui_action` taps & state checks.
//! - **Title Headers (`TitleHeader`)**: Top-bar screen titles and centered modal/popup header strips
//!   -> primarily for `if_condition` screen/dialog identity checks.
//! - **Badges (`BadgeIndicator`)**: Bright red notification dots and corner badges
//!   -> primarily for `if_condition` claimable/unread checks.
//! - **Price Guards (`PriceGuard`)**: Paid-currency crystal/diamond price rows inside dialogs/cards
//!   -> primarily for `if_condition` zero-paid-currency guardrails.

use crate::template::GlyphTemplate;
use crate::ui_primitives::{
    detect_diamond_icon_in_rect, detect_red_dot_in_rect, is_button_enabled,
    sample_region_color_stats, RegionColorStats,
};
use ephemeris_plugin_sdk::{LogicalRect, LOGICAL_HEIGHT, LOGICAL_WIDTH};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Logical grid cell size (`4x4` logical pixels -> `480 x 270` cells across `1920x1080`).
const CELL_PX: usize = 4;
const GRID_W: usize = (LOGICAL_WIDTH as usize) / CELL_PX;
const GRID_H: usize = (LOGICAL_HEIGHT as usize) / CELL_PX;
/// Maximum number of auto-detected candidates returned per frame after NMS.
const MAX_EXTRACTED_ELEMENTS: usize = 24;

/// Semantic category of an extracted or user-cropped UI element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiElementKind {
    Button,
    TitleHeader,
    BadgeIndicator,
    PriceGuard,
}

impl UiElementKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Button => "button",
            Self::TitleHeader => "title_header",
            Self::BadgeIndicator => "badge_indicator",
            Self::PriceGuard => "price_guard",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "title_header" | "title" | "header" => Self::TitleHeader,
            "badge_indicator" | "badge" | "red_dot" => Self::BadgeIndicator,
            "price_guard" | "price" | "diamond" => Self::PriceGuard,
            _ => Self::Button,
        }
    }

    pub const fn default_usage(self) -> SuggestedUsage {
        match self {
            Self::Button => SuggestedUsage::Both,
            Self::TitleHeader | Self::BadgeIndicator | Self::PriceGuard => {
                SuggestedUsage::ConditionIf
            }
        }
    }
}

/// Recommended script usage for an extracted visual element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestedUsage {
    ActionTap,
    ConditionIf,
    Both,
}

impl SuggestedUsage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ActionTap => "action_tap",
            Self::ConditionIf => "condition_if",
            Self::Both => "both",
        }
    }
}

/// Full visual inspection and crop metadata for a candidate or manually selected UI region.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedUiElement {
    pub candidate_id: String,
    pub kind: UiElementKind,
    pub suggested_usage: SuggestedUsage,
    pub suggested_label: String,
    /// Bounding box in canonical `1920x1080` logical coordinates.
    pub rect: LogicalRect,
    /// Default padded search window in `1920x1080` logical coordinates.
    pub search_rect: LogicalRect,
    /// Detection saliency score (`0.0..=1.0`).
    pub confidence: f32,
    /// Whether `GlyphTemplate::from_rgba` succeeded (sufficient interior stroke contrast).
    pub glyph_valid: bool,
    /// Recommended minimum NCC threshold when matching via `GlyphTemplate`.
    pub recommended_min_score: f32,
    /// Whether the region exhibits an active warm-gold button fill signature.
    pub is_gold_active: bool,
    /// Whether `is_button_enabled` considers the region chromatic/bright rather than greyed out.
    pub button_enabled: bool,
    /// Whether a bright notification red dot is present inside `rect`.
    pub has_red_dot: bool,
    /// Whether a cyan/blue/pink paid-currency diamond icon is detected inside `rect`.
    pub has_diamond_icon: bool,
    pub color_stats: RegionColorStats,
}

/// Clamps and pads a `LogicalRect` to at least `min_w x min_h` within `1920x1080`.
pub fn sanitize_logical_rect(rect: LogicalRect, min_w: f32, min_h: f32) -> Option<LogicalRect> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
    {
        return None;
    }
    let lw = LOGICAL_WIDTH;
    let lh = LOGICAL_HEIGHT;
    let cx = (rect.x + rect.width * 0.5).clamp(0.0, lw);
    let cy = (rect.y + rect.height * 0.5).clamp(0.0, lh);
    let w = rect.width.max(min_w).min(lw);
    let h = rect.height.max(min_h).min(lh);
    let x = (cx - w * 0.5).clamp(0.0, (lw - w).max(0.0)).round();
    let y = (cy - h * 0.5).clamp(0.0, (lh - h).max(0.0)).round();
    Some(LogicalRect::new(x, y, w.round(), h.round()))
}

/// Expands `rect` by `(pad_x, pad_y)` on each side and clamps inside `1920x1080`.
pub fn default_search_window_for_rect(rect: LogicalRect, pad_x: f32, pad_y: f32) -> LogicalRect {
    let lw = LOGICAL_WIDTH;
    let lh = LOGICAL_HEIGHT;
    let x0 = (rect.x - pad_x.max(0.0)).clamp(0.0, lw);
    let y0 = (rect.y - pad_y.max(0.0)).clamp(0.0, lh);
    let x1 = (rect.x + rect.width + pad_x.max(0.0)).clamp(0.0, lw);
    let y1 = (rect.y + rect.height + pad_y.max(0.0)).clamp(0.0, lh);
    LogicalRect::new(
        x0.round(),
        y0.round(),
        (x1 - x0).max(16.0).round(),
        (y1 - y0).max(16.0).round(),
    )
}

/// Crops a `1920x1080` logical rectangle from an RGBA8 frame of arbitrary `width x height`.
pub fn crop_logical_rect_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> Option<(Vec<u8>, u32, u32)> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if width == 0 || height == 0 || rgba.len() < expected {
        return None;
    }
    let clean = sanitize_logical_rect(rect, 8.0, 8.0)?;
    let sx = width as f64 / LOGICAL_WIDTH as f64;
    let sy = height as f64 / LOGICAL_HEIGHT as f64;
    let x0 = ((clean.x as f64) * sx).floor().clamp(0.0, width as f64) as u32;
    let y0 = ((clean.y as f64) * sy).floor().clamp(0.0, height as f64) as u32;
    let x1 = (((clean.x + clean.width) as f64) * sx)
        .ceil()
        .clamp(0.0, width as f64) as u32;
    let y1 = (((clean.y + clean.height) as f64) * sy)
        .ceil()
        .clamp(0.0, height as f64) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let cw = x1 - x0;
    let ch = y1 - y0;
    let mut out = Vec::with_capacity((cw as usize) * (ch as usize) * 4);
    for y in y0..y1 {
        let row_start = ((y as usize) * (width as usize) + (x0 as usize)) * 4;
        let row_end = row_start + (cw as usize) * 4;
        out.extend_from_slice(&rgba[row_start..row_end]);
    }
    Some((out, cw, ch))
}

/// Evaluates whether `rect` looks like an active warm-gold action button (non-greyed).
pub fn compute_warm_gold_ratio(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> (bool, f32) {
    let Some((crop, cw, ch)) = crop_logical_rect_rgba(rgba, width, height, rect) else {
        return (false, 0.0);
    };
    let total = (cw as usize) * (ch as usize);
    if total == 0 {
        return (false, 0.0);
    }
    let mut warm_pixels = 0usize;
    let mut luma_sum = 0.0f64;
    for px in crop.as_chunks::<4>().0.iter().take(total) {
        let r = px[0];
        let g = px[1];
        let b = px[2];
        let luma = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
        luma_sum += luma;
        if i32::from(r) - i32::from(b) >= 26
            && i32::from(g) - i32::from(b) >= 10
            && i32::from(r) >= i32::from(g) - 18
        {
            warm_pixels += 1;
        }
    }
    let mean_luma = (luma_sum / total as f64) as f32;
    let warm_ratio = warm_pixels as f32 / total as f32;
    let active = warm_ratio >= 0.52 && (100.0..=232.0).contains(&mean_luma);
    (active, warm_ratio)
}

/// Analyzes an arbitrary `1920x1080` rectangle (auto-detected or manually drawn by the user)
/// and produces complete `ExtractedUiElement` diagnostics.
#[allow(clippy::too_many_arguments)]
pub fn analyze_region_as_element(
    rgba: &[u8],
    width: u32,
    height: u32,
    candidate_id: impl Into<String>,
    kind: UiElementKind,
    label: Option<String>,
    rect: LogicalRect,
    pad_x: f32,
    pad_y: f32,
    confidence: f32,
) -> Option<ExtractedUiElement> {
    let clean_rect = sanitize_logical_rect(rect, 16.0, 16.0)?;
    let (crop, cw, ch) = crop_logical_rect_rgba(rgba, width, height, clean_rect)?;
    let glyph_valid = GlyphTemplate::from_rgba(&crop, cw, ch).is_some();
    let color_stats = sample_region_color_stats(rgba, width, height, clean_rect);
    let enabled_probe = is_button_enabled(rgba, width, height, clean_rect);
    let red_dot = detect_red_dot_in_rect(rgba, width, height, clean_rect);
    let diamond = detect_diamond_icon_in_rect(rgba, width, height, clean_rect);
    let (is_gold_active, _) = compute_warm_gold_ratio(rgba, width, height, clean_rect);

    let recommended_min_score = match kind {
        UiElementKind::Button => 0.60,
        UiElementKind::TitleHeader => 0.62,
        UiElementKind::BadgeIndicator | UiElementKind::PriceGuard => 0.65,
    };

    let cx = (clean_rect.x + clean_rect.width * 0.5).round() as i32;
    let cy = (clean_rect.y + clean_rect.height * 0.5).round() as i32;
    let auto_label = label.unwrap_or_else(|| match kind {
        UiElementKind::Button => {
            if is_gold_active {
                format!("金色按钮 ({cx},{cy})")
            } else if clean_rect.x >= 1650.0 && clean_rect.y <= 155.0 {
                format!("右上关闭按钮 ({cx},{cy})")
            } else if clean_rect.x <= 210.0 && clean_rect.y <= 130.0 {
                format!("左上返回按钮 ({cx},{cy})")
            } else if clean_rect.y >= 930.0 {
                format!("底栏/底部按钮 ({cx},{cy})")
            } else {
                format!("操作按钮 ({cx},{cy})")
            }
        }
        UiElementKind::TitleHeader => format!("标题/文字判定区 ({cx},{cy})"),
        UiElementKind::BadgeIndicator => format!("红点/状态角标 ({cx},{cy})"),
        UiElementKind::PriceGuard => format!("价格/钻石护栏区 ({cx},{cy})"),
    });

    let suggested_usage = match kind {
        UiElementKind::Button => {
            if diamond.diamond_detected {
                SuggestedUsage::ConditionIf
            } else {
                SuggestedUsage::Both
            }
        }
        UiElementKind::TitleHeader | UiElementKind::BadgeIndicator | UiElementKind::PriceGuard => {
            SuggestedUsage::ConditionIf
        }
    };

    Some(ExtractedUiElement {
        candidate_id: candidate_id.into(),
        kind,
        suggested_usage,
        suggested_label: auto_label,
        rect: clean_rect,
        search_rect: default_search_window_for_rect(clean_rect, pad_x, pad_y),
        confidence: confidence.clamp(0.0, 1.0),
        glyph_valid,
        recommended_min_score,
        is_gold_active,
        button_enabled: enabled_probe.enabled || is_gold_active,
        has_red_dot: red_dot.present,
        has_diamond_icon: diamond.diamond_detected,
        color_stats,
    })
}

#[derive(Clone, Copy, Default)]
struct CellSummary {
    luma: f32,
    edge_h: f32,
    edge_v: f32,
    warm_gold: bool,
    chromatic_btn: bool,
    red_badge: bool,
    crystal_icon: bool,
}

#[derive(Clone)]
struct RawProposal {
    kind: UiElementKind,
    rect: LogicalRect,
    score: f32,
    label_override: Option<String>,
}

/// Automatically detects candidate buttons, title headers, red-dot badges, and paid-price regions
/// on an RGBA8 game frame (normalized `1920x1080` or proportional `16:9`).
pub fn extract_ui_elements(rgba: &[u8], width: u32, height: u32) -> Vec<ExtractedUiElement> {
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if width < 320 || height < 180 || rgba.len() < expected {
        return Vec::new();
    }

    let grid = build_cell_grid(rgba, width as usize, height as usize);
    let mut proposals = Vec::new();

    // 1. Chromatic & Gold primary action buttons
    detect_chromatic_buttons(&grid, &mut proposals);

    // 2. Framed stone / light / dark buttons & corner close/back icons
    detect_framed_and_corner_buttons(&grid, &mut proposals);

    // 3. Top-bar & centered modal title headers
    detect_title_headers(&grid, &mut proposals);

    // 4. Paid-currency crystal/diamond price rows (excluding top-right HUD balance bar)
    detect_price_guards(&grid, &mut proposals);

    // 5. Notification red-dot badges
    detect_red_dot_badges(&grid, &mut proposals);

    // Non-maximum suppression & quality ranking
    let kept = suppress_overlapping_proposals(proposals);

    let mut out = Vec::with_capacity(kept.len().min(MAX_EXTRACTED_ELEMENTS));
    let (mut n_btn, mut n_hdr, mut n_badge, mut n_price) = (0usize, 0usize, 0usize, 0usize);

    for prop in kept {
        if out.len() >= MAX_EXTRACTED_ELEMENTS {
            break;
        }
        let (prefix, idx_ref, pad_x, pad_y) = match prop.kind {
            UiElementKind::Button => ("btn", &mut n_btn, 36.0, 28.0),
            UiElementKind::TitleHeader => ("hdr", &mut n_hdr, 40.0, 24.0),
            UiElementKind::BadgeIndicator => ("badge", &mut n_badge, 24.0, 24.0),
            UiElementKind::PriceGuard => ("price", &mut n_price, 42.0, 26.0),
        };
        *idx_ref += 1;
        let cid = format!("{prefix}_{:02}", *idx_ref);
        if let Some(elem) = analyze_region_as_element(
            rgba,
            width,
            height,
            cid,
            prop.kind,
            prop.label_override,
            prop.rect,
            pad_x,
            pad_y,
            prop.score,
        ) {
            // For buttons & title headers, require either valid glyph structure or strong badge/price signal
            if matches!(
                prop.kind,
                UiElementKind::Button | UiElementKind::TitleHeader
            ) && !elem.glyph_valid
                && elem.color_stats.luma_std < 8.0
            {
                *idx_ref -= 1;
                continue;
            }
            out.push(elem);
        } else {
            *idx_ref -= 1;
        }
    }

    out
}

fn build_cell_grid(rgba: &[u8], w: usize, h: usize) -> Vec<CellSummary> {
    let mut grid = vec![CellSummary::default(); GRID_W * GRID_H];
    let sx = w as f64 / LOGICAL_WIDTH as f64;
    let sy = h as f64 / LOGICAL_HEIGHT as f64;

    for cy in 0..GRID_H {
        let py0 = ((cy * CELL_PX) as f64 * sy).floor() as usize;
        let py1 = ((((cy + 1) * CELL_PX) as f64 * sy).ceil() as usize)
            .max(py0 + 1)
            .min(h);
        for cx in 0..GRID_W {
            let px0 = ((cx * CELL_PX) as f64 * sx).floor() as usize;
            let px1 = ((((cx + 1) * CELL_PX) as f64 * sx).ceil() as usize)
                .max(px0 + 1)
                .min(w);

            let mut sum_luma = 0.0f32;
            let mut sum_sat = 0.0f32;
            let mut sum_eh = 0.0f32;
            let mut sum_ev = 0.0f32;
            let mut count = 0u32;
            let mut warm_cnt = 0u32;
            let mut red_cnt = 0u32;
            let mut crystal_cnt = 0u32;

            for py in py0..py1 {
                let row = py * w * 4;
                let next_row = (py + 1).min(h - 1) * w * 4;
                for px in px0..px1 {
                    let i = row + px * 4;
                    let r = rgba[i];
                    let g = rgba[i + 1];
                    let b = rgba[i + 2];
                    let luma = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
                    let max_c = r.max(g).max(b);
                    let min_c = r.min(g).min(b);
                    let sat = if max_c == 0 {
                        0.0
                    } else {
                        f32::from(max_c - min_c) / f32::from(max_c)
                    };

                    let nx = (px + 1).min(w - 1);
                    let ir = row + nx * 4;
                    let luma_r = 0.299 * f32::from(rgba[ir])
                        + 0.587 * f32::from(rgba[ir + 1])
                        + 0.114 * f32::from(rgba[ir + 2]);

                    let id = next_row + px * 4;
                    let luma_d = 0.299 * f32::from(rgba[id])
                        + 0.587 * f32::from(rgba[id + 1])
                        + 0.114 * f32::from(rgba[id + 2]);

                    sum_luma += luma;
                    sum_sat += sat;
                    sum_ev += (luma - luma_r).abs();
                    sum_eh += (luma - luma_d).abs();
                    count += 1;

                    if i32::from(r) - i32::from(b) >= 28
                        && i32::from(g) - i32::from(b) >= 10
                        && i32::from(r) >= i32::from(g) - 18
                        && (90.0..=238.0).contains(&luma)
                    {
                        warm_cnt += 1;
                    }
                    if r >= 175 && i32::from(r) - i32::from(g.max(b)) >= 85 && sat >= 0.52 {
                        red_cnt += 1;
                    }
                    let is_cyan =
                        b >= 185 && g >= 145 && i32::from(b) - i32::from(r) >= 45 && sat >= 0.28;
                    let is_pink = r >= 195
                        && b >= 185
                        && g >= 120
                        && sat >= 0.22
                        && i32::from(b) - i32::from(g) >= 25;
                    if is_cyan || is_pink {
                        crystal_cnt += 1;
                    }
                }
            }

            let inv = 1.0 / (count.max(1) as f32);
            let mean_luma = sum_luma * inv;
            let mean_sat = sum_sat * inv;
            let warm_gold = (warm_cnt * 2) >= count;
            let chromatic_btn = warm_gold
                || (mean_sat >= 0.30
                    && (62.0..=232.0).contains(&mean_luma)
                    && (red_cnt * 2) < count);

            grid[cy * GRID_W + cx] = CellSummary {
                luma: mean_luma,
                edge_h: sum_eh * inv,
                edge_v: sum_ev * inv,
                warm_gold,
                chromatic_btn,
                red_badge: (red_cnt * 3) >= count.max(3),
                crystal_icon: (crystal_cnt * 3) >= count.max(3),
            };
        }
    }
    grid
}

struct CellCluster {
    min_x: usize,
    min_y: usize,
    max_x: usize,
    max_y: usize,
    area: usize,
}

/// 8-connected components over a boolean mask on `GRID_W x GRID_H`.
fn connected_components(mask: &[bool]) -> Vec<CellCluster> {
    let mut visited = vec![false; GRID_W * GRID_H];
    let mut clusters = Vec::new();
    let mut q = VecDeque::new();

    for y in 0..GRID_H {
        for x in 0..GRID_W {
            let idx = y * GRID_W + x;
            if !mask[idx] || visited[idx] {
                continue;
            }
            visited[idx] = true;
            q.push_back((x, y));
            let (mut min_x, mut max_x, mut min_y, mut max_y, mut area) = (x, x, y, y, 0usize);

            while let Some((cx, cy)) = q.pop_front() {
                area += 1;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                let y0 = cy.saturating_sub(1);
                let y1 = (cy + 1).min(GRID_H - 1);
                let x0 = cx.saturating_sub(1);
                let x1 = (cx + 1).min(GRID_W - 1);
                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        let nidx = ny * GRID_W + nx;
                        if mask[nidx] && !visited[nidx] {
                            visited[nidx] = true;
                            q.push_back((nx, ny));
                        }
                    }
                }
            }

            clusters.push(CellCluster {
                min_x,
                min_y,
                max_x,
                max_y,
                area,
            });
        }
    }
    clusters
}

/// Morphological closing (dilate then erode by `(rx, ry)` cells) so text strokes inside a button
/// or space between CJK characters do not split a single element into fragments.
fn close_mask(mask: &[bool], rx: usize, ry: usize) -> Vec<bool> {
    let dilate = |src: &[bool], val: bool| -> Vec<bool> {
        let mut dst = vec![!val; GRID_W * GRID_H];
        for y in 0..GRID_H {
            for x in 0..GRID_W {
                if src[y * GRID_W + x] == val {
                    let y0 = y.saturating_sub(ry);
                    let y1 = (y + ry).min(GRID_H - 1);
                    let x0 = x.saturating_sub(rx);
                    let x1 = (x + rx).min(GRID_W - 1);
                    for ny in y0..=y1 {
                        for nx in x0..=x1 {
                            dst[ny * GRID_W + nx] = val;
                        }
                    }
                }
            }
        }
        dst
    };
    let dilated = dilate(mask, true);
    dilate(&dilated, false)
}

fn cluster_to_padded_rect(c: &CellCluster, pad_px: f32) -> LogicalRect {
    let x = (c.min_x * CELL_PX) as f32 - pad_px;
    let y = (c.min_y * CELL_PX) as f32 - pad_px;
    let w = ((c.max_x - c.min_x + 1) * CELL_PX) as f32 + 2.0 * pad_px;
    let h = ((c.max_y - c.min_y + 1) * CELL_PX) as f32 + 2.0 * pad_px;
    sanitize_logical_rect(LogicalRect::new(x, y, w, h), 20.0, 20.0)
        .unwrap_or_else(|| LogicalRect::new(0.0, 0.0, 20.0, 20.0))
}

fn interior_stroke_energy(grid: &[CellSummary], c: &CellCluster) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0usize;
    for y in c.min_y..=c.max_y {
        for x in c.min_x..=c.max_x {
            let cell = grid[y * GRID_W + x];
            sum += cell.edge_h + cell.edge_v;
            n += 1;
        }
    }
    if n == 0 {
        0.0
    } else {
        sum / n as f32
    }
}

fn detect_chromatic_buttons(grid: &[CellSummary], out: &mut Vec<RawProposal>) {
    let raw_mask: Vec<bool> = grid.iter().map(|c| c.chromatic_btn).collect();
    let closed = close_mask(&raw_mask, 2, 1);

    for c in connected_components(&closed) {
        let bw = (c.max_x - c.min_x + 1) * CELL_PX;
        let bh = (c.max_y - c.min_y + 1) * CELL_PX;
        if !(60..=440).contains(&bw) || !(32..=132).contains(&bh) {
            continue;
        }
        let aspect = bw as f32 / bh as f32;
        if !(1.15..=8.0).contains(&aspect) {
            continue;
        }
        let box_cells = (c.max_x - c.min_x + 1) * (c.max_y - c.min_y + 1);
        let fill = c.area as f32 / box_cells.max(1) as f32;
        if fill < 0.48 {
            continue;
        }
        let stroke = interior_stroke_energy(grid, &c);
        if stroke < 5.5 {
            continue;
        }
        let gold_cells = (c.min_y..=c.max_y)
            .flat_map(|y| (c.min_x..=c.max_x).map(move |x| grid[y * GRID_W + x].warm_gold))
            .filter(|g| *g)
            .count();
        let is_gold = gold_cells * 2 >= box_cells;
        let score = (0.62 + (stroke / 80.0).min(0.25) + if is_gold { 0.12 } else { 0.0 }).min(0.99);
        out.push(RawProposal {
            kind: UiElementKind::Button,
            rect: cluster_to_padded_rect(&c, 6.0),
            score,
            label_override: None,
        });
    }
}

fn detect_framed_and_corner_buttons(grid: &[CellSummary], out: &mut Vec<RawProposal>) {
    // A. Rectangular stone/grey/framed buttons: horizontal border lines at top & bottom + crisp center label
    // Scan rows for horizontal edge segments of length 16..96 cells (64..384 px)
    let mut visited_boxes: Vec<LogicalRect> = Vec::new();
    for top_y in 20..(GRID_H - 12) {
        let mut x = 8usize;
        while x < GRID_W - 20 {
            if grid[top_y * GRID_W + x].edge_h < 11.0 {
                x += 1;
                continue;
            }
            let start_x = x;
            while x < GRID_W - 4 && grid[top_y * GRID_W + x].edge_h >= 8.5 {
                x += 1;
            }
            let span_cells = x - start_x;
            let span_px = span_cells * CELL_PX;
            if !(68..=380).contains(&span_px) {
                continue;
            }
            // Look for matching bottom horizontal edge 9..26 cells (36..104 px) below
            let mut best_bot: Option<(usize, f32)> = None;
            for bot_y in (top_y + 9)..=(top_y + 26).min(GRID_H - 2) {
                let mut bot_sum = 0.0f32;
                let mut strong = 0usize;
                for bx in start_x..x {
                    let e = grid[bot_y * GRID_W + bx].edge_h;
                    bot_sum += e;
                    if e >= 8.5 {
                        strong += 1;
                    }
                }
                if strong * 10 >= span_cells * 6 {
                    let mean_e = bot_sum / span_cells as f32;
                    if best_bot.is_none_or(|(_, prev)| mean_e > prev) {
                        best_bot = Some((bot_y, mean_e));
                    }
                }
            }
            let Some((bot_y, bot_edge)) = best_bot else {
                continue;
            };
            let bh = (bot_y - top_y + 1) * CELL_PX;
            let aspect = span_px as f32 / bh as f32;
            if !(1.3..=6.8).contains(&aspect) {
                continue;
            }
            // Interior must have coherent background luma AND clear label stroke contrast in center
            let iy0 = top_y + 2;
            let iy1 = bot_y.saturating_sub(2);
            let ix0 = start_x + 2;
            let ix1 = x.saturating_sub(2);
            if iy1 <= iy0 || ix1 <= ix0 {
                continue;
            }
            let mut border_strip_lumas = Vec::new();
            let mut center_stroke = 0.0f32;
            let mut center_cnt = 0usize;
            for cy in iy0..=iy1 {
                for cx in ix0..=ix1 {
                    let cell = grid[cy * GRID_W + cx];
                    if cx < ix0 + 2 || cx + 2 > ix1 {
                        border_strip_lumas.push(cell.luma);
                    } else {
                        center_stroke += cell.edge_h + cell.edge_v;
                        center_cnt += 1;
                    }
                }
            }
            if border_strip_lumas.is_empty() || center_cnt == 0 {
                continue;
            }
            let mean_bg = border_strip_lumas.iter().sum::<f32>() / border_strip_lumas.len() as f32;
            let bg_var = border_strip_lumas
                .iter()
                .map(|v| (v - mean_bg) * (v - mean_bg))
                .sum::<f32>()
                / border_strip_lumas.len() as f32;
            let mean_center_stroke = center_stroke / center_cnt as f32;
            if bg_var.sqrt() > 28.0 || mean_center_stroke < 7.0 {
                continue;
            }

            let rect = cluster_to_padded_rect(
                &CellCluster {
                    min_x: start_x,
                    min_y: top_y,
                    max_x: x - 1,
                    max_y: bot_y,
                    area: span_cells * (bot_y - top_y + 1),
                },
                6.0,
            );
            if visited_boxes.iter().any(|r| rect_iou(*r, rect) > 0.45) {
                continue;
            }
            visited_boxes.push(rect);
            let score =
                (0.56 + (bot_edge / 90.0).min(0.18) + (mean_center_stroke / 90.0).min(0.18))
                    .min(0.92);
            out.push(RawProposal {
                kind: UiElementKind::Button,
                rect,
                score,
                label_override: None,
            });
        }
    }

    // B. Corner Close (`X`) and Back (`<`) compact icon buttons
    let corner_zones = [
        // Top-right modal close X zone
        (
            1680usize / CELL_PX,
            18usize / CELL_PX,
            1896usize / CELL_PX,
            148usize / CELL_PX,
            "右上关闭按钮",
        ),
        // Top-left back button zone
        (
            16usize / CELL_PX,
            12usize / CELL_PX,
            196usize / CELL_PX,
            116usize / CELL_PX,
            "左上返回按钮",
        ),
    ];
    for (zx0, zy0, zx1, zy1, base_label) in corner_zones {
        let mut mask = vec![false; GRID_W * GRID_H];
        for y in zy0..zy1.min(GRID_H) {
            for x in zx0..zx1.min(GRID_W) {
                let c = grid[y * GRID_W + x];
                if c.edge_h + c.edge_v >= 22.0 {
                    mask[y * GRID_W + x] = true;
                }
            }
        }
        let closed = close_mask(&mask, 1, 1);
        for c in connected_components(&closed) {
            let bw = (c.max_x - c.min_x + 1) * CELL_PX;
            let bh = (c.max_y - c.min_y + 1) * CELL_PX;
            if !(16..=92).contains(&bw) || !(16..=92).contains(&bh) {
                continue;
            }
            let aspect = bw as f32 / bh as f32;
            if !(0.60..=1.65).contains(&aspect) {
                continue;
            }
            let rect = cluster_to_padded_rect(&c, 10.0);
            let cx = (rect.x + rect.width * 0.5).round() as i32;
            let cy = (rect.y + rect.height * 0.5).round() as i32;
            out.push(RawProposal {
                kind: UiElementKind::Button,
                rect,
                score: 0.74,
                label_override: Some(format!("{base_label} ({cx},{cy})")),
            });
        }
    }
}

fn detect_title_headers(grid: &[CellSummary], out: &mut Vec<RawProposal>) {
    // Look in canonical screen top title bar and centered modal title band
    let bands = [
        (
            84usize / CELL_PX,
            8usize / CELL_PX,
            820usize / CELL_PX,
            96usize / CELL_PX,
            "顶部页面标题",
        ),
        (
            500usize / CELL_PX,
            44usize / CELL_PX,
            1420usize / CELL_PX,
            236usize / CELL_PX,
            "弹窗标题文字",
        ),
    ];
    for (bx0, by0, bx1, by1, prefix) in bands {
        let mut mask = vec![false; GRID_W * GRID_H];
        for y in by0..by1.min(GRID_H) {
            for x in bx0..bx1.min(GRID_W) {
                let c = grid[y * GRID_W + x];
                if (c.edge_h + c.edge_v) >= 24.0 && !c.red_badge {
                    mask[y * GRID_W + x] = true;
                }
            }
        }
        // Horizontal closing bridges gaps between adjacent CJK characters in a title line
        let closed = close_mask(&mask, 3, 1);
        for c in connected_components(&closed) {
            let bw = (c.max_x - c.min_x + 1) * CELL_PX;
            let bh = (c.max_y - c.min_y + 1) * CELL_PX;
            if !(72..=620).contains(&bw) || !(20..=84).contains(&bh) {
                continue;
            }
            let aspect = bw as f32 / bh as f32;
            if aspect < 1.8 {
                continue;
            }
            let rect = cluster_to_padded_rect(&c, 8.0);
            let cx = (rect.x + rect.width * 0.5).round() as i32;
            let cy = (rect.y + rect.height * 0.5).round() as i32;
            out.push(RawProposal {
                kind: UiElementKind::TitleHeader,
                rect,
                score: 0.70,
                label_override: Some(format!("{prefix} ({cx},{cy})")),
            });
        }
    }
}

fn detect_price_guards(grid: &[CellSummary], out: &mut Vec<RawProposal>) {
    // Exclude top status HUD bar (`y < 96px`) so the player's own gem balance counter isn't flagged as a button price
    let min_cy = 96 / CELL_PX;
    let max_cy = 996 / CELL_PX;
    let mut mask = vec![false; GRID_W * GRID_H];
    for y in min_cy..max_cy.min(GRID_H) {
        for x in 0..GRID_W {
            if grid[y * GRID_W + x].crystal_icon {
                mask[y * GRID_W + x] = true;
            }
        }
    }
    let closed = close_mask(&mask, 1, 1);
    for c in connected_components(&closed) {
        let bw = (c.max_x - c.min_x + 1) * CELL_PX;
        let bh = (c.max_y - c.min_y + 1) * CELL_PX;
        if !(8..=88).contains(&bw) || !(8..=88).contains(&bh) {
            continue;
        }
        // Expand horizontally to capture `[需要] [💎] [数值]` price row
        let raw_x = (c.min_x * CELL_PX) as f32 - 48.0;
        let raw_y = (c.min_y * CELL_PX) as f32 - 10.0;
        let raw_w = (bw as f32 + 144.0).max(120.0);
        let raw_h = (bh as f32 + 20.0).max(46.0);
        if let Some(rect) =
            sanitize_logical_rect(LogicalRect::new(raw_x, raw_y, raw_w, raw_h), 48.0, 32.0)
        {
            out.push(RawProposal {
                kind: UiElementKind::PriceGuard,
                rect,
                score: 0.85,
                label_override: None,
            });
        }
    }
}

fn detect_red_dot_badges(grid: &[CellSummary], out: &mut Vec<RawProposal>) {
    let mask: Vec<bool> = grid.iter().map(|c| c.red_badge).collect();
    let closed = close_mask(&mask, 1, 1);
    for c in connected_components(&closed) {
        let bw = (c.max_x - c.min_x + 1) * CELL_PX;
        let bh = (c.max_y - c.min_y + 1) * CELL_PX;
        if !(4..=110).contains(&bw) || !(4..=90).contains(&bh) {
            continue;
        }
        let rect = sanitize_logical_rect(cluster_to_padded_rect(&c, 10.0), 28.0, 28.0)
            .unwrap_or_else(|| LogicalRect::new(0.0, 0.0, 28.0, 28.0));
        out.push(RawProposal {
            kind: UiElementKind::BadgeIndicator,
            rect,
            score: 0.82,
            label_override: None,
        });
    }
}

fn rect_iou(a: LogicalRect, b: LogicalRect) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.width).min(b.x + b.width);
    let y1 = (a.y + a.height).min(b.y + b.height);
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let inter = (x1 - x0) * (y1 - y0);
    let union = a.width * a.height + b.width * b.height - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

fn suppress_overlapping_proposals(mut proposals: Vec<RawProposal>) -> Vec<RawProposal> {
    proposals.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut kept: Vec<RawProposal> = Vec::new();
    for cand in proposals {
        let duplicate = kept.iter().any(|k| {
            let iou = rect_iou(k.rect, cand.rect);
            if k.kind == cand.kind {
                iou > 0.42
            } else {
                iou > 0.68
            }
        });
        if !duplicate {
            kept.push(cand);
        }
    }

    // Sort kept elements in predictable UI order: Buttons -> TitleHeaders -> PriceGuards -> Badges, then top-to-bottom
    let rank = |k: UiElementKind| match k {
        UiElementKind::Button => 0u8,
        UiElementKind::TitleHeader => 1u8,
        UiElementKind::PriceGuard => 2u8,
        UiElementKind::BadgeIndicator => 3u8,
    };
    kept.sort_by(|a, b| {
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| {
                a.rect
                    .y
                    .partial_cmp(&b.rect.y)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                a.rect
                    .x
                    .partial_cmp(&b.rect.x)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill_rect(
        buf: &mut [u8],
        w: usize,
        x0: usize,
        y0: usize,
        rw: usize,
        rh: usize,
        rgba_px: [u8; 4],
    ) {
        for y in y0..(y0 + rh) {
            for x in x0..(x0 + rw) {
                let i = (y * w + x) * 4;
                buf[i..i + 4].copy_from_slice(&rgba_px);
            }
        }
    }

    /// Draws pseudo-glyph vertical/horizontal bars inside a rect so `GlyphTemplate` & stroke detectors fire.
    fn paint_fake_glyphs(
        buf: &mut [u8],
        w: usize,
        x0: usize,
        y0: usize,
        rw: usize,
        rh: usize,
        ink: [u8; 4],
    ) {
        let mut gx = x0 + 14;
        while gx + 10 < x0 + rw - 10 {
            fill_rect(buf, w, gx, y0 + 10, 4, rh.saturating_sub(20), ink);
            fill_rect(buf, w, gx, y0 + rh / 2, 10, 4, ink);
            gx += 18;
        }
    }

    #[test]
    fn extractor_detects_gold_button_title_red_dot_and_price_guard() {
        let (w, h) = (1920usize, 1080usize);
        // Muted dark slate game backdrop
        let mut frame = vec![0u8; w * h * 4];
        fill_rect(&mut frame, w, 0, 0, w, h, [34, 38, 46, 255]);

        // 1. Modal centered title header with bright white strokes at (760, 90, 400, 48)
        paint_fake_glyphs(&mut frame, w, 760, 90, 400, 48, [245, 245, 250, 255]);

        // 2. Warm gold claim button at (1500, 880, 240, 76) with dark brown label strokes
        fill_rect(&mut frame, w, 1500, 880, 240, 76, [218, 172, 68, 255]);
        paint_fake_glyphs(&mut frame, w, 1525, 894, 190, 48, [45, 30, 12, 255]);

        // 3. Notification red-dot badge at (220, 400, 20, 20)
        fill_rect(&mut frame, w, 220, 400, 20, 20, [240, 32, 36, 255]);

        // 4. Paid diamond icon inside a dialog cost row at (700, 660, 28, 28)
        fill_rect(&mut frame, w, 700, 660, 28, 28, [85, 215, 250, 255]);
        paint_fake_glyphs(&mut frame, w, 740, 656, 90, 36, [240, 240, 240, 255]);

        let extracted = extract_ui_elements(&frame, w as u32, h as u32);
        assert!(!extracted.is_empty(), "expected extracted UI elements");

        // Verify gold button detected
        let gold_btn = extracted.iter().find(|e| {
            e.kind == UiElementKind::Button
                && e.is_gold_active
                && e.rect
                    .contains(ephemeris_plugin_sdk::LogicalPoint::new(1620.0, 918.0))
        });
        assert!(
            gold_btn.is_some(),
            "expected gold button in {:?}",
            extracted
        );
        assert!(gold_btn.unwrap().glyph_valid);

        // Verify modal title header detected
        assert!(
            extracted
                .iter()
                .any(|e| e.kind == UiElementKind::TitleHeader && e.glyph_valid),
            "expected title header in {:?}",
            extracted
        );

        // Verify red dot badge detected
        assert!(
            extracted
                .iter()
                .any(|e| e.kind == UiElementKind::BadgeIndicator && e.has_red_dot),
            "expected red dot badge in {:?}",
            extracted
        );

        // Verify paid price guard detected
        assert!(
            extracted
                .iter()
                .any(|e| e.kind == UiElementKind::PriceGuard && e.has_diamond_icon),
            "expected price guard in {:?}",
            extracted
        );
    }

    #[test]
    fn crop_and_manual_analysis_work_on_custom_region() {
        let (w, h) = (1920usize, 1080usize);
        let mut frame = vec![40u8; w * h * 4];
        fill_rect(&mut frame, w, 800, 820, 220, 68, [185, 182, 176, 255]);
        paint_fake_glyphs(&mut frame, w, 830, 832, 160, 44, [35, 35, 38, 255]);

        let elem = analyze_region_as_element(
            &frame,
            w as u32,
            h as u32,
            "manual_cancel",
            UiElementKind::Button,
            Some("取消按钮".into()),
            LogicalRect::new(800.0, 820.0, 220.0, 68.0),
            36.0,
            28.0,
            1.0,
        )
        .expect("manual region analysis");

        assert_eq!(elem.suggested_label, "取消按钮");
        assert!(elem.glyph_valid);
        assert!(!elem.has_diamond_icon);

        let (crop, cw, ch) =
            crop_logical_rect_rgba(&frame, w as u32, h as u32, elem.rect).expect("crop");
        assert_eq!((cw, ch), (220, 68));
        assert_eq!(crop.len(), 220 * 68 * 4);
    }
}
