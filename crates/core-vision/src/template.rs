//! Glyph-level template matching for button labels.
//!
//! Plain grayscale correlation of a whole button cannot tell `掃蕩` from `挑戰`: the stone-texture
//! backdrop dominates the pixels and scores 0.9+ on any button of that style. This matcher
//! therefore works on **local contrast** (luma minus its 9x9 box mean), which removes the
//! backdrop and keeps the label strokes, and scores with zero-mean normalised cross-correlation
//! (invariant to brightness and contrast changes such as a pulsing glow).
//!
//! Measured on 25 live MementoMori frames: a template scored 0.63-1.00 where its label is on
//! screen and at most 0.48 anywhere else (see `docs`/CHANGELOG rc.45 for the matrix).
//!
//! Search is coarse-to-fine: a half-resolution scan of the whole search window, then an exact
//! full-resolution refinement around the best coarse position.

use ephemeris_plugin_sdk::{LogicalPoint, LogicalRect};

/// Side of the box used to estimate the local background (odd).
const CONTRAST_BOX: usize = 9;
/// Full-resolution refinement radius (pixels) around the coarse optimum.
const REFINE_RADIUS: i32 = 3;
/// Width of the border strip a template drops (half the contrast box).
const INSET: usize = CONTRAST_BOX / 2;
/// Coarse peaks that are each refined at full resolution. A small label on a busy backdrop has a
/// flat coarse score map whose highest peak can sit several pixels off; keeping a few separated
/// peaks makes the exact stage find the true position.
const COARSE_CANDIDATES: usize = 8;
/// Minimum distance (in half-resolution cells, on one axis) between two coarse candidates.
const COARSE_CANDIDATE_GAP: usize = 3;
/// Smallest crop that still leaves an interior after the border strip is dropped.
const MIN_CROP: usize = 2 * INSET + 4;

/// Luma plane (`0.299 R + 0.587 G + 0.114 B`) of a tightly packed RGBA image.
fn luma_plane(rgba: &[u8], w: usize, h: usize) -> Vec<f32> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .take(w * h)
        .map(|px| 0.299 * f32::from(px[0]) + 0.587 * f32::from(px[1]) + 0.114 * f32::from(px[2]))
        .collect()
}

/// `value - local box mean` with the box clamped at the image border.
fn contrast_plane(luma: &[f32], w: usize, h: usize) -> Vec<f32> {
    let stride = w + 1;
    let mut integ = vec![0f64; stride * (h + 1)];
    for y in 0..h {
        let mut row = 0f64;
        for x in 0..w {
            row += f64::from(luma[y * w + x]);
            integ[(y + 1) * stride + x + 1] = integ[y * stride + x + 1] + row;
        }
    }
    let r = CONTRAST_BOX / 2;
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let sum = integ[y1 * stride + x1] - integ[y0 * stride + x1] - integ[y1 * stride + x0]
                + integ[y0 * stride + x0];
            let n = ((y1 - y0) * (x1 - x0)) as f64;
            out[y * w + x] = luma[y * w + x] - (sum / n) as f32;
        }
    }
    out
}

/// 2x2 box downsample (odd trailing row/column dropped).
fn half_plane(p: &[f32], w: usize, h: usize) -> (Vec<f32>, usize, usize) {
    let (hw, hh) = (w / 2, h / 2);
    let mut out = vec![0f32; hw * hh];
    for y in 0..hh {
        for x in 0..hw {
            let i = 2 * y * w + 2 * x;
            out[y * hw + x] = 0.25 * (p[i] + p[i + 1] + p[i + w] + p[i + w + 1]);
        }
    }
    (out, hw, hh)
}

fn zero_mean(p: &[f32]) -> Vec<f32> {
    let mean = p.iter().sum::<f32>() / p.len().max(1) as f32;
    p.iter().map(|v| v - mean).collect()
}

