//! `16:9` viewport auto-calibrator (`T1-04`, `vision-fgo-cn.md` §1).
//!
//! Normalizes standard `16:9` emulators, `20:9` / `21:9` ultrawide smartphones (left/right
//! decorative borders), and `4:3` / `16:10` tablets (top/bottom letterbox bars) into the
//! canonical `1920x1080` logical coordinate space with `±4px` edge refinement.

use crate::driver::{HalError, RgbaFrame};
use ephemeris_plugin_sdk::{
    LogicalPoint, PhysicalPoint, PhysicalSize, ViewportTransform, LOGICAL_HEIGHT, LOGICAL_WIDTH,
};

const TARGET_ASPECT: f64 = 16.0 / 9.0;
const EDGE_REFINEMENT_MAX_DELTA_PX: i32 = 4;
const BORDER_UNIFORM_VARIANCE_THRESHOLD: f64 = 18.0;

/// Calibration report indicating detected border layout and verification confidence.
#[derive(Debug, Clone, PartialEq)]
pub struct CalibrationResult {
    pub transform: ViewportTransform,
    pub layout: ViewportLayout,
    pub border_verified: bool,
    pub border_variance: f64,
}

/// Detected physical aspect ratio layout relative to `16:9`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportLayout {
    Native16By9,
    UltrawidePillarboxed,
    TallLetterboxed,
}

/// Auto-calibrator computing and validating `16:9` effective viewports.
#[derive(Debug, Default, Clone, Copy)]
pub struct ViewportCalibrator;

impl ViewportCalibrator {
    /// Computes the theoretical centered `16:9` viewport transform purely from physical resolution.
    pub fn from_resolution(
        size: PhysicalSize,
    ) -> Result<(ViewportTransform, ViewportLayout), HalError> {
        if size.width == 0 || size.height == 0 {
            return Err(HalError::CalibrationFailed(
                "physical resolution must be non-zero".into(),
            ));
        }

        let aspect = size.width as f64 / size.height as f64;
        if (aspect - TARGET_ASPECT).abs() < 0.005 {
            return Ok((
                ViewportTransform {
                    physical_width: size.width,
                    physical_height: size.height,
                    offset_x: 0,
                    offset_y: 0,
                    effective_width: size.width,
                    effective_height: size.height,
                },
                ViewportLayout::Native16By9,
            ));
        }

        if aspect > TARGET_ASPECT {
            // Ultrawide (20:9, 21:9, 19.5:9): left/right decorative borders
            let eff_w = ((size.height as f64) * TARGET_ASPECT).round() as u32;
            let eff_w = eff_w.min(size.width);
            let ox = (size.width - eff_w) / 2;
            Ok((
                ViewportTransform {
                    physical_width: size.width,
                    physical_height: size.height,
                    offset_x: ox,
                    offset_y: 0,
                    effective_width: eff_w,
                    effective_height: size.height,
                },
                ViewportLayout::UltrawidePillarboxed,
            ))
        } else {
            // Tall / tablet (4:3, 16:10): top/bottom black or blue letterbox bars
            let eff_h = ((size.width as f64) / TARGET_ASPECT).round() as u32;
            let eff_h = eff_h.min(size.height);
            let oy = (size.height - eff_h) / 2;
            Ok((
                ViewportTransform {
                    physical_width: size.width,
                    physical_height: size.height,
                    offset_x: 0,
                    offset_y: oy,
                    effective_width: size.width,
                    effective_height: eff_h,
                },
                ViewportLayout::TallLetterboxed,
            ))
        }
    }

