//! Live hardware capture, `.ephpack` feature-pack loader, vision grid inspection with
//! debug overlay rendering, and background Dry-Run / inventory-scan session runner.

use anyhow::{Context, Result};
use core_hal::{
    decode_png_to_rgba, encode_rgba_to_png, open_live_driver, RgbaFrame, ViewportCalibrator,
    ViewportLayout,
};
use core_ipc::{
    DeviceCaptureParams, DeviceCaptureResult, InspectedCellSummary, VisionInspectParams,
    VisionInspectResult,
};
use core_vision::{
    compute_center_dhash64, decode_features_bin, extract_center_embedding_128, inspect_card_rois,
    FeatureIndex, GridSegmenter, CARD_NORM_HEIGHT, CARD_NORM_WIDTH, FGO_GRID_VIEWPORT,
};
use ephemeris_plugin_sdk::{CatalogEntry, LogicalRect, UNKNOWN_ASSET_ID};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Verified in-memory `.ephpack` loaded by `ephemerisd` for live visual matching.
#[derive(Debug, Clone)]
pub struct LoadedFeaturePack {
    pub pack_version: String,
    pub path: PathBuf,
    pub catalog: HashMap<String, CatalogEntry>,
    pub feature_index: FeatureIndex,
}

impl LoadedFeaturePack {
    /// Loads and SHA-256-verifies an `.ephpack` (`zstd` compressed tar) from disk.
    pub fn load(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let decoder = zstd::Decoder::new(file)?;
        let mut archive = tar::Archive::new(decoder);

        let mut raw_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for entry in archive.entries()? {
            let mut entry = entry?;
            let rel = entry.path()?.to_string_lossy().replace('\\', "/");
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf)?;
            raw_files.insert(rel, buf);
        }

        let manifest_bytes = raw_files
            .get("pack_manifest.json")
            .context("missing pack_manifest.json")?;
        let manifest: serde_json::Value = serde_json::from_slice(manifest_bytes)?;
        let pack_version = manifest["pack_version"]
            .as_str()
            .unwrap_or("unknown")
            .to_owned();

        if let Some(sha_map) = manifest["sha256_files"].as_object() {
            for (name, expected_val) in sha_map {
                let Some(expected) = expected_val.as_str() else {
                    continue;
                };
                let bytes = raw_files
                    .get(name)
                    .with_context(|| format!("missing file {name} declared in manifest"))?;
                let actual = sha256_hex(bytes);
                if actual != expected {
                    anyhow::bail!("SHA-256 mismatch for {name}: expected {expected}, got {actual}");
                }
            }
        }

        let catalog_vec: Vec<CatalogEntry> = serde_json::from_slice(
            raw_files
                .get("catalog.json")
                .context("missing catalog.json")?,
        )?;
        let records = decode_features_bin(
            raw_files
                .get("features.bin")
                .context("missing features.bin")?,
        )?;
        let asset_ids: Vec<String> = catalog_vec.iter().map(|c| c.asset_id.clone()).collect();
        let feature_index = FeatureIndex::new(asset_ids, records);
        let catalog = catalog_vec
            .into_iter()
            .map(|c| (c.asset_id.clone(), c))
            .collect();

        Ok(Self {
            pack_version,
            path: path.to_path_buf(),
            catalog,
            feature_index,
        })
    }
}