fn l2(p: &[f32]) -> f32 {
    p.iter().map(|v| v * v).sum::<f32>().sqrt()
}

/// Summed-area tables of a plane and of its squares, for O(1) window statistics.
struct Integral {
    s1: Vec<f64>,
    s2: Vec<f64>,
    stride: usize,
}

impl Integral {
    fn new(p: &[f32], w: usize, h: usize) -> Self {
        let stride = w + 1;
        let mut s1 = vec![0f64; stride * (h + 1)];
        let mut s2 = vec![0f64; stride * (h + 1)];
        for y in 0..h {
            let (mut r1, mut r2) = (0f64, 0f64);
            for x in 0..w {
                let v = f64::from(p[y * w + x]);
                r1 += v;
                r2 += v * v;
                s1[(y + 1) * stride + x + 1] = s1[y * stride + x + 1] + r1;
                s2[(y + 1) * stride + x + 1] = s2[y * stride + x + 1] + r2;
            }
        }
        Self { s1, s2, stride }
    }

    fn window(&self, x: usize, y: usize, tw: usize, th: usize) -> (f64, f64) {
        let s = self.stride;
        let at = |t: &Vec<f64>| {
            t[(y + th) * s + x + tw] - t[y * s + x + tw] - t[(y + th) * s + x] + t[y * s + x]
        };
        (at(&self.s1), at(&self.s2))
    }
}

/// Normalised cross-correlation of `tpl` (zero mean, norm `tnorm`) placed at `(x, y)` of `plane`.
#[allow(clippy::too_many_arguments)]
fn ncc_at(
    plane: &[f32],
    pw: usize,
    integ: &Integral,
    tpl: &[f32],
    tw: usize,
    th: usize,
    tnorm: f32,
    x: usize,
    y: usize,
) -> f32 {
    let mut num = 0f32;
    for ty in 0..th {
        let row = &plane[(y + ty) * pw + x..(y + ty) * pw + x + tw];
        let trow = &tpl[ty * tw..(ty + 1) * tw];
        num += row.iter().zip(trow).map(|(a, b)| a * b).sum::<f32>();
    }
    let (s1, s2) = integ.window(x, y, tw, th);
    let n = (tw * th) as f64;
    let var = (s2 - s1 * s1 / n).max(1e-6);
    (f64::from(num) / (var.sqrt() * f64::from(tnorm))) as f32
}

/// A button label prepared for matching (local contrast, zero mean, at full and half scale).
///
/// Only the **interior** of the crop is matched: a strip `INSET` wide at the border is dropped.
/// The local contrast of those border pixels depends on pixels *outside* the crop, which the
/// template cannot see; on screen the frame's contrast plane does see them, so a border strip
/// would make the score depend on whatever surrounds the button and on where the search window
/// happens to be cut. Without it the template scores 1.00 wherever its label is pasted.
#[derive(Debug, Clone)]
pub struct GlyphTemplate {
    /// Zero-mean local contrast of the interior, at full resolution.
    full: Vec<f32>,
    /// Interior size at full resolution.
    iw: usize,
    ih: usize,
    /// Zero-mean local contrast of the interior, at half resolution.
    half: Vec<f32>,
    hw: usize,
    hh: usize,
    full_norm: f32,
    half_norm: f32,
}