    /// Calibrates from an actual captured `RgbaFrame`:
    /// 1. Derives theoretical centered `16:9` crop;
    /// 2. Checks color variance inside the detected pillarbox / letterbox margins;
    /// 3. Refines the boundary offset within `±4px` by locating peak edge gradient.
    pub fn calibrate_frame(frame: &RgbaFrame) -> Result<CalibrationResult, HalError> {
        let (mut transform, layout) =
            Self::from_resolution(PhysicalSize::new(frame.width, frame.height))?;

        match layout {
            ViewportLayout::Native16By9 => Ok(CalibrationResult {
                transform,
                layout,
                border_verified: true,
                border_variance: 0.0,
            }),
            ViewportLayout::UltrawidePillarboxed => {
                // First refine left edge offset within ±4px using vertical gradient peak
                if let Some(refined_ox) = Self::refine_vertical_edge(
                    frame,
                    transform.offset_x,
                    EDGE_REFINEMENT_MAX_DELTA_PX,
                ) {
                    if refined_ox + transform.effective_width <= frame.width {
                        transform.offset_x = refined_ox;
                    }
                }

                // Then verify uniform border variance strictly outside the refined viewport
                let left_w = transform.offset_x.saturating_sub(2);
                let left_var = Self::region_variance(frame, 0, 0, left_w, frame.height);
                let right_start =
                    (transform.offset_x + transform.effective_width + 2).min(frame.width);
                let right_w = frame.width.saturating_sub(right_start);
                let right_var = Self::region_variance(frame, right_start, 0, right_w, frame.height);
                let border_variance = left_var.max(right_var);

                Ok(CalibrationResult {
                    transform,
                    layout,
                    border_verified: border_variance <= BORDER_UNIFORM_VARIANCE_THRESHOLD,
                    border_variance,
                })
            }
            ViewportLayout::TallLetterboxed => {
                if let Some(refined_oy) = Self::refine_horizontal_edge(
                    frame,
                    transform.offset_y,
                    EDGE_REFINEMENT_MAX_DELTA_PX,
                ) {
                    if refined_oy + transform.effective_height <= frame.height {
                        transform.offset_y = refined_oy;
                    }
                }

                let top_h = transform.offset_y.saturating_sub(2);
                let top_var = Self::region_variance(frame, 0, 0, frame.width, top_h);
                let bottom_start =
                    (transform.offset_y + transform.effective_height + 2).min(frame.height);
                let bottom_h = frame.height.saturating_sub(bottom_start);
                let bottom_var =
                    Self::region_variance(frame, 0, bottom_start, frame.width, bottom_h);
                let border_variance = top_var.max(bottom_var);

                Ok(CalibrationResult {
                    transform,
                    layout,
                    border_verified: border_variance <= BORDER_UNIFORM_VARIANCE_THRESHOLD,
                    border_variance,
                })
            }
        }
    }