/// Searches standard local locations for a prebuilt `fgo-cn-latest.ephpack`.
pub fn auto_discover_default_ephpack() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("EPHEMERIS_PACK_PATH") {
        let cand = PathBuf::from(p.trim());
        if cand.is_file() {
            return Some(cand);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in ["assets/fgo-cn-latest.ephpack", "fgo-cn-latest.ephpack"] {
                let cand = dir.join(rel);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
    }
    for rel in [
        "assets/fgo-cn-latest.ephpack",
        "dist/fgo-cn-latest.ephpack",
        "fgo-cn-latest.ephpack",
    ] {
        let cand = PathBuf::from(rel);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn layout_label(layout: ViewportLayout) -> &'static str {
    match layout {
        ViewportLayout::Native16By9 => "16:9",
        ViewportLayout::UltrawidePillarboxed => "ultrawide_pillarboxed",
        ViewportLayout::TallLetterboxed => "tall_letterboxed",
    }
}

/// Captures a single live frame from `device_uri` and writes it to `output_path` as PNG.
pub async fn capture_device_to_png(params: &DeviceCaptureParams) -> Result<DeviceCaptureResult> {
    let opened = open_live_driver(&params.device_uri).await?;
    let t0 = Instant::now();
    let frame = opened.driver.capture_rgba_frame().await?;
    let capture_ms = t0.elapsed().as_millis() as u64;

    let cal = ViewportCalibrator::calibrate_frame(&frame)?;
    let out_frame = if params.normalize_1080p {
        ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?
    } else {
        frame
    };

    let out_path = PathBuf::from(&params.output_path);
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    encode_rgba_to_png(&out_frame, &out_path)?;

    Ok(DeviceCaptureResult {
        device_uri: params.device_uri.clone(),
        transport: opened.transport,
        width: out_frame.width,
        height: out_frame.height,
        layout: layout_label(cal.layout).to_owned(),
        capture_ms,
        output_path: out_path.to_string_lossy().into_owned(),
    })
}

/// Runs `core-vision` grid segmentation, corner ROI checks, optional `.ephpack` two-stage
/// Fail-Closed retrieval, and optional debug overlay PNG export against either a live device
/// frame or an existing screenshot PNG file.
pub async fn inspect_frame_or_device(params: &VisionInspectParams) -> Result<VisionInspectResult> {
    let (source, transport, frame, capture_ms) = match (&params.image_path, &params.device_uri) {
        (Some(img_path), _) => {
            let t0 = Instant::now();
            let frame = decode_png_to_rgba(Path::new(img_path), 0)?;
            (
                img_path.clone(),
                "local_png".to_owned(),
                frame,
                t0.elapsed().as_millis() as u64,
            )
        }
        (None, Some(uri)) => {
            let opened = open_live_driver(uri).await?;
            let t0 = Instant::now();
            let frame = opened.driver.capture_rgba_frame().await?;
            let ms = t0.elapsed().as_millis() as u64;
            (uri.clone(), opened.transport, frame, ms)
        }
        (None, None) => {
            anyhow::bail!("vision.inspect requires either device_uri or image_path");
        }
    };

    let loaded_pack = match &params.pack_path {
        Some(p) => Some(LoadedFeaturePack::load(Path::new(p))?),
        None => auto_discover_default_ephpack()
            .as_deref()
            .and_then(|p| LoadedFeaturePack::load(p).ok()),
    };

    let t_vis = Instant::now();
    let cal = ViewportCalibrator::calibrate_frame(&frame)?;
    let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
    let segmented =
        GridSegmenter::segment_frame(&norm.data, norm.width, norm.height, FGO_GRID_VIEWPORT)?;

    let mut cells = Vec::with_capacity(segmented.cells.len());
    let mut matched_count = 0usize;
    let mut unknown_count = 0usize;
    let mut locked_count = 0usize;

    let mut overlay = params.overlay_output_path.as_ref().map(|_| norm.clone());
    if let Some(ref mut ov) = overlay {
        draw_rect(ov, FGO_GRID_VIEWPORT, [0, 220, 255, 255], 3);
    }

    for cell in &segmented.cells {
        let roi = inspect_card_rois(&cell.normalized_128x140)?;
        let edge_lock_detected = detect_left_edge_padlock(&norm, cell.bounds);
        let (asset_id, display_name, confidence, margin, is_unknown, force_locked) =
            if let Some(ref pack) = loaded_pack {
                let phash = compute_center_dhash64(
                    &cell.normalized_128x140,
                    CARD_NORM_WIDTH,
                    CARD_NORM_HEIGHT,
                )?;
                let emb = extract_center_embedding_128(
                    &cell.normalized_128x140,
                    CARD_NORM_WIDTH,
                    CARD_NORM_HEIGHT,
                )?;
                let decision = pack.feature_index.search(phash, &emb);
                let name = if decision.is_unknown {
                    None
                } else {
                    pack.catalog
                        .get(&decision.asset_id)
                        .map(|c| c.display_name.clone())
                };
                (
                    decision.asset_id,
                    name,
                    decision.top1_similarity,
                    decision.margin,
                    decision.is_unknown,
                    decision.force_locked,
                )
            } else {
                (UNKNOWN_ASSET_ID.to_owned(), None, 0.0, 0.0, true, true)
            };

        let is_locked = roi.is_locked || edge_lock_detected || force_locked;
        if is_unknown {
            unknown_count += 1;
        } else {
            matched_count += 1;
        }
        if is_locked {
            locked_count += 1;
        }

        if let Some(ref mut ov) = overlay {
            let color = if is_unknown {
                [240, 60, 60, 255] // red: fail-closed __unknown__
            } else if is_locked {
                [245, 200, 40, 255] // yellow: locked/protected
            } else {
                [0, 220, 90, 255] // green: recognized & unlocked
            };
            draw_rect(ov, cell.bounds, color, 3);
        }

        cells.push(InspectedCellSummary {
            cell_index: cell.cell_index,
            row: cell.row,
            col: cell.col,
            asset_id,
            display_name,
            confidence,
            margin,
            is_unknown,
            is_locked,
            is_mlb: roi.is_mlb,
            is_selected: roi.is_selected,
            is_dimmed: roi.is_dimmed,
            gold_star_detected: roi.is_mlb,
        });
    }

    let vision_ms = t_vis.elapsed().as_millis() as u64;

    let overlay_saved = if let (Some(out_str), Some(ov)) = (&params.overlay_output_path, overlay) {
        let p = PathBuf::from(out_str);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        encode_rgba_to_png(&ov, &p)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    Ok(VisionInspectResult {
        source,
        transport,
        width: frame.width,
        height: frame.height,
        layout: layout_label(cal.layout).to_owned(),
        capture_ms,
        vision_ms,
        cols: segmented.layout.cols,
        rows: segmented.layout.rows,
        dropped_partial_rows: segmented.layout.dropped_partial_rows,
        pack_loaded: loaded_pack.map(|p| format!("{} ({})", p.pack_version, p.path.display())),
        matched_count,
        unknown_count,
        locked_count,
        overlay_output_path: overlay_saved,
        cells,
    })
}

/// Detects the crisp white padlock (`🔒`) sitting along the mid-left edge of a real FGO CN card
/// (`x ∈ [card.x - 9%..card.x + 7%]`, `y ∈ [card.y + 35%..card.y + 56%]`).
fn detect_left_edge_padlock(frame: &RgbaFrame, card: LogicalRect) -> bool {
    let x0 = (card.x - card.width * 0.09).max(0.0).round() as u32;
    let x1 = ((card.x + card.width * 0.07).round() as u32).min(frame.width);
    let y0 = (card.y + card.height * 0.35).max(0.0).round() as u32;
    let y1 = ((card.y + card.height * 0.56).round() as u32).min(frame.height);
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut bright_white = 0u32;
    let mut total = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            if let Some(px) = frame.pixel(x, y) {
                if px[0] > 210 && px[1] > 210 && px[2] > 210 {
                    bright_white += 1;
                }
                total += 1;
            }
        }
    }
    total > 0 && (bright_white as f32 / total as f32) >= 0.055
}

/// Draws an axis-aligned rectangle outline onto an RGBA frame for visual debugging.
pub fn draw_rect(frame: &mut RgbaFrame, rect: LogicalRect, color: [u8; 4], thickness: u32) {
    let x0 = (rect.x.max(0.0).round() as u32).min(frame.width.saturating_sub(1));
    let y0 = (rect.y.max(0.0).round() as u32).min(frame.height.saturating_sub(1));
    let x1 = ((rect.x + rect.width).max(0.0).round() as u32).min(frame.width);
    let y1 = ((rect.y + rect.height).max(0.0).round() as u32).min(frame.height);
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let mut set_px = |x: u32, y: u32| {
        if x < frame.width && y < frame.height {
            let idx = ((y * frame.width + x) * 4) as usize;
            frame.data[idx..idx + 4].copy_from_slice(&color);
        }
    };

    for t in 0..thickness {
        let top_y = (y0 + t).min(y1 - 1);
        let bot_y = y1.saturating_sub(1 + t).max(y0);
        for x in x0..x1 {
            set_px(x, top_y);
            set_px(x, bot_y);
        }
        let left_x = (x0 + t).min(x1 - 1);
        let right_x = x1.saturating_sub(1 + t).max(x0);
        for y in y0..y1 {
            set_px(left_x, y);
            set_px(right_x, y);
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn inspects_local_png_and_renders_debug_overlay() {
        let tmp = std::env::temp_dir().join(format!("ephemeris-live-vis-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let src_png = tmp.join("sample_1080p.png");
        let ov_png = tmp.join("overlay.png");
        let mut frame = RgbaFrame::solid(1920, 1080, [18, 22, 34, 255], 0);
        // Draw crisp card-like borders in 7 columns inside FGO_GRID_VIEWPORT
        let cell_w = FGO_GRID_VIEWPORT.width / 7.0;
        let cell_h = cell_w * (140.0 / 128.0);
        for r in 0..3 {
            for c in 0..7 {
                let rect = LogicalRect::new(
                    FGO_GRID_VIEWPORT.x + c as f32 * cell_w + 4.0,
                    FGO_GRID_VIEWPORT.y + r as f32 * cell_h + 4.0,
                    cell_w - 8.0,
                    cell_h - 8.0,
                );
                draw_rect(&mut frame, rect, [220, 200, 110, 255], 3);
            }
        }
        encode_rgba_to_png(&frame, &src_png).unwrap();

        let res = inspect_frame_or_device(&VisionInspectParams {
            device_uri: None,
            image_path: Some(src_png.to_string_lossy().into_owned()),
            pack_path: None,
            overlay_output_path: Some(ov_png.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

        assert_eq!(res.width, 1920);
        assert_eq!(res.height, 1080);
        assert!(res.cols >= 5 && res.cols <= 8);
        assert!(!res.cells.is_empty());
        assert!(ov_png.is_file());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
