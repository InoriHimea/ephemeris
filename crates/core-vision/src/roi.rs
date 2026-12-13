//! Corner & bottom independent ROI detectors for normalized `128x140` cards (`T2-10`).
//!
//! - Top-left (`TL`): Lock icon `🔒` with safety-biased threshold `>= 0.65` (blur/doubt -> locked!)
//! - Bottom-right (`BR`): MLB Gold Star `★` via HSV gold hue/saturation ratio
//! - Top-right (`TR`): Equipped `E` & blue selection order badge
//! - Full card: Dimmed overlay luminance check
//! - Bottom strip (`BOTTOM`): Restricted-charset OCR parser (`Lv.` / `宝具Lv.1~5` / `MAX`)

use crate::features::{VisionError, CARD_NORM_HEIGHT, CARD_NORM_WIDTH};
use serde::{Deserialize, Serialize};

/// Safety-biased lock detection threshold (`vision-fgo-cn.md` §3.2).
pub const LOCK_DETECTION_BIAS_THRESHOLD: f32 = 0.65;
/// Minimum HSV gold ratio inside bottom-right star ROI to declare MLB `★`.
pub const MLB_GOLD_STAR_THRESHOLD: f32 = 0.14;
/// Minimum blue-badge pixel ratio in top-right ROI to declare card selected.
/// Calibrated against real FGO CN summer/sky portraits (e.g. Archer Jeanne `svt:203200`) so
/// pastel blue water/sky backgrounds do not trigger false-positive selection states.
pub const SELECTED_BADGE_THRESHOLD: f32 = 0.24;
/// Mean brightness below which a card is considered dimmed/unselectable.
pub const DIMMED_LUMA_THRESHOLD: f32 = 72.0;

/// Combined corner & bottom ROI inspection output for one normalized card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardRoiState {
    pub lock_score: f32,
    pub is_locked: bool,
    pub is_mlb: bool,
    pub is_equipped: bool,
    pub is_dimmed: bool,
    pub is_selected: bool,
    pub selection_order: Option<u32>,
    pub level: Option<u32>,
    pub np_level: Option<u8>,
}

/// Inspects all corner and status ROIs on a normalized `128x140` RGBA card.
pub fn inspect_card_rois(rgba: &[u8]) -> Result<CardRoiState, VisionError> {
    let expected = (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize;
    if rgba.len() != expected {
        return Err(VisionError::InvalidBufferLength {
            expected,
            actual: rgba.len(),
        });
    }

    // 1. Top-left lock ROI (x: 4..30, y: 4..30)
    // Lock icon in FGO CN has bright silvery-white/yellow metallic contour with sharp edge contrast.
    let (lock_bright_ratio, lock_edge_sharpness) =
        measure_lock_roi(rgba, CARD_NORM_WIDTH, 4, 4, 26, 26);
    let lock_score = (lock_bright_ratio * 1.8).min(1.0);
    // Safety-biased Fail-Closed rule: score >= 0.65 OR severely blurred corner defaults to locked!
    let is_blur_ambiguous = lock_edge_sharpness < 1.5 && lock_bright_ratio > 0.25;
    let is_locked = lock_score >= LOCK_DETECTION_BIAS_THRESHOLD || is_blur_ambiguous;

    // 2. Bottom-right MLB Gold Star ROI (x: 96..124, y: 84..112)
    let gold_ratio = measure_hsv_color_ratio(rgba, CARD_NORM_WIDTH, 96, 84, 28, 28, |h, s, v| {
        (32.0..=62.0).contains(&h) && s >= 0.50 && v >= 0.65
    });
    let is_mlb = gold_ratio >= MLB_GOLD_STAR_THRESHOLD;

    // 3. Top-right Equipped `E` (amber/orange badge) & Selected (vivid cyan/blue order badge)
    let equipped_ratio =
        measure_hsv_color_ratio(rgba, CARD_NORM_WIDTH, 96, 4, 28, 26, |h, s, v| {
            (15.0..=35.0).contains(&h) && s >= 0.55 && v >= 0.65
        });
    let selected_ratio =
        measure_hsv_color_ratio(rgba, CARD_NORM_WIDTH, 96, 4, 28, 26, |h, s, v| {
            (205.0..=232.0).contains(&h) && s >= 0.72 && v >= 0.55
        });
    let is_equipped = equipped_ratio >= 0.18;
    let is_selected = selected_ratio >= SELECTED_BADGE_THRESHOLD;

    // 4. Dimmed overlay detector (mean luma over center region)
    let mean_luma = measure_mean_luma(rgba, CARD_NORM_WIDTH, 24, 22, 80, 72);
    let is_dimmed = mean_luma < DIMMED_LUMA_THRESHOLD;

    Ok(CardRoiState {
        lock_score,
        is_locked,
        is_mlb,
        is_equipped,
        is_dimmed,
        is_selected,
        selection_order: None,
        level: None,
        np_level: None,
    })
}

/// Parses bottom text strip OCR output (charset `0-9 Lv. 宝具 MAX`) into `(level, np_level)`.
pub fn parse_bottom_ocr_text(raw: &str) -> (Option<u32>, Option<u8>) {
    let cleaned = raw.trim().replace(' ', "");
    if cleaned.is_empty() {
        return (None, None);
    }
    if cleaned.contains("宝具") || cleaned.contains("NP") {
        let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(np) = digits.parse::<u8>() {
            if (1..=5).contains(&np) {
                return (None, Some(np));
            }
        }
    }
    if cleaned.contains("Lv.") || cleaned.contains("LV.") || cleaned.contains("Lv") {
        let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
        if let Ok(lv) = digits.parse::<u32>() {
            if (1..=120).contains(&lv) {
                return (Some(lv), None);
            }
        }
    }
    if cleaned.eq_ignore_ascii_case("MAX") {
        return (Some(100), None);
    }
    (None, None)
}

fn measure_lock_roi(rgba: &[u8], stride_px: u32, x0: u32, y0: u32, w: u32, h: u32) -> (f32, f32) {
    let mut bright = 0u32;
    let mut grad_sum = 0.0f32;
    let mut total = 0u32;
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            let idx = ((y * stride_px + x) * 4) as usize;
            let (r, g, b) = (rgba[idx] as f32, rgba[idx + 1] as f32, rgba[idx + 2] as f32);
            let luma = 0.299 * r + 0.587 * g + 0.114 * b;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            // Bright white/silver or bright yellow lock glyph
            if luma >= 205.0 && (max_c - min_c <= 80.0 || (r >= 210.0 && g >= 190.0 && b <= 110.0))
            {
                bright += 1;
            }
            if x + 1 < x0 + w {
                let nidx = ((y * stride_px + (x + 1)) * 4) as usize;
                let nluma = 0.299 * rgba[nidx] as f32
                    + 0.587 * rgba[nidx + 1] as f32
                    + 0.114 * rgba[nidx + 2] as f32;
                grad_sum += (nluma - luma).abs();
            }
            total += 1;
        }
    }
    let total_f = total.max(1) as f32;
    (bright as f32 / total_f, grad_sum / total_f)
}

