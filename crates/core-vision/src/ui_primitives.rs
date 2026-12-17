//! Cross-game UI visual primitives (`core-vision::ui_primitives`).
//!
//! Provides language-agnostic building blocks shared by multiple games (starting with
//! `game-mementomori` alongside `game-fgo-cn`):
//! - Red notification badge detector (`detect_red_dot_in_rect`)
//! - Region color/brightness/text signature sampler (`sample_region_color_stats`)
//! - Enabled vs greyed-out button saturation/luma check (`is_button_enabled`)
//! - Paid-currency crystal/diamond icon guard (`detect_diamond_icon_in_rect`)

use ephemeris_plugin_sdk::{LogicalRect, LOGICAL_HEIGHT, LOGICAL_WIDTH};
use serde::{Deserialize, Serialize};

/// Result of scanning a logical ROI for a red notification badge ("red dot").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RedDotDetection {
    pub present: bool,
    /// Fraction of pixels in the ROI matching bright notification-red chroma.
    pub red_ratio: f32,
    /// Count of matching notification-red pixels inside the ROI.
    pub red_pixel_count: u32,
    /// Peak-density center in `1920x1080` logical coordinates when `present == true`.
    pub peak_x: Option<f32>,
    pub peak_y: Option<f32>,
}

/// Summary color/contrast statistics sampled inside a logical ROI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionColorStats {
    pub pixel_count: u32,
    pub mean_r: f32,
    pub mean_g: f32,
    pub mean_b: f32,
    pub mean_luma: f32,
    pub mean_saturation: f32,
    /// Fraction of pixels with luma >= 215 (white text / bright emblem strokes).
    pub bright_ratio: f32,
    /// Fraction of pixels with luma <= 55 (dark modal backdrop / shadow).
    pub dark_ratio: f32,
    /// Standard deviation of pixel luma inside the ROI (texture / content complexity).
    pub luma_std: f32,
}

/// Result of checking whether an action button ROI looks enabled (chromatic/bright) vs disabled (greyed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ButtonEnabledProbe {
    pub enabled: bool,
    pub mean_luma: f32,
    pub mean_saturation: f32,
    pub bright_ratio: f32,
}

/// Result of checking whether a price/button sub-ROI displays a cyan/blue/pink paid diamond icon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiamondIconGuardResult {
    pub diamond_detected: bool,
    pub crystal_ratio: f32,
    pub crystal_pixel_count: u32,
}

fn clamp_rect_bounds(rect: LogicalRect, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    if width == 0 || height == 0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let sx = width as f64 / LOGICAL_WIDTH as f64;
    let sy = height as f64 / LOGICAL_HEIGHT as f64;
    let x0 = ((rect.x as f64) * sx).floor().clamp(0.0, width as f64) as u32;
    let y0 = ((rect.y as f64) * sy).floor().clamp(0.0, height as f64) as u32;
    let x1 = (((rect.x + rect.width) as f64) * sx)
        .ceil()
        .clamp(0.0, width as f64) as u32;
    let y1 = (((rect.y + rect.height) as f64) * sy)
        .ceil()
        .clamp(0.0, height as f64) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0, y0, x1, y1))
}

#[inline]
fn rgb_luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * (r as f32) + 0.587 * (g as f32) + 0.114 * (b as f32)
}

#[inline]
fn rgb_saturation(r: u8, g: u8, b: u8) -> f32 {
    let max_c = r.max(g).max(b) as f32;
    if max_c <= 0.0 {
        return 0.0;
    }
    let min_c = r.min(g).min(b) as f32;
    (max_c - min_c) / max_c
}