impl GlyphTemplate {
    /// Builds a template from a tightly packed RGBA crop. `None` when the crop is too small to
    /// leave an interior or has no structure to match (a flat patch would correlate with
    /// everything).
    pub fn from_rgba(rgba: &[u8], width: u32, height: u32) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        if w < MIN_CROP || h < MIN_CROP || rgba.len() < w * h * 4 {
            return None;
        }
        let contrast = contrast_plane(&luma_plane(rgba, w, h), w, h);
        let (half_raw, half_stride, _) = half_plane(&contrast, w, h);
        let full = zero_mean(&interior(&contrast, w, INSET));
        let half = zero_mean(&interior(&half_raw, half_stride, INSET / 2));
        let (iw, ih) = (w - 2 * INSET, h - 2 * INSET);
        let (hw, hh) = (iw / 2, ih / 2);
        let (full_norm, half_norm) = (l2(&full), l2(&half));
        if full.len() != iw * ih || half.len() != hw * hh || full_norm < 1e-3 || half_norm < 1e-3 {
            return None;
        }
        Some(Self {
            full,
            iw,
            ih,
            half,
            hw,
            hh,
            full_norm,
            half_norm,
        })
    }

    /// Size in pixels of the crop the template was built from. The interior that is matched
    /// is concentric with it, so a match's centre is also the centre of this crop.
    pub fn size(&self) -> (u32, u32) {
        ((self.iw + 2 * INSET) as u32, (self.ih + 2 * INSET) as u32)
    }
}

/// The `x0..x0 + iw`, `y0..y0 + ih` block of a `stride`-wide plane, packed row by row.
fn interior(plane: &[f32], stride: usize, inset: usize) -> Vec<f32> {
    let iw = stride - 2 * inset;
    let rows = plane.len() / stride - 2 * inset;
    (0..rows)
        .flat_map(|y| {
            let row = (y + inset) * stride + inset;
            plane[row..row + iw].iter().copied()
        })
        .collect()
}

/// Best match of a template inside a search window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphMatch {
    /// Centre of the matched label, in the frame's pixel space.
    pub center: LogicalPoint,
    /// Normalised cross-correlation, `-1..=1`.
    pub score: f32,
}

/// Finds `tpl` inside `search` (frame pixel coordinates) of a tightly packed RGBA frame and
/// returns the best position when its score reaches `min_score`.
pub fn find_glyph(
    rgba: &[u8],
    frame_w: u32,
    frame_h: u32,
    tpl: &GlyphTemplate,
    search: LogicalRect,
    min_score: f32,
) -> Option<GlyphMatch> {
    let (fw, fh) = (frame_w as usize, frame_h as usize);
    if rgba.len() < fw * fh * 4 {
        return None;
    }
    let x0 = search.x.max(0.0).floor() as usize;
    let y0 = search.y.max(0.0).floor() as usize;
    let x1 = ((search.x + search.width).max(0.0).ceil() as usize).min(fw);
    let y1 = ((search.y + search.height).max(0.0).ceil() as usize).min(fh);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (rw, rh) = (x1 - x0, y1 - y0);
    let (iw, ih) = (tpl.iw, tpl.ih);
    if rw < iw || rh < ih {
        return None;
    }

    let mut luma = Vec::with_capacity(rw * rh);
    for y in y0..y1 {
        let row = &rgba[(y * fw + x0) * 4..(y * fw + x1) * 4];
        luma.extend(row.as_chunks::<4>().0.iter().map(|px| {
            0.299 * f32::from(px[0]) + 0.587 * f32::from(px[1]) + 0.114 * f32::from(px[2])
        }));
    }
    let contrast = contrast_plane(&luma, rw, rh);

    // Coarse: every position at half resolution, keeping a few separated peaks.
    let (half_plane_data, hrw, hrh) = half_plane(&contrast, rw, rh);
    let mut scores: Vec<f32> = Vec::new();
    let (sw, sh) = (hrw.saturating_sub(tpl.hw), hrh.saturating_sub(tpl.hh));
    if hrw >= tpl.hw && hrh >= tpl.hh {
        let integ = Integral::new(&half_plane_data, hrw, hrh);
        for y in 0..=sh {
            for x in 0..=sw {
                scores.push(ncc_at(
                    &half_plane_data,
                    hrw,
                    &integ,
                    &tpl.half,
                    tpl.hw,
                    tpl.hh,
                    tpl.half_norm,
                    x,
                    y,
                ));
            }
        }
    }
    let mut candidates: Vec<(usize, usize)> = Vec::with_capacity(COARSE_CANDIDATES);
    if !scores.is_empty() {
        let mut order: Vec<usize> = (0..scores.len()).collect();
        order.sort_unstable_by(|&a, &b| scores[b].total_cmp(&scores[a]));
        for i in order {
            let (x, y) = (i % (sw + 1), i / (sw + 1));
            if candidates.iter().any(|&(cx, cy)| {
                cx.abs_diff(x) < COARSE_CANDIDATE_GAP && cy.abs_diff(y) < COARSE_CANDIDATE_GAP
            }) {
                continue;
            }
            candidates.push((x, y));
            if candidates.len() == COARSE_CANDIDATES {
                break;
            }
        }
    }

    // Fine: exact positions around each coarse peak.
    let integ_full = Integral::new(&contrast, rw, rh);
    let mut fine = (f32::MIN, 0usize, 0usize);
    for &(cx, cy) in &candidates {
        let (cx, cy) = ((cx * 2) as i32, (cy * 2) as i32);
        for dy in -REFINE_RADIUS..=REFINE_RADIUS {
            for dx in -REFINE_RADIUS..=REFINE_RADIUS {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 {
                    continue;
                }
                let (x, y) = (x as usize, y as usize);
                if x + iw > rw || y + ih > rh {
                    continue;
                }
                let s = ncc_at(
                    &contrast,
                    rw,
                    &integ_full,
                    &tpl.full,
                    iw,
                    ih,
                    tpl.full_norm,
                    x,
                    y,
                );
                if s > fine.0 {
                    fine = (s, x, y);
                }
            }
        }
    }
    if fine.0 < min_score {
        return None;
    }
    // `fine` places the interior, which shares the centre of the whole crop.
    Some(GlyphMatch {
        center: LogicalPoint::new(
            x0 as f32 + fine.1 as f32 + tpl.iw as f32 / 2.0,
            y0 as f32 + fine.2 as f32 + tpl.ih as f32 / 2.0,
        ),
        score: fine.0,
    })
}