fn measure_hsv_color_ratio<F>(
    rgba: &[u8],
    stride_px: u32,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    pred: F,
) -> f32
where
    F: Fn(f32, f32, f32) -> bool,
{
    let mut hits = 0u32;
    let mut total = 0u32;
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            let idx = ((y * stride_px + x) * 4) as usize;
            let (hue, sat, val) = rgb_to_hsv(rgba[idx], rgba[idx + 1], rgba[idx + 2]);
            if pred(hue, sat, val) {
                hits += 1;
            }
            total += 1;
        }
    }
    hits as f32 / total.max(1) as f32
}

fn measure_mean_luma(rgba: &[u8], stride_px: u32, x0: u32, y0: u32, w: u32, h: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut total = 0u32;
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            let idx = ((y * stride_px + x) * 4) as usize;
            sum += 0.299 * rgba[idx] as f32
                + 0.587 * rgba[idx + 1] as f32
                + 0.114 * rgba[idx + 2] as f32;
            total += 1;
        }
    }
    sum / total.max(1) as f32
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let h = if delta < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h, s, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint_rect(rgba: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, color: [u8; 4]) {
        for y in y0..(y0 + h) {
            for x in x0..(x0 + w) {
                let idx = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
                rgba[idx..idx + 4].copy_from_slice(&color);
            }
        }
    }

    #[test]
    fn detects_lock_mlb_gold_star_selected_and_dimmed_states() {
        let mut card = vec![140u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        // Clean unlocked card
        let s0 = inspect_card_rois(&card).unwrap();
        assert!(!s0.is_locked);
        assert!(!s0.is_mlb);
        assert!(!s0.is_selected);
        assert!(!s0.is_dimmed);

        // Paint bright silver lock icon in TL, gold star in BR, blue selection badge in TR
        paint_rect(&mut card, 8, 8, 18, 18, [245, 245, 245, 255]);
        paint_rect(&mut card, 100, 88, 18, 18, [255, 215, 20, 255]);
        paint_rect(&mut card, 100, 8, 18, 18, [30, 144, 255, 255]);

        let s1 = inspect_card_rois(&card).unwrap();
        assert!(s1.is_locked);
        assert!(s1.is_mlb);
        assert!(s1.is_selected);
        assert!(!s1.is_dimmed);

        // Dimmed card
        let dimmed = vec![40u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        assert!(inspect_card_rois(&dimmed).unwrap().is_dimmed);
    }

    #[test]
    fn pastel_sky_portrait_does_not_false_trigger_selected_badge() {
        let mut card = vec![150u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        // Bright summer sky/water background similar to Archer Jeanne (svt:203200) top-right
        paint_rect(&mut card, 96, 4, 28, 26, [110, 200, 238, 255]);
        let s = inspect_card_rois(&card).unwrap();
        assert!(
            !s.is_selected,
            "bright summer sky portrait should not trigger is_selected"
        );
    }

    #[test]
    fn parses_bottom_ocr_level_and_np_level() {
        assert_eq!(parse_bottom_ocr_text("Lv.90"), (Some(90), None));
        assert_eq!(parse_bottom_ocr_text("宝具Lv.5"), (None, Some(5)));
        assert_eq!(parse_bottom_ocr_text("NP 3"), (None, Some(3)));
        assert_eq!(parse_bottom_ocr_text("MAX"), (Some(100), None));
    }
}