    /// Crops the calibrated `16:9` region and bilinearly resamples it to canonical `1920x1080` RGBA8888.
    pub fn normalize_frame_to_1080p(
        frame: &RgbaFrame,
        transform: &ViewportTransform,
    ) -> Result<RgbaFrame, HalError> {
        let dst_w = LOGICAL_WIDTH as u32;
        let dst_h = LOGICAL_HEIGHT as u32;

        if frame.width == dst_w
            && frame.height == dst_h
            && transform.offset_x == 0
            && transform.offset_y == 0
            && transform.effective_width == dst_w
            && transform.effective_height == dst_h
        {
            return Ok(frame.clone());
        }

        if transform.offset_x + transform.effective_width > frame.width
            || transform.offset_y + transform.effective_height > frame.height
            || transform.effective_width == 0
            || transform.effective_height == 0
        {
            return Err(HalError::CalibrationFailed(
                "viewport transform exceeds captured frame bounds".into(),
            ));
        }

        let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
        let scale_x = transform.effective_width as f32 / dst_w as f32;
        let scale_y = transform.effective_height as f32 / dst_h as f32;
        let max_src_x = (transform.offset_x + transform.effective_width - 1) as f32;
        let max_src_y = (transform.offset_y + transform.effective_height - 1) as f32;

        for dy in 0..dst_h {
            let sy = (transform.offset_y as f32 + (dy as f32 + 0.5) * scale_y - 0.5)
                .clamp(transform.offset_y as f32, max_src_y);
            let y0 = sy.floor() as u32;
            let y1 = (y0 + 1).min(frame.height - 1);
            let fy = sy - y0 as f32;
            let row_out_offset = (dy as usize) * (dst_w as usize) * 4;

            for dx in 0..dst_w {
                let sx = (transform.offset_x as f32 + (dx as f32 + 0.5) * scale_x - 0.5)
                    .clamp(transform.offset_x as f32, max_src_x);
                let x0 = sx.floor() as u32;
                let x1 = (x0 + 1).min(frame.width - 1);
                let fx = sx - x0 as f32;

                let p00 = frame.pixel(x0, y0).unwrap_or([0, 0, 0, 255]);
                let p10 = frame.pixel(x1, y0).unwrap_or(p00);
                let p01 = frame.pixel(x0, y1).unwrap_or(p00);
                let p11 = frame.pixel(x1, y1).unwrap_or(p00);

                let dst_idx = row_out_offset + (dx as usize) * 4;
                for c in 0..4 {
                    let top = p00[c] as f32 * (1.0 - fx) + p10[c] as f32 * fx;
                    let bot = p01[c] as f32 * (1.0 - fx) + p11[c] as f32 * fx;
                    let val = top * (1.0 - fy) + bot * fy;
                    out[dst_idx + c] = val.round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        RgbaFrame::new(dst_w, dst_h, out, frame.timestamp_ms)
    }

    /// Convenience wrapper mapping logical point to physical pixel coordinates.
    pub fn logical_to_physical(transform: &ViewportTransform, pt: LogicalPoint) -> PhysicalPoint {
        transform.logical_to_physical(pt)
    }

    /// Convenience wrapper mapping physical pixel coordinates to logical `1920x1080` coordinates.
    pub fn physical_to_logical(
        transform: &ViewportTransform,
        pt: PhysicalPoint,
    ) -> Option<LogicalPoint> {
        transform.physical_to_logical(pt)
    }

    /// Computes sampled RGB standard deviation inside a rectangular region.
    fn region_variance(frame: &RgbaFrame, x: u32, y: u32, w: u32, h: u32) -> f64 {
        if w == 0 || h == 0 {
            return 0.0;
        }
        let step_x = (w / 16).max(1);
        let step_y = (h / 16).max(1);
        let mut count = 0u64;
        let mut sum = [0.0f64; 3];
        let mut sum_sq = [0.0f64; 3];

        let mut cy = y;
        while cy < y + h && cy < frame.height {
            let mut cx = x;
            while cx < x + w && cx < frame.width {
                if let Some(p) = frame.pixel(cx, cy) {
                    for c in 0..3 {
                        let v = p[c] as f64;
                        sum[c] += v;
                        sum_sq[c] += v * v;
                    }
                    count += 1;
                }
                cx += step_x;
            }
            cy += step_y;
        }
        if count == 0 {
            return 0.0;
        }
        let n = count as f64;
        let mut max_std = 0.0f64;
        for c in 0..3 {
            let mean = sum[c] / n;
            let var = (sum_sq[c] / n - mean * mean).max(0.0);
            max_std = max_std.max(var.sqrt());
        }
        max_std
    }

    /// Finds the strongest vertical color transition column within `[nominal - delta, nominal + delta]`.
    fn refine_vertical_edge(frame: &RgbaFrame, nominal_x: u32, max_delta: i32) -> Option<u32> {
        if nominal_x == 0 || nominal_x >= frame.width {
            return None;
        }
        let step_y = (frame.height / 32).max(1);
        let mut best_x = nominal_x;
        let mut best_grad = 0.0f64;

        for d in -max_delta..=max_delta {
            let cand = nominal_x as i32 + d;
            if cand <= 0 || cand >= frame.width as i32 {
                continue;
            }
            let x = cand as u32;
            let mut grad = 0.0f64;
            let mut y = 0;
            while y < frame.height {
                if let (Some(l), Some(r)) = (frame.pixel(x - 1, y), frame.pixel(x, y)) {
                    grad += (l[0] as f64 - r[0] as f64).abs()
                        + (l[1] as f64 - r[1] as f64).abs()
                        + (l[2] as f64 - r[2] as f64).abs();
                }
                y += step_y;
            }
            if grad > best_grad {
                best_grad = grad;
                best_x = x;
            }
        }
        if best_grad > 100.0 {
            Some(best_x)
        } else {
            None
        }
    }

    /// Finds the strongest horizontal color transition row within `[nominal - delta, nominal + delta]`.
    fn refine_horizontal_edge(frame: &RgbaFrame, nominal_y: u32, max_delta: i32) -> Option<u32> {
        if nominal_y == 0 || nominal_y >= frame.height {
            return None;
        }
        let step_x = (frame.width / 32).max(1);
        let mut best_y = nominal_y;
        let mut best_grad = 0.0f64;

        for d in -max_delta..=max_delta {
            let cand = nominal_y as i32 + d;
            if cand <= 0 || cand >= frame.height as i32 {
                continue;
            }
            let y = cand as u32;
            let mut grad = 0.0f64;
            let mut x = 0;
            while x < frame.width {
                if let (Some(t), Some(b)) = (frame.pixel(x, y - 1), frame.pixel(x, y)) {
                    grad += (t[0] as f64 - b[0] as f64).abs()
                        + (t[1] as f64 - b[1] as f64).abs()
                        + (t[2] as f64 - b[2] as f64).abs();
                }
                x += step_x;
            }
            if grad > best_grad {
                best_grad = grad;
                best_y = y;
            }
        }
        if best_grad > 100.0 {
            Some(best_y)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibrates_standard_16_9_resolutions() {
        for (w, h) in [(1280, 720), (1600, 900), (1920, 1080), (2560, 1440)] {
            let (vt, layout) =
                ViewportCalibrator::from_resolution(PhysicalSize::new(w, h)).unwrap();
            assert_eq!(layout, ViewportLayout::Native16By9);
            assert_eq!(vt.offset_x, 0);
            assert_eq!(vt.offset_y, 0);
            assert_eq!(vt.effective_width, w);
            assert_eq!(vt.effective_height, h);

            let center = vt.logical_to_physical(LogicalPoint::new(960.0, 540.0));
            assert_eq!(center, PhysicalPoint::new(w / 2, h / 2));
        }
    }

    #[test]
    fn calibrates_20_9_and_21_9_ultrawide_phones_with_border_detection() {
        // 2400x1080 (20:9): effective 1920x1080, offset_x = 240
        let mut frame = RgbaFrame::solid(2400, 1080, [10, 24, 68, 255], 1); // FGO deep blue border
                                                                            // Fill inner 16:9 viewport with bright game content (slightly shifted by +2px to verify refinement)
        for y in 0..1080 {
            for x in 242..(242 + 1920) {
                frame.set_pixel(x, y, [220, 210, 200, 255]);
            }
        }
        let res = ViewportCalibrator::calibrate_frame(&frame).unwrap();
        assert_eq!(res.layout, ViewportLayout::UltrawidePillarboxed);
        assert!(res.border_verified);
        assert_eq!(res.transform.offset_x, 242);
        assert_eq!(res.transform.effective_width, 1920);
        assert_eq!(res.transform.effective_height, 1080);

        // 2520x1080 (21:9): effective 1920x1080, offset_x = 300
        let (vt_21_9, layout_21_9) =
            ViewportCalibrator::from_resolution(PhysicalSize::new(2520, 1080)).unwrap();
        assert_eq!(layout_21_9, ViewportLayout::UltrawidePillarboxed);
        assert_eq!(vt_21_9.offset_x, 300);
        assert_eq!(vt_21_9.effective_width, 1920);

        // 3200x1440 (20:9 WQHD+): effective 2560x1440, offset_x = 320
        let (vt_wqhd, _) =
            ViewportCalibrator::from_resolution(PhysicalSize::new(3200, 1440)).unwrap();
        assert_eq!(vt_wqhd.offset_x, 320);
        assert_eq!(vt_wqhd.effective_width, 2560);
        assert_eq!(vt_wqhd.effective_height, 1440);
        let mapped = vt_wqhd.logical_to_physical(LogicalPoint::new(1920.0, 1080.0));
        assert_eq!(mapped, PhysicalPoint::new(2880, 1439));
    }

    #[test]
    fn calibrates_4_3_tablet_with_top_bottom_letterbox() {
        // 1600x1200 (4:3): effective 1600x900, offset_y = 150
        let mut frame = RgbaFrame::solid(1600, 1200, [0, 0, 0, 255], 1);
        for y in 150..(150 + 900) {
            for x in 0..1600 {
                frame.set_pixel(x, y, [180, 190, 200, 255]);
            }
        }
        let res = ViewportCalibrator::calibrate_frame(&frame).unwrap();
        assert_eq!(res.layout, ViewportLayout::TallLetterboxed);
        assert!(res.border_verified);
        assert_eq!(res.transform.offset_x, 0);
        assert_eq!(res.transform.offset_y, 150);
        assert_eq!(res.transform.effective_width, 1600);
        assert_eq!(res.transform.effective_height, 900);

        // Check bidirectional mapping at top-left and center
        assert_eq!(
            res.transform
                .logical_to_physical(LogicalPoint::new(0.0, 0.0)),
            PhysicalPoint::new(0, 150)
        );
        let back = res
            .transform
            .physical_to_logical(PhysicalPoint::new(800, 600))
            .unwrap();
        assert!((back.x - 960.0).abs() < 0.01);
        assert!((back.y - 540.0).abs() < 0.01);
        // Letterbox margin returns None
        assert!(res
            .transform
            .physical_to_logical(PhysicalPoint::new(800, 50))
            .is_none());
    }

    #[test]
    fn normalizes_cropped_ultrawide_frame_to_1920x1080() {
        // Synthetic 800x360 (20:9 -> effective 640x360 at ox=80)
        let mut frame = RgbaFrame::solid(800, 360, [0, 0, 128, 255], 42);
        for y in 0..360 {
            for x in 80..(80 + 640) {
                frame.set_pixel(x, y, [250, 100, 50, 255]);
            }
        }
        let res = ViewportCalibrator::calibrate_frame(&frame).unwrap();
        let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &res.transform).unwrap();
        assert_eq!(norm.width, 1920);
        assert_eq!(norm.height, 1080);
        assert_eq!(norm.timestamp_ms, 42);
        // Center and corners inside effective area should be orange, NOT blue border
        assert_eq!(norm.pixel(960, 540), Some([250, 100, 50, 255]));
        assert_eq!(norm.pixel(10, 10), Some([250, 100, 50, 255]));
        assert_eq!(norm.pixel(1910, 1070), Some([250, 100, 50, 255]));
    }
}