/// [`find_glyph`] for every separate occurrence: each coarse peak is refined on its own and every
/// refined position that reaches `min_score` is kept, peaks closer than `separation` collapsed to
/// the higher-scoring one. Results come back best score first. A page listing several claimable
/// rows shows several 「領取」 buttons; the single-match variant above would report only one.
pub fn find_glyph_all(
    rgba: &[u8],
    frame_w: u32,
    frame_h: u32,
    tpl: &GlyphTemplate,
    search: LogicalRect,
    min_score: f32,
    separation: f32,
) -> Vec<GlyphMatch> {
    let (fw, fh) = (frame_w as usize, frame_h as usize);
    if rgba.len() < fw * fh * 4 {
        return Vec::new();
    }
    let x0 = search.x.max(0.0).floor() as usize;
    let y0 = search.y.max(0.0).floor() as usize;
    let x1 = ((search.x + search.width).max(0.0).ceil() as usize).min(fw);
    let y1 = ((search.y + search.height).max(0.0).ceil() as usize).min(fh);
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    let (rw, rh) = (x1 - x0, y1 - y0);
    let (iw, ih) = (tpl.iw, tpl.ih);
    if rw < iw || rh < ih {
        return Vec::new();
    }

    let mut luma = Vec::with_capacity(rw * rh);
    for y in y0..y1 {
        let row = &rgba[(y * fw + x0) * 4..(y * fw + x1) * 4];
        luma.extend(row.as_chunks::<4>().0.iter().map(|px| {
            0.299 * f32::from(px[0]) + 0.587 * f32::from(px[1]) + 0.114 * f32::from(px[2])
        }));
    }
    let contrast = contrast_plane(&luma, rw, rh);
    let (half_plane_data, hrw, hrh) = half_plane(&contrast, rw, rh);
    let mut scores: Vec<f32> = Vec::new();
    let (sw, sh) = (hrw.saturating_sub(tpl.hw), hrh.saturating_sub(tpl.hh));
    if hrw >= tpl.hw && hrh >= tpl.hh {
        let integ = Integral::new(&half_plane_data, hrw, hrh);
        for y in 0..=sh {
            for x in 0..=sw {
                scores.push(ncc_at(
                    &half_plane_data,
                    hrw,
                    &integ,
                    &tpl.half,
                    tpl.hw,
                    tpl.hh,
                    tpl.half_norm,
                    x,
                    y,
                ));
            }
        }
    }
    // Keep every coarse peak above a lenient floor (the fine pass decides the real threshold), the
    // same way `find_glyph` keeps `COARSE_CANDIDATES` of them — but not only the best few.
    let coarse_floor = (min_score - 0.15).max(0.0);
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_unstable_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let mut candidates: Vec<(usize, usize)> = Vec::new();
    for i in order {
        if scores[i] < coarse_floor {
            break;
        }
        let (x, y) = (i % (sw + 1), i / (sw + 1));
        if candidates.iter().any(|&(cx, cy)| {
            cx.abs_diff(x) < COARSE_CANDIDATE_GAP && cy.abs_diff(y) < COARSE_CANDIDATE_GAP
        }) {
            continue;
        }
        candidates.push((x, y));
        // A page can hold a dozen claimable rows; beyond this the coarse pass has certainly
        // covered them and the frame is pathological anyway.
        if candidates.len() == 4 * COARSE_CANDIDATES {
            break;
        }
    }

    let integ_full = Integral::new(&contrast, rw, rh);
    let mut matches: Vec<GlyphMatch> = Vec::new();
    for &(cx, cy) in &candidates {
        let (cx, cy) = ((cx * 2) as i32, (cy * 2) as i32);
        let mut fine = (f32::MIN, 0usize, 0usize);
        for dy in -REFINE_RADIUS..=REFINE_RADIUS {
            for dx in -REFINE_RADIUS..=REFINE_RADIUS {
                let (x, y) = (cx + dx, cy + dy);
                if x < 0 || y < 0 {
                    continue;
                }
                let (x, y) = (x as usize, y as usize);
                if x + iw > rw || y + ih > rh {
                    continue;
                }
                let s = ncc_at(
                    &contrast,
                    rw,
                    &integ_full,
                    &tpl.full,
                    iw,
                    ih,
                    tpl.full_norm,
                    x,
                    y,
                );
                if s > fine.0 {
                    fine = (s, x, y);
                }
            }
        }
        if fine.0 < min_score {
            continue;
        }
        matches.push(GlyphMatch {
            center: LogicalPoint::new(
                x0 as f32 + fine.1 as f32 + tpl.iw as f32 / 2.0,
                y0 as f32 + fine.2 as f32 + tpl.ih as f32 / 2.0,
            ),
            score: fine.0,
        });
    }
    // Non-maximum suppression over the label's own footprint: a weaker match whose centre lies
    // inside a stronger match's template window is that same label seen at a partial shift (text
    // strokes repeat, so shifted windows still correlate), not a second button. `separation` is a
    // floor for very small templates.
    matches.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
    let (win_x, win_y) = ((iw as f32).max(separation), (ih as f32).max(separation));
    let mut kept: Vec<GlyphMatch> = Vec::with_capacity(matches.len());
    for m in matches {
        if kept.iter().any(|k| {
            (k.center.x - m.center.x).abs() < win_x && (k.center.y - m.center.y).abs() < win_y
        }) {
            continue;
        }
        kept.push(m);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic mid-grey noise frame.
    fn noise_frame(w: usize, h: usize, seed: u32) -> Vec<u8> {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(12_345);
        let mut out = Vec::with_capacity(w * h * 4);
        for _ in 0..w * h {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = 90 + ((state >> 24) % 70) as u8;
            out.extend_from_slice(&[v, v, v, 255]);
        }
        out
    }

    /// A stroke-like 60x30 pattern (bars and a diagonal) standing in for a button label.
    fn pattern_rgba() -> (Vec<u8>, u32, u32) {
        let (w, h) = (60usize, 30usize);
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let on = (x / 6 + y / 5).is_multiple_of(3)
                    || (x + y).is_multiple_of(17)
                    || (x > 40 && y < 12);
                let v = if on { 235 } else { 50 };
                out.extend_from_slice(&[v, v, v, 255]);
            }
        }
        (out, w as u32, h as u32)
    }

    fn paste(frame: &mut [u8], fw: usize, pat: &[u8], pw: usize, ph: usize, x: usize, y: usize) {
        for py in 0..ph {
            let dst = ((y + py) * fw + x) * 4;
            frame[dst..dst + pw * 4].copy_from_slice(&pat[py * pw * 4..(py + 1) * pw * 4]);
        }
    }

    fn whole(w: usize, h: usize) -> LogicalRect {
        LogicalRect::new(0.0, 0.0, w as f32, h as f32)
    }

    #[test]
    fn finds_a_pasted_pattern_at_its_exact_position() {
        let (fw, fh) = (400usize, 200usize);
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        let mut frame = noise_frame(fw, fh, 7);
        paste(&mut frame, fw, &pat, pw as usize, ph as usize, 137, 71);
        let m = find_glyph(&frame, fw as u32, fh as u32, &tpl, whole(fw, fh), 0.6).unwrap();
        assert!((m.center.x - 167.0).abs() <= 1.0, "x {}", m.center.x);
        assert!((m.center.y - 86.0).abs() <= 1.0, "y {}", m.center.y);
        assert!(m.score > 0.9, "score {}", m.score);
    }

    #[test]
    fn finds_an_odd_offset_pattern_that_half_resolution_alone_would_blur() {
        // Odd pixel offsets break the 2x2 sampling phase; the full-resolution refinement fixes it.
        let (fw, fh) = (300usize, 160usize);
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        let mut frame = noise_frame(fw, fh, 11);
        paste(&mut frame, fw, &pat, pw as usize, ph as usize, 81, 53);
        let m = find_glyph(&frame, fw as u32, fh as u32, &tpl, whole(fw, fh), 0.6).unwrap();
        assert!((m.center.x - 111.0).abs() <= 1.0 && (m.center.y - 68.0).abs() <= 1.0);
        assert!(m.score > 0.9, "score {}", m.score);
    }

    #[test]
    fn does_not_match_a_frame_without_the_pattern() {
        let (fw, fh) = (400usize, 200usize);
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        let frame = noise_frame(fw, fh, 21);
        assert!(find_glyph(&frame, fw as u32, fh as u32, &tpl, whole(fw, fh), 0.6).is_none());
    }

    #[test]
    fn all_variant_finds_every_separate_occurrence_and_collapses_close_ones() {
        let (fw, fh) = (700usize, 260usize);
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        let mut frame = noise_frame(fw, fh, 31);
        paste(&mut frame, fw, &pat, pw as usize, ph as usize, 60, 40); // centre (90, 55)
        paste(&mut frame, fw, &pat, pw as usize, ph as usize, 420, 150); // centre (450, 165)
        let ms = find_glyph_all(&frame, fw as u32, fh as u32, &tpl, whole(fw, fh), 0.6, 24.0);
        assert_eq!(ms.len(), 2, "{ms:?}");
        assert!(ms
            .iter()
            .any(|m| (m.center.x - 90.0).abs() <= 1.0 && (m.center.y - 55.0).abs() <= 1.0));
        assert!(ms
            .iter()
            .any(|m| (m.center.x - 450.0).abs() <= 1.0 && (m.center.y - 165.0).abs() <= 1.0));
        assert!(ms[0].score >= ms[1].score, "best first");

        // One occurrence: exactly one match, even though the coarse pass holds several nearby
        // peaks; the separation collapse keeps the page's one button from counting twice.
        let mut single = noise_frame(fw, fh, 31);
        paste(&mut single, fw, &pat, pw as usize, ph as usize, 60, 40);
        let ms = find_glyph_all(
            &single,
            fw as u32,
            fh as u32,
            &tpl,
            whole(fw, fh),
            0.6,
            24.0,
        );
        assert_eq!(ms.len(), 1, "{ms:?}");
    }

    #[test]
    fn tolerates_brightness_and_contrast_changes_of_the_label() {
        let (fw, fh) = (400usize, 200usize);
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        // A dimmed, lower-contrast rendition (e.g. a glow fading) of the same label.
        let dim: Vec<u8> = pat
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let v = (f32::from(p[0]) * 0.55 + 30.0) as u8;
                [v, v, v, 255]
            })
            .collect();
        let mut frame = noise_frame(fw, fh, 5);
        paste(&mut frame, fw, &dim, pw as usize, ph as usize, 250, 120);
        let m = find_glyph(&frame, fw as u32, fh as u32, &tpl, whole(fw, fh), 0.6).unwrap();
        assert!((m.center.x - 280.0).abs() <= 1.0 && (m.center.y - 135.0).abs() <= 1.0);
    }

    #[test]
    fn respects_the_search_window() {
        let (fw, fh) = (400usize, 200usize);
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        let mut frame = noise_frame(fw, fh, 3);
        paste(&mut frame, fw, &pat, pw as usize, ph as usize, 300, 20);
        // Window on the left half only: the pattern in the right half must not be found.
        let left = LogicalRect::new(0.0, 0.0, 200.0, 200.0);
        assert!(find_glyph(&frame, fw as u32, fh as u32, &tpl, left, 0.6).is_none());
        let right = LogicalRect::new(250.0, 0.0, 150.0, 100.0);
        assert!(find_glyph(&frame, fw as u32, fh as u32, &tpl, right, 0.6).is_some());
    }

    #[test]
    fn rejects_flat_templates_and_windows_smaller_than_the_template() {
        let flat = vec![128u8; 40 * 20 * 4];
        assert!(GlyphTemplate::from_rgba(&flat, 40, 20).is_none());
        assert!(GlyphTemplate::from_rgba(&[0u8; 16], 2, 2).is_none());
        // A crop with no interior left after the border strip is dropped.
        assert!(GlyphTemplate::from_rgba(&[90u8; 11 * 11 * 4], 11, 11).is_none());

        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        assert_eq!(tpl.size(), (60, 30));
        let frame = noise_frame(100, 100, 1);
        let tiny = LogicalRect::new(0.0, 0.0, 30.0, 30.0);
        assert!(find_glyph(&frame, 100, 100, &tpl, tiny, 0.0).is_none());
    }

    #[test]
    fn a_label_pasted_on_a_backdrop_scores_the_same_whatever_the_search_window_cuts() {
        // The template is built from a crop whose border contrast depends on pixels outside it.
        // Once pasted on a flat backdrop those pixels differ, and a search window cut through
        // the label's own border must not change the score either.
        let (pat, pw, ph) = pattern_rgba();
        let tpl = GlyphTemplate::from_rgba(&pat, pw, ph).unwrap();
        let (fw, fh) = (300usize, 200usize);
        let mut frame = vec![70u8; fw * fh * 4];
        for px in frame.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        paste(&mut frame, fw, &pat, pw as usize, ph as usize, 120, 80);
        for rect in [
            LogicalRect::new(100.0, 60.0, 100.0, 70.0),
            LogicalRect::new(103.0, 64.0, 97.0, 66.0),
            LogicalRect::new(0.0, 0.0, fw as f32, fh as f32),
        ] {
            let m = find_glyph(&frame, fw as u32, fh as u32, &tpl, rect, 0.9).unwrap();
            assert_eq!((m.center.x, m.center.y), (150.0, 95.0), "window {rect:?}");
        }
    }
}
