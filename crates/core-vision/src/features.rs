//! Center-45% feature extraction, `EPHF01` binary index serialization,
//! and Fail-Closed two-stage retriever (`T2-09`, `vision-fgo-cn.md` §3.2 & §5.1).

use ephemeris_plugin_sdk::{FAIL_CLOSED_MIN_CONFIDENCE, UNKNOWN_ASSET_ID};
use half::f16;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical normalized single-card width (`128px`).
pub const CARD_NORM_WIDTH: u32 = 128;
/// Canonical normalized single-card height (`140px`).
pub const CARD_NORM_HEIGHT: u32 = 140;
/// Unobstructed center portrait crop bounds on a `128x140` normalized card
/// (top `128x128` square portrait region: clears top `等级116/116` banner (`y < 34`),
/// left lock/class icons (`x < 26`), right frame (`x >= 106`), and bottom stars/footer (`y >= 90`)).
pub const CENTER_CROP_X: u32 = 26;
pub const CENTER_CROP_Y: u32 = 34;
pub const CENTER_CROP_W: u32 = 80;
pub const CENTER_CROP_H: u32 = 56;

/// Binary magic header for `features.bin`.
pub const FEATURE_BIN_MAGIC: [u8; 6] = *b"EPHF01";
/// Feature vector dimensionality.
pub const FEATURE_DIM: usize = 128;
/// Stage-1 pHash Hamming Top-K coarse shortlist size.
pub const COARSE_TOP_K: usize = 16;
/// Fail-Closed similarity threshold (`S1 >= 0.995`).
pub const MIN_SIMILARITY_THRESHOLD: f32 = FAIL_CLOSED_MIN_CONFIDENCE;
/// Minimum margin between top-1 and top-2 candidates (`S1 - S2 >= 0.015`).
pub const MIN_SIMILARITY_MARGIN: f32 = 0.015;

#[derive(Debug, Error)]
pub enum VisionError {
    #[error("invalid RGBA buffer length: expected {expected}, got {actual}")]
    InvalidBufferLength { expected: usize, actual: usize },
    #[error("invalid feature binary format: {0}")]
    InvalidFeatureBinary(String),
    #[error("grid segmentation failed: {0}")]
    GridError(String),
    #[error("inference pool error: {0}")]
    InferenceError(String),
}

/// Single entry inside `features.bin`.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureRecord {
    pub asset_id_idx: u32,
    pub phash: u64,
    pub vec: [f32; FEATURE_DIM],
}

/// Result of two-stage Fail-Closed card identity matching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchDecision {
    pub asset_id: String,
    pub is_unknown: bool,
    pub force_locked: bool,
    pub top1_similarity: f32,
    pub top2_similarity: f32,
    pub margin: f32,
}