/// Samples basic RGB, luminance, saturation, and contrast statistics inside `rect`
/// on a `width x height` RGBA8 buffer (canonical `1920x1080` or proportional 16:9).
pub fn sample_region_color_stats(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> RegionColorStats {
    let expected_len = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() < expected_len {
        return RegionColorStats {
            pixel_count: 0,
            mean_r: 0.0,
            mean_g: 0.0,
            mean_b: 0.0,
            mean_luma: 0.0,
            mean_saturation: 0.0,
            bright_ratio: 0.0,
            dark_ratio: 0.0,
            luma_std: 0.0,
        };
    }

    let Some((x0, y0, x1, y1)) = clamp_rect_bounds(rect, width, height) else {
        return RegionColorStats {
            pixel_count: 0,
            mean_r: 0.0,
            mean_g: 0.0,
            mean_b: 0.0,
            mean_luma: 0.0,
            mean_saturation: 0.0,
            bright_ratio: 0.0,
            dark_ratio: 0.0,
            luma_std: 0.0,
        };
    };

    let mut count = 0u32;
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_luma = 0.0f64;
    let mut sum_luma_sq = 0.0f64;
    let mut sum_sat = 0.0f64;
    let mut bright = 0u32;
    let mut dark = 0u32;

    for y in y0..y1 {
        let row_base = (y as usize) * (width as usize) * 4;
        for x in x0..x1 {
            let idx = row_base + (x as usize) * 4;
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let luma = rgb_luma(r, g, b);
            let sat = rgb_saturation(r, g, b);

            count += 1;
            sum_r += r as f64;
            sum_g += g as f64;
            sum_b += b as f64;
            sum_luma += luma as f64;
            sum_luma_sq += (luma as f64) * (luma as f64);
            sum_sat += sat as f64;
            if luma >= 215.0 {
                bright += 1;
            }
            if luma <= 55.0 {
                dark += 1;
            }
        }
    }

    if count == 0 {
        return RegionColorStats {
            pixel_count: 0,
            mean_r: 0.0,
            mean_g: 0.0,
            mean_b: 0.0,
            mean_luma: 0.0,
            mean_saturation: 0.0,
            bright_ratio: 0.0,
            dark_ratio: 0.0,
            luma_std: 0.0,
        };
    }

    let n = count as f64;
    let mean_luma = sum_luma / n;
    let variance = (sum_luma_sq / n - mean_luma * mean_luma).max(0.0);

    RegionColorStats {
        pixel_count: count,
        mean_r: (sum_r / n) as f32,
        mean_g: (sum_g / n) as f32,
        mean_b: (sum_b / n) as f32,
        mean_luma: mean_luma as f32,
        mean_saturation: (sum_sat / n) as f32,
        bright_ratio: (bright as f64 / n) as f32,
        dark_ratio: (dark as f64 / n) as f32,
        luma_std: variance.sqrt() as f32,
    }
}

/// Detects a bright crimson/vermilion notification badge ("red dot") inside `rect`.
///
/// Designed to reject muted watercolor crimson backgrounds (common in MementoMori artwork)
/// by requiring high red channel (`R >= 175`), strong chroma dominance (`R - max(G, B) >= 85`),
/// high saturation (`>= 0.52`), and a minimum pixel cluster size scaled to resolution.
pub fn detect_red_dot_in_rect(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> RedDotDetection {
    let expected_len = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() < expected_len {
        return RedDotDetection {
            present: false,
            red_ratio: 0.0,
            red_pixel_count: 0,
            peak_x: None,
            peak_y: None,
        };
    }

    let Some((x0, y0, x1, y1)) = clamp_rect_bounds(rect, width, height) else {
        return RedDotDetection {
            present: false,
            red_ratio: 0.0,
            red_pixel_count: 0,
            peak_x: None,
            peak_y: None,
        };
    };

    let total = (x1 - x0).saturating_mul(y1 - y0);
    if total == 0 {
        return RedDotDetection {
            present: false,
            red_ratio: 0.0,
            red_pixel_count: 0,
            peak_x: None,
            peak_y: None,
        };
    }

    let mut red_count = 0u32;
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;

    for y in y0..y1 {
        let row_base = (y as usize) * (width as usize) * 4;
        for x in x0..x1 {
            let idx = row_base + (x as usize) * 4;
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let max_gb = g.max(b);
            let sat = rgb_saturation(r, g, b);
            if r >= 175 && r.saturating_sub(max_gb) >= 85 && g <= 115 && b <= 115 && sat >= 0.52 {
                red_count += 1;
                sum_x += x as f64;
                sum_y += y as f64;
            }
        }
    }

    // Minimum badge footprint: ~32 px at 1080p, scaled proportionally for 720p/other 16:9 frames.
    let area_scale =
        ((width as f64) * (height as f64)) / ((LOGICAL_WIDTH as f64) * (LOGICAL_HEIGHT as f64));
    let min_pixels = ((32.0 * area_scale).round() as u32).max(12);
    let red_ratio = red_count as f32 / total as f32;
    // Reject full-red banners (ratio > 0.72) as well as tiny stray noise (< min_pixels or ratio < 0.008).
    let present = red_count >= min_pixels && (0.008..=0.72).contains(&red_ratio);

    let (peak_x, peak_y) = if present && red_count > 0 {
        let cx = (sum_x / red_count as f64) * (LOGICAL_WIDTH as f64 / width as f64);
        let cy = (sum_y / red_count as f64) * (LOGICAL_HEIGHT as f64 / height as f64);
        (Some(cx as f32), Some(cy as f32))
    } else {
        (None, None)
    };

    RedDotDetection {
        present,
        red_ratio,
        red_pixel_count: red_count,
        peak_x,
        peak_y,
    }
}

/// Evaluates whether an action button ROI appears enabled (chromatic or bright white/gold)
/// rather than disabled (uniform low-saturation dark grey).
pub fn is_button_enabled(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> ButtonEnabledProbe {
    let stats = sample_region_color_stats(rgba, width, height, rect);
    let enabled = stats.pixel_count > 0
        && ((stats.mean_saturation >= 0.18 && stats.mean_luma >= 75.0)
            || (stats.mean_luma >= 145.0 && stats.bright_ratio >= 0.12));
    ButtonEnabledProbe {
        enabled,
        mean_luma: stats.mean_luma,
        mean_saturation: stats.mean_saturation,
        bright_ratio: stats.bright_ratio,
    }
}

/// Conservative Fail-Closed guard scanning a price/button sub-ROI for paid diamond/crystal hues
/// (vivid cyan/sky-blue or magenta-pink crystal pixels characteristic of MementoMori Diamonds).
///
/// When `allow_diamond_spend == false`, callers MUST abort the click if `diamond_detected == true`.
pub fn detect_diamond_icon_in_rect(
    rgba: &[u8],
    width: u32,
    height: u32,
    rect: LogicalRect,
) -> DiamondIconGuardResult {
    let expected_len = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() < expected_len {
        return DiamondIconGuardResult {
            diamond_detected: false,
            crystal_ratio: 0.0,
            crystal_pixel_count: 0,
        };
    }

    let Some((x0, y0, x1, y1)) = clamp_rect_bounds(rect, width, height) else {
        return DiamondIconGuardResult {
            diamond_detected: false,
            crystal_ratio: 0.0,
            crystal_pixel_count: 0,
        };
    };

    let total = (x1 - x0).saturating_mul(y1 - y0);
    if total == 0 {
        return DiamondIconGuardResult {
            diamond_detected: false,
            crystal_ratio: 0.0,
            crystal_pixel_count: 0,
        };
    }

    let mut crystal_count = 0u32;
    for y in y0..y1 {
        let row_base = (y as usize) * (width as usize) * 4;
        for x in x0..x1 {
            let idx = row_base + (x as usize) * 4;
            let r = rgba[idx];
            let g = rgba[idx + 1];
            let b = rgba[idx + 2];
            let sat = rgb_saturation(r, g, b);
            // MementoMori Diamonds render as luminous cyan/azure or pink-violet faceted crystals.
            let is_cyan_crystal = b >= 180 && g >= 145 && b.saturating_sub(r) >= 65 && sat >= 0.35;
            let is_magenta_crystal =
                r >= 175 && b >= 185 && r.saturating_sub(g) >= 55 && b.saturating_sub(g) >= 65;
            if is_cyan_crystal || is_magenta_crystal {
                crystal_count += 1;
            }
        }
    }

    let area_scale =
        ((width as f64) * (height as f64)) / ((LOGICAL_WIDTH as f64) * (LOGICAL_HEIGHT as f64));
    let min_pixels = ((28.0 * area_scale).round() as u32).max(10);
    let crystal_ratio = crystal_count as f32 / total as f32;
    let diamond_detected = crystal_count >= min_pixels && crystal_ratio >= 0.025;

    DiamondIconGuardResult {
        diamond_detected,
        crystal_ratio,
        crystal_pixel_count: crystal_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_frame(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut buf = vec![0u8; (width as usize) * (height as usize) * 4];
        for px in buf.as_chunks_mut::<4>().0.iter_mut() {
            *px = rgba;
        }
        buf
    }

    fn paint_rect(buf: &mut [u8], size: (u32, u32), rect: [u32; 4], rgba: [u8; 4]) {
        let (width, height) = size;
        let [x0, y0, w, h] = rect;
        let x1 = (x0 + w).min(width);
        let y1 = (y0 + h).min(height);
        for y in y0..y1 {
            let row = (y as usize) * (width as usize) * 4;
            for x in x0..x1 {
                let idx = row + (x as usize) * 4;
                buf[idx..idx + 4].copy_from_slice(&rgba);
            }
        }
    }

    #[test]
    fn detects_red_notification_dot_and_ignores_muted_watercolor_bg() {
        let (w, h) = (1920, 1080);
        // Muted watercolor brownish-red background (should NOT trigger false positive)
        let mut frame = blank_frame(w, h, [145, 92, 88, 255]);
        let roi = LogicalRect::new(100.0, 100.0, 90.0, 90.0);

        let before = detect_red_dot_in_rect(&frame, w, h, roi);
        assert!(!before.present);

        // Paint a 16x16 vivid red badge at top-right corner of the ROI
        paint_rect(&mut frame, (w, h), [165, 108, 16, 16], [235, 38, 42, 255]);
        let after = detect_red_dot_in_rect(&frame, w, h, roi);
        assert!(after.present);
        assert!(after.red_pixel_count >= 200);
        let px = after.peak_x.expect("peak_x present");
        let py = after.peak_y.expect("peak_y present");
        assert!((px - 172.5).abs() < 2.0);
        assert!((py - 115.5).abs() < 2.0);
    }

    #[test]
    fn distinguishes_enabled_gold_button_from_disabled_grey_button() {
        let (w, h) = (1920, 1080);
        let mut frame = blank_frame(w, h, [20, 24, 34, 255]);
        let btn_enabled = LogicalRect::new(200.0, 800.0, 220.0, 72.0);
        let btn_disabled = LogicalRect::new(500.0, 800.0, 220.0, 72.0);

        paint_rect(&mut frame, (w, h), [200, 800, 220, 72], [205, 165, 78, 255]);
        paint_rect(&mut frame, (w, h), [500, 800, 220, 72], [82, 84, 88, 255]);

        assert!(is_button_enabled(&frame, w, h, btn_enabled).enabled);
        assert!(!is_button_enabled(&frame, w, h, btn_disabled).enabled);
    }

    #[test]
    fn diamond_guard_detects_crystal_price_icon_and_allows_free_button() {
        let (w, h) = (1920, 1080);
        let mut frame = blank_frame(w, h, [32, 36, 48, 255]);
        let price_roi = LogicalRect::new(860.0, 720.0, 160.0, 56.0);

        // Free button ("免費" in warm parchment/gold) -> no diamond icon
        paint_rect(
            &mut frame,
            (w, h),
            [860, 720, 160, 56],
            [215, 185, 110, 255],
        );
        let free_res = detect_diamond_icon_in_rect(&frame, w, h, price_roi);
        assert!(!free_res.diamond_detected);

        // Paid button with 22x22 luminous cyan/violet diamond icon -> blocked!
        paint_rect(&mut frame, (w, h), [880, 736, 22, 22], [80, 210, 255, 255]);
        let paid_res = detect_diamond_icon_in_rect(&frame, w, h, price_roi);
        assert!(paid_res.diamond_detected);
        assert!(paid_res.crystal_pixel_count >= 400);
    }
}