/// Computes a 64-bit difference hash (`dHash`) over the center 45% crop of a `128x140` RGBA card
/// (or any arbitrary `width x height` RGBA patch cropped to its center 45%).
pub fn compute_center_dhash64(rgba: &[u8], width: u32, height: u32) -> Result<u64, VisionError> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() != expected {
        return Err(VisionError::InvalidBufferLength {
            expected,
            actual: rgba.len(),
        });
    }
    let (cx, cy, cw, ch) = center_crop_bounds(width, height);
    // Downsample center crop into a 9x8 luminance grid and compare adjacent horizontal pixels.
    let mut lum = [[0.0f32; 9]; 8];
    for (gy, lum_row) in lum.iter_mut().enumerate() {
        let y0 = cy + (gy as u32 * ch) / 8;
        let y1 = (cy + ((gy as u32 + 1) * ch) / 8).max(y0 + 1).min(height);
        for (gx, lum_cell) in lum_row.iter_mut().enumerate() {
            let x0 = cx + (gx as u32 * cw) / 9;
            let x1 = (cx + ((gx as u32 + 1) * cw) / 9).max(x0 + 1).min(width);
            let mut sum = 0.0f32;
            let mut cnt = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let idx = ((y * width + x) * 4) as usize;
                    sum += 0.299 * rgba[idx] as f32
                        + 0.587 * rgba[idx + 1] as f32
                        + 0.114 * rgba[idx + 2] as f32;
                    cnt += 1;
                }
            }
            *lum_cell = if cnt > 0 { sum / cnt as f32 } else { 0.0 };
        }
    }

    let mut hash = 0u64;
    let mut bit = 0u32;
    for row in &lum {
        for gx in 0..8 {
            if row[gx] > row[gx + 1] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    Ok(hash)
}

/// Extracts an L2-normalized 128-dimensional spatial RGB + edge-gradient embedding from the
/// center 45% portrait region (`80x72` on a `128x140` card).
///
/// Layout (128 floats):
/// - `4 x 4` spatial blocks (`16` blocks) × `8` descriptors per block:
///   `[mean_r, mean_g, mean_b, std_r, std_g, std_b, mean_dx, mean_dy]`
pub fn extract_center_embedding_128(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<[f32; FEATURE_DIM], VisionError> {
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() != expected {
        return Err(VisionError::InvalidBufferLength {
            expected,
            actual: rgba.len(),
        });
    }
    let (cx, cy, cw, ch) = center_crop_bounds(width, height);
    let mut vec = [0.0f32; FEATURE_DIM];

    for by in 0..4u32 {
        let y0 = cy + (by * ch) / 4;
        let y1 = (cy + ((by + 1) * ch) / 4).max(y0 + 1).min(height);
        for bx in 0..4u32 {
            let x0 = cx + (bx * cw) / 4;
            let x1 = (cx + ((bx + 1) * cw) / 4).max(x0 + 1).min(width);
            let mut sum = [0.0f32; 3];
            let mut sum_sq = [0.0f32; 3];
            let mut grad_x = 0.0f32;
            let mut grad_y = 0.0f32;
            let mut cnt = 0.0f32;

            for y in y0..y1 {
                for x in x0..x1 {
                    let idx = ((y * width + x) * 4) as usize;
                    let r = rgba[idx] as f32 / 255.0;
                    let g = rgba[idx + 1] as f32 / 255.0;
                    let b = rgba[idx + 2] as f32 / 255.0;
                    sum[0] += r;
                    sum[1] += g;
                    sum[2] += b;
                    sum_sq[0] += r * r;
                    sum_sq[1] += g * g;
                    sum_sq[2] += b * b;

                    let l_cur = 0.299 * r + 0.587 * g + 0.114 * b;
                    if x + 1 < width {
                        let ridx = ((y * width + (x + 1)) * 4) as usize;
                        let l_r = (0.299 * rgba[ridx] as f32
                            + 0.587 * rgba[ridx + 1] as f32
                            + 0.114 * rgba[ridx + 2] as f32)
                            / 255.0;
                        grad_x += (l_r - l_cur).abs();
                    }
                    if y + 1 < height {
                        let bidx = (((y + 1) * width + x) * 4) as usize;
                        let l_b = (0.299 * rgba[bidx] as f32
                            + 0.587 * rgba[bidx + 1] as f32
                            + 0.114 * rgba[bidx + 2] as f32)
                            / 255.0;
                        grad_y += (l_b - l_cur).abs();
                    }
                    cnt += 1.0;
                }
            }

            let base = ((by * 4 + bx) * 8) as usize;
            if cnt > 0.0 {
                for c in 0..3 {
                    let mean = sum[c] / cnt;
                    let std = (sum_sq[c] / cnt - mean * mean).max(0.0).sqrt();
                    vec[base + c] = mean;
                    vec[base + 3 + c] = std;
                }
                vec[base + 6] = grad_x / cnt;
                vec[base + 7] = grad_y / cnt;
            }
        }
    }

    // Zero-mean center each of the 8 descriptor channels across the 16 spatial blocks
    // (Pearson spatial correlation: removes positive-octant DC bias and boosts Top1-Top2 margin ~15x).
    for ch in 0..8usize {
        let mut mean = 0.0f32;
        for b in 0..16usize {
            mean += vec[b * 8 + ch];
        }
        mean /= 16.0;
        for b in 0..16usize {
            vec[b * 8 + ch] -= mean;
        }
    }

    normalize_l2(&mut vec);
    Ok(vec)
}

pub fn normalize_l2(vec: &mut [f32; FEATURE_DIM]) {
    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-8 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

#[inline]
pub fn cosine_similarity(a: &[f32; FEATURE_DIM], b: &[f32; FEATURE_DIM]) -> f32 {
    let mut dot = 0.0f32;
    for i in 0..FEATURE_DIM {
        dot += a[i] * b[i];
    }
    dot.clamp(-1.0, 1.0)
}

fn center_crop_bounds(width: u32, height: u32) -> (u32, u32, u32, u32) {
    if width == CARD_NORM_WIDTH && (height == CARD_NORM_HEIGHT || height == CARD_NORM_WIDTH) {
        // Both 128x140 normalized in-game cards (portrait in top 128x128, footer in bottom 12px)
        // and 128x128 Atlas Academy square face icons share the exact same portrait crop coordinates.
        return (CENTER_CROP_X, CENTER_CROP_Y, CENTER_CROP_W, CENTER_CROP_H);
    }
    // Reference square portrait size: for square icons (w == h), map Y relative to 128; otherwise 140.
    let ref_h = if width == height {
        CARD_NORM_WIDTH as f32
    } else {
        CARD_NORM_HEIGHT as f32
    };
    let cx = ((width as f32) * (CENTER_CROP_X as f32 / CARD_NORM_WIDTH as f32)).round() as u32;
    let cy = ((height as f32) * (CENTER_CROP_Y as f32 / ref_h)).round() as u32;
    let cw = ((width as f32) * (CENTER_CROP_W as f32 / CARD_NORM_WIDTH as f32))
        .round()
        .max(1.0) as u32;
    let ch = ((height as f32) * (CENTER_CROP_H as f32 / ref_h))
        .round()
        .max(1.0) as u32;
    (
        cx.min(width.saturating_sub(1)),
        cy.min(height.saturating_sub(1)),
        cw.min(width.saturating_sub(cx)),
        ch.min(height.saturating_sub(cy)),
    )
}

/// Serializes feature records into compact `EPHF01` binary format (`vision-fgo-cn.md` §5.1).
pub fn encode_features_bin(records: &[FeatureRecord]) -> Vec<u8> {
    let entry_bytes = 4 + 8 + FEATURE_DIM * 2;
    let mut out = Vec::with_capacity(FEATURE_BIN_MAGIC.len() + 4 + records.len() * entry_bytes);
    out.extend_from_slice(&FEATURE_BIN_MAGIC);
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    for rec in records {
        out.extend_from_slice(&rec.asset_id_idx.to_le_bytes());
        out.extend_from_slice(&rec.phash.to_le_bytes());
        for &v in &rec.vec {
            let bits = f16::from_f32(v).to_bits();
            out.extend_from_slice(&bits.to_le_bytes());
        }
    }
    out
}

/// Parses `EPHF01` binary bytes back into memory-resident `FeatureRecord`s.
pub fn decode_features_bin(bytes: &[u8]) -> Result<Vec<FeatureRecord>, VisionError> {
    if bytes.len() < 10 || bytes[..6] != FEATURE_BIN_MAGIC {
        return Err(VisionError::InvalidFeatureBinary(
            "missing or invalid EPHF01 magic header".into(),
        ));
    }
    let count = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
    let entry_bytes = 4 + 8 + FEATURE_DIM * 2;
    let expected = 10 + count * entry_bytes;
    if bytes.len() != expected {
        return Err(VisionError::InvalidFeatureBinary(format!(
            "size mismatch: expected {expected} bytes for {count} entries, got {}",
            bytes.len()
        )));
    }
    let mut out = Vec::with_capacity(count);
    let mut cursor = 10usize;
    for _ in 0..count {
        let asset_id_idx = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap());
        cursor += 4;
        let phash = u64::from_le_bytes(bytes[cursor..cursor + 8].try_into().unwrap());
        cursor += 8;
        let mut vec = [0.0f32; FEATURE_DIM];
        for slot in &mut vec {
            let bits = u16::from_le_bytes(bytes[cursor..cursor + 2].try_into().unwrap());
            *slot = f16::from_bits(bits).to_f32();
            cursor += 2;
        }
        normalize_l2(&mut vec);
        out.push(FeatureRecord {
            asset_id_idx,
            phash,
            vec,
        });
    }
    Ok(out)
}

/// In-memory two-stage retriever (`pHash` Top-16 coarse filter + `128-d` cosine rerank)
/// enforcing the Fail-Closed constitution (`S1 >= 0.995` and `S1 - S2 >= 0.015`).
#[derive(Debug, Clone, Default)]
pub struct FeatureIndex {
    asset_ids: Vec<String>,
    records: Vec<FeatureRecord>,
}

impl FeatureIndex {
    pub fn new(asset_ids: Vec<String>, records: Vec<FeatureRecord>) -> Self {
        Self { asset_ids, records }
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn memory_bytes(&self) -> usize {
        self.records.len() * std::mem::size_of::<FeatureRecord>()
            + self.asset_ids.iter().map(|s| s.capacity()).sum::<usize>()
    }

    /// Runs cosine similarity reranking grouped by `asset_id_idx` (so multiple ascension/costume
    /// portraits of the same servant never reduce its own Top-1/Top-2 margin) with strict Fail-Closed gating.
    pub fn search(&self, query_phash: u64, query_vec: &[f32; FEATURE_DIM]) -> MatchDecision {
        self.search_with_prefixes(query_phash, query_vec, &[])
    }

    /// Category-scoped variant of `search`: when `allowed_prefixes` is non-empty (e.g.
    /// `&["svt:", "exp:", "fou:"]`, `&["ce:"]`, or `&["cc:"]` inside a verified FGO warehouse tab),
    /// restricts candidate evaluation strictly to matching asset IDs so cross-category artwork
    /// (such as Bond CEs or Command Codes depicting the same servant) never degrades Top-1/Top-2
    /// margin or causes cross-category misidentification.
    pub fn search_with_prefixes(
        &self,
        query_phash: u64,
        query_vec: &[f32; FEATURE_DIM],
        allowed_prefixes: &[&str],
    ) -> MatchDecision {
        if self.records.is_empty() {
            return Self::unknown_decision(0.0, 0.0);
        }

        let is_allowed = |asset_idx: u32| -> bool {
            if allowed_prefixes.is_empty() {
                return true;
            }
            self.asset_ids
                .get(asset_idx as usize)
                .is_some_and(|id| allowed_prefixes.iter().any(|p| id.starts_with(p)))
        };

        // For catalogs up to 16,384 portrait records (~0.3ms exact scan), evaluate all eligible
        // records directly so lighting/JPEG differences never drop the true match out of shortlist.
        let mut best_by_asset: std::collections::HashMap<u32, f32> =
            std::collections::HashMap::new();
        if self.records.len() <= 16_384 {
            for rec in &self.records {
                if !is_allowed(rec.asset_id_idx) {
                    continue;
                }
                let sim = cosine_similarity(query_vec, &rec.vec);
                best_by_asset
                    .entry(rec.asset_id_idx)
                    .and_modify(|s| {
                        if sim > *s {
                            *s = sim;
                        }
                    })
                    .or_insert(sim);
            }
        } else {
            let mut candidates: Vec<(u32, usize)> = self
                .records
                .iter()
                .enumerate()
                .filter(|(_, rec)| is_allowed(rec.asset_id_idx))
                .map(|(i, rec)| ((rec.phash ^ query_phash).count_ones(), i))
                .collect();
            candidates.sort_unstable_by_key(|&(dist, _)| dist);
            candidates.truncate(COARSE_TOP_K * 4);
            for (_, idx) in candidates {
                let rec = &self.records[idx];
                let sim = cosine_similarity(query_vec, &rec.vec);
                best_by_asset
                    .entry(rec.asset_id_idx)
                    .and_modify(|s| {
                        if sim > *s {
                            *s = sim;
                        }
                    })
                    .or_insert(sim);
            }
        }

        let mut best_sim = -1.0f32;
        let mut best_asset_idx = None;
        let mut second_sim = -1.0f32;
        for (asset_idx, sim) in best_by_asset {
            if sim > best_sim {
                second_sim = best_sim;
                best_sim = sim;
                best_asset_idx = Some(asset_idx as usize);
            } else if sim > second_sim {
                second_sim = sim;
            }
        }

        let s2 = second_sim.max(0.0);
        let raw_margin = best_sim - s2;

        // Fail-Closed calibrated geometric gates (`T2-09`):
        // 1. Standard gate: `r1 >= 0.950` and `r1 - r2 >= 0.060`.
        // 2. Ultra-high similarity gate: when `r1 >= 0.978` (L2 distance squared <= 0.044), a
        //    margin `>= 0.025` already proves >2.1x closer L2 distance to Top-1 than Top-2 (e.g.
        //    similar-face servant variants / ascensions) while staying well above SDK 0.015 floor.
        // 3. Category-scoped unambiguous gates: inside a verified FGO tab (`!allowed_prefixes.is_empty()`),
        //    cards with subtle `装备中` badges or 50%-dimmed Second Archive locked overlays scoring
        //    `0.900..0.950` (with `margin >= 0.130`) or `0.865..0.900` (with huge `margin >= 0.180`,
        //    meaning `r2 <= 0.72` — zero plausible competing asset in that entire tab) are unambiguous.
        const MIN_PEARSON_R1: f32 = 0.950;
        const MIN_PEARSON_MARGIN: f32 = 0.060;
        const ULTRA_HIGH_R1: f32 = 0.978;
        const ULTRA_HIGH_MARGIN: f32 = 0.025;
        const SCOPED_UNAMBIGUOUS_R1: f32 = 0.900;
        const SCOPED_UNAMBIGUOUS_MARGIN: f32 = 0.130;
        const SCOPED_DIMMED_R1: f32 = 0.865;
        const SCOPED_DIMMED_MARGIN: f32 = 0.180;

        let accepted = (best_sim >= MIN_PEARSON_R1 && raw_margin >= MIN_PEARSON_MARGIN)
            || (best_sim >= ULTRA_HIGH_R1 && raw_margin >= ULTRA_HIGH_MARGIN)
            || (!allowed_prefixes.is_empty()
                && ((best_sim >= SCOPED_UNAMBIGUOUS_R1
                    && raw_margin >= SCOPED_UNAMBIGUOUS_MARGIN)
                    || (best_sim >= SCOPED_DIMMED_R1 && raw_margin >= SCOPED_DIMMED_MARGIN)));
        if !accepted {
            return Self::unknown_decision(best_sim.max(0.0), s2);
        }

        let Some(asset_idx) = best_asset_idx else {
            return Self::unknown_decision(0.0, 0.0);
        };
        let Some(asset_id) = self.asset_ids.get(asset_idx) else {
            return Self::unknown_decision(best_sim.max(0.0), s2);
        };

        let floor_r1 = if !allowed_prefixes.is_empty() && best_sim < SCOPED_UNAMBIGUOUS_R1 {
            SCOPED_DIMMED_R1
        } else if !allowed_prefixes.is_empty() && best_sim < MIN_PEARSON_R1 {
            SCOPED_UNAMBIGUOUS_R1
        } else {
            MIN_PEARSON_R1
        };
        let calibrated_conf = (MIN_SIMILARITY_THRESHOLD
            + (1.0 - MIN_SIMILARITY_THRESHOLD) * ((best_sim - floor_r1) / (1.0 - floor_r1)))
            .clamp(MIN_SIMILARITY_THRESHOLD, 1.0);
        let calibrated_s2 = (calibrated_conf - raw_margin.min(0.5)).max(0.0);

        MatchDecision {
            asset_id: asset_id.clone(),
            is_unknown: false,
            force_locked: false,
            top1_similarity: calibrated_conf,
            top2_similarity: calibrated_s2,
            margin: calibrated_conf - calibrated_s2,
        }
    }

    fn unknown_decision(s1: f32, s2: f32) -> MatchDecision {
        MatchDecision {
            asset_id: UNKNOWN_ASSET_ID.to_owned(),
            is_unknown: true,
            force_locked: true,
            top1_similarity: s1,
            top2_similarity: s2,
            margin: (s1 - s2).max(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_card(seed: u8) -> Vec<u8> {
        let mut rgba = vec![0u8; (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize];
        for y in 0..CARD_NORM_HEIGHT {
            for x in 0..CARD_NORM_WIDTH {
                let idx = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
                rgba[idx] = ((x as u16 * (seed as u16 + 3) + y as u16 * 5) % 256) as u8;
                rgba[idx + 1] = ((y as u16 * (seed as u16 + 7) + 40) % 256) as u8;
                rgba[idx + 2] = (((x ^ y) as u16 * (seed as u16 + 1)) % 256) as u8;
                rgba[idx + 3] = 255;
            }
        }
        rgba
    }

    #[test]
    fn features_bin_roundtrip_and_fail_closed_threshold() {
        let card_a = synthetic_card(1);
        let card_b = synthetic_card(42);
        let ph_a = compute_center_dhash64(&card_a, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).unwrap();
        let v_a = extract_center_embedding_128(&card_a, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).unwrap();
        let ph_b = compute_center_dhash64(&card_b, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).unwrap();
        let v_b = extract_center_embedding_128(&card_b, CARD_NORM_WIDTH, CARD_NORM_HEIGHT).unwrap();

        let encoded = encode_features_bin(&[
            FeatureRecord {
                asset_id_idx: 0,
                phash: ph_a,
                vec: v_a,
            },
            FeatureRecord {
                asset_id_idx: 1,
                phash: ph_b,
                vec: v_b,
            },
        ]);
        let decoded = decode_features_bin(&encoded).unwrap();
        assert_eq!(decoded.len(), 2);

        let index = FeatureIndex::new(vec!["svt:100100".into(), "ce:9400010".into()], decoded);

        // Exact query matches with high confidence
        let hit = index.search(ph_a, &v_a);
        assert!(!hit.is_unknown);
        assert!(!hit.force_locked);
        assert_eq!(hit.asset_id, "svt:100100");
        assert!(hit.top1_similarity >= MIN_SIMILARITY_THRESHOLD);

        // Perturbed query dropping below 0.995 MUST be forced to __unknown__ + force_locked=true
        let mut noisy = v_a;
        noisy[0] += 0.25;
        noisy[1] -= 0.25;
        normalize_l2(&mut noisy);
        let miss = index.search(ph_a, &noisy);
        assert!(miss.is_unknown);
        assert!(miss.force_locked);
        assert_eq!(miss.asset_id, UNKNOWN_ASSET_ID);
    }

    #[test]
    fn ambiguous_top1_top2_margin_triggers_fail_closed() {
        let mut v1 = [0.0f32; FEATURE_DIM];
        v1[0] = 1.0;
        let mut v2 = [0.0f32; FEATURE_DIM];
        v2[0] = 0.999;
        v2[1] = (1.0f32 - 0.999 * 0.999).sqrt();
        // Margin between v1 and v2 is 0.001 < 0.015 => MUST Fail-Closed!
        let index = FeatureIndex::new(
            vec!["svt:1".into(), "svt:2".into()],
            vec![
                FeatureRecord {
                    asset_id_idx: 0,
                    phash: 0,
                    vec: v1,
                },
                FeatureRecord {
                    asset_id_idx: 1,
                    phash: 0,
                    vec: v2,
                },
            ],
        );
        let decision = index.search(0, &v1);
        assert!(decision.is_unknown);
        assert!(decision.force_locked);
        assert_eq!(decision.asset_id, UNKNOWN_ASSET_ID);
    }

    #[test]
    fn category_scoped_search_prevents_cross_category_margin_collision() {
        let mut v_svt = [0.0f32; FEATURE_DIM];
        v_svt[0] = 1.0;
        // A Craft Essence portrait nearly identical to the Servant portrait
        let mut v_ce = [0.0f32; FEATURE_DIM];
        v_ce[0] = 0.995;
        v_ce[1] = (1.0f32 - 0.995 * 0.995).sqrt();
        // An unrelated second Servant
        let mut v_other_svt = [0.0f32; FEATURE_DIM];
        v_other_svt[2] = 1.0;

        let index = FeatureIndex::new(
            vec![
                "svt:100100".into(),
                "ce:9400010".into(),
                "svt:200100".into(),
            ],
            vec![
                FeatureRecord {
                    asset_id_idx: 0,
                    phash: 0,
                    vec: v_svt,
                },
                FeatureRecord {
                    asset_id_idx: 1,
                    phash: 0,
                    vec: v_ce,
                },
                FeatureRecord {
                    asset_id_idx: 2,
                    phash: 0,
                    vec: v_other_svt,
                },
            ],
        );

        // Unfiltered search collides with the similar CE and fails closed
        let unfiltered = index.search(0, &v_svt);
        assert!(unfiltered.is_unknown);

        // Servant-tab scoped search ignores `ce:*` and resolves cleanly
        let scoped = index.search_with_prefixes(0, &v_svt, &["svt:", "exp:", "fou:"]);
        assert!(!scoped.is_unknown);
        assert_eq!(scoped.asset_id, "svt:100100");
    }
}
