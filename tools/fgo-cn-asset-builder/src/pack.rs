//! `.ephpack` builder & unpacker (`T2-03`, `vision-fgo-cn.md` §5.1).
//!
//! Produces a `zstd`-compressed `tar` containing:
//! - `pack_manifest.json` (version, timestamp, file SHA-256 table)
//! - `catalog.json` (full `CatalogEntry` list)
//! - `features.bin` (`EPHF01` binary index with 64-bit dHash + 128-d f16 embeddings)
//! - `templates/` (optional UI anchor templates)

use anyhow::{Context, Result};
use core_hal::decode_png_to_rgba;
use core_vision::{
    compute_center_dhash64, decode_features_bin, encode_features_bin, extract_center_embedding_128,
    FeatureIndex, FeatureRecord,
};
use ephemeris_plugin_sdk::CatalogEntry;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackManifest {
    pub schema_version: u32,
    pub game_id: String,
    pub pack_version: String,
    pub built_at_utc: String,
    pub atlas_cn_rev: String,
    pub atlas_jp_rev: String,
    pub catalog_count: usize,
    pub feature_count: usize,
    pub sha256_files: BTreeMap<String, String>,
}

/// Unpacked in-memory `.ephpack` bundle.
#[derive(Debug, Clone)]
pub struct UnpackedEphpack {
    pub manifest: PackManifest,
    pub catalog: Vec<CatalogEntry>,
    pub feature_index: FeatureIndex,
    pub templates: BTreeMap<String, Vec<u8>>,
    /// Compact `56x56` offline JPEG thumbnails keyed by sanitized asset filename (`svt_1101100.jpg`).
    pub thumbs: BTreeMap<String, Vec<u8>>,
}

/// Thumbnail side length in pixels (native `128x128` HD JPEG @ quality 88, matching FGO raw faces).
pub const THUMB_SIZE_PX: u32 = 128;

/// Mean in-game card backdrop colour seen through the transparent area of a Command Code icon.
///
/// Atlas Academy Command Code PNGs are `128x128` RGBA with roughly 25–58 % fully transparent
/// pixels whose RGB is ~black. In-game those pixels show the blue-grey card backdrop, so features
/// extracted from the raw RGB (alpha ignored) sit far from what a live card produces: medallion
/// style codes scored only 0.73–0.86 against their own live cards. Measured over 59 matched live
/// cells (rc.23 adb capture): mean `(83, 113, 138)`, `(98, 130, 158)` in the top row down to
/// `(73, 94, 119)` in the bottom row.
pub const COMMAND_CODE_BACKDROP_RGB: [u8; 3] = [83, 113, 138];

/// Composites straight-alpha RGBA pixels over `backdrop` in place and makes them fully opaque.
/// Fully opaque pixels are left untouched, so opaque art is a no-op.
pub fn flatten_alpha_over(rgba: &mut [u8], backdrop: [u8; 3]) {
    let mut base = 0usize;
    while base + 4 <= rgba.len() {
        let a = rgba[base + 3] as u32;
        if a != 255 {
            for (channel, bg) in rgba[base..base + 3].iter_mut().zip(backdrop) {
                let blended = (*channel as u32 * a + bg as u32 * (255 - a) + 127) / 255;
                *channel = blended as u8;
            }
            rgba[base + 3] = 255;
        }
        base += 4;
    }
}

/// Builds a `.ephpack` (`zstd` compressed tar) from normalized catalog entries, optional icon PNG
/// directory (`<asset_id_sanitized>.png` or `<numeric_id>.png`), and optional templates map.
pub fn build_ephpack(
    output_path: &Path,
    game_id: &str,
    pack_version: &str,
    catalog: &[CatalogEntry],
    icons_dir: Option<&Path>,
    templates: &BTreeMap<String, Vec<u8>>,
) -> Result<PackManifest> {
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut records = Vec::new();
    let mut thumbs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (idx, entry) in catalog.iter().enumerate() {
        let icons = icons_dir
            .map(|dir| load_all_icon_rgbas(dir, &entry.asset_id))
            .unwrap_or_default();
        if icons.is_empty() {
            // Deterministic synthetic placeholder vector when offline without icon PNGs
            let hash = sha256_u64(entry.asset_id.as_bytes());
            let mut v = [0.0f32; 128];
            v[idx % 128] = 1.0;
            records.push(FeatureRecord {
                asset_id_idx: idx as u32,
                phash: hash,
                vec: v,
            });
        } else {
            if let Some((first_rgba, fw, fh)) = icons.first() {
                if let Ok(jpg) = encode_rgba_thumbnail_jpeg(first_rgba, *fw, *fh, THUMB_SIZE_PX) {
                    let fname = format!("{}.jpg", entry.asset_id.replace(':', "_"));
                    thumbs.insert(fname, jpg);
                }
            }
            let is_command_code = entry.asset_id.starts_with("cc:");
            for (mut rgba, w, h) in icons {
                if is_command_code {
                    flatten_alpha_over(&mut rgba, COMMAND_CODE_BACKDROP_RGB);
                }
                let phash = compute_center_dhash64(&rgba, w, h)?;
                let vec = extract_center_embedding_128(&rgba, w, h)?;
                records.push(FeatureRecord {
                    asset_id_idx: idx as u32,
                    phash,
                    vec,
                });
            }
        }
    }

    let catalog_bytes = serde_json::to_vec_pretty(catalog)?;
    let features_bytes = encode_features_bin(&records);

    let mut sha256_files = BTreeMap::new();
    sha256_files.insert("catalog.json".into(), sha256_hex(&catalog_bytes));
    sha256_files.insert("features.bin".into(), sha256_hex(&features_bytes));
    for (name, bytes) in templates {
        sha256_files.insert(format!("templates/{name}"), sha256_hex(bytes));
    }
    for (name, bytes) in &thumbs {
        sha256_files.insert(format!("thumbs/{name}"), sha256_hex(bytes));
    }

    let manifest = PackManifest {
        schema_version: 1,
        game_id: game_id.to_owned(),
        pack_version: pack_version.to_owned(),
        built_at_utc: chrono::Utc::now().to_rfc3339(),
        atlas_cn_rev: "cn-live".into(),
        atlas_jp_rev: "jp-live".into(),
        catalog_count: catalog.len(),
        feature_count: records.len(),
        sha256_files,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;

    let out_file = File::create(output_path)?;
    let encoder = zstd::Encoder::new(out_file, 3)?;
    let mut tar_builder = tar::Builder::new(encoder);

    append_tar_bytes(&mut tar_builder, "pack_manifest.json", &manifest_bytes)?;
    append_tar_bytes(&mut tar_builder, "catalog.json", &catalog_bytes)?;
    append_tar_bytes(&mut tar_builder, "features.bin", &features_bytes)?;
    for (name, bytes) in templates {
        append_tar_bytes(&mut tar_builder, &format!("templates/{name}"), bytes)?;
    }
    for (name, bytes) in &thumbs {
        append_tar_bytes(&mut tar_builder, &format!("thumbs/{name}"), bytes)?;
    }

    let encoder = tar_builder.into_inner()?;
    encoder.finish()?;

    Ok(manifest)
}

/// Unpacks and SHA-256-verifies an `.ephpack` file back into memory.
pub fn unpack_ephpack(path: &Path) -> Result<UnpackedEphpack> {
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
    let manifest: PackManifest = serde_json::from_slice(manifest_bytes)?;

    // Verify SHA-256 of every listed payload file
    for (name, expected_sha) in &manifest.sha256_files {
        let bytes = raw_files
            .get(name)
            .with_context(|| format!("missing file {name} declared in pack_manifest.json"))?;
        let actual = sha256_hex(bytes);
        if &actual != expected_sha {
            anyhow::bail!("SHA-256 mismatch for {name}: expected {expected_sha}, got {actual}");
        }
    }

    let catalog: Vec<CatalogEntry> = serde_json::from_slice(
        raw_files
            .get("catalog.json")
            .context("missing catalog.json")?,
    )?;
    let records = decode_features_bin(
        raw_files
            .get("features.bin")
            .context("missing features.bin")?,
    )?;
    let asset_ids = catalog.iter().map(|c| c.asset_id.clone()).collect();
    let feature_index = FeatureIndex::new(asset_ids, records);

    let mut templates = BTreeMap::new();
    let mut thumbs = BTreeMap::new();
    for (k, v) in raw_files {
        if let Some(rest) = k.strip_prefix("templates/") {
            templates.insert(rest.to_owned(), v);
        } else if let Some(rest) = k.strip_prefix("thumbs/") {
            thumbs.insert(rest.to_owned(), v);
        }
    }

    Ok(UnpackedEphpack {
        manifest,
        catalog,
        feature_index,
        templates,
        thumbs,
    })
}

/// Downsamples an RGBA portrait icon to a `size x size` RGB image using box-area averaging
/// and encodes it as a compact baseline JPEG (quality 80).
fn encode_rgba_thumbnail_jpeg(rgba: &[u8], src_w: u32, src_h: u32, size: u32) -> Result<Vec<u8>> {
    if src_w == 0 || src_h == 0 || size == 0 {
        anyhow::bail!("empty image dimensions for thumbnail");
    }
    let mut rgb = vec![0u8; (size * size * 3) as usize];
    for dy in 0..size {
        let sy0 = (dy * src_h) / size;
        let sy1 = (((dy + 1) * src_h) / size).max(sy0 + 1).min(src_h);
        for dx in 0..size {
            let sx0 = (dx * src_w) / size;
            let sx1 = (((dx + 1) * src_w) / size).max(sx0 + 1).min(src_w);
            let mut r_sum = 0u32;
            let mut g_sum = 0u32;
            let mut b_sum = 0u32;
            let mut cnt = 0u32;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let idx = ((sy * src_w + sx) * 4) as usize;
                    if idx + 3 < rgba.len() {
                        let a = rgba[idx + 3] as u32;
                        // Composite against dark slate background (#1A2434) for transparent corners
                        r_sum += (rgba[idx] as u32 * a + 26 * (255 - a)) / 255;
                        g_sum += (rgba[idx + 1] as u32 * a + 36 * (255 - a)) / 255;
                        b_sum += (rgba[idx + 2] as u32 * a + 52 * (255 - a)) / 255;
                        cnt += 1;
                    }
                }
            }
            let didx = ((dy * size + dx) * 3) as usize;
            rgb[didx] = r_sum.checked_div(cnt).unwrap_or(0) as u8;
            rgb[didx + 1] = g_sum.checked_div(cnt).unwrap_or(0) as u8;
            rgb[didx + 2] = b_sum.checked_div(cnt).unwrap_or(0) as u8;
        }
    }
    let mut out = Vec::with_capacity(5120);
    let encoder = jpeg_encoder::Encoder::new(&mut out, 88);
    encoder.encode(&rgb, size as u16, size as u16, jpeg_encoder::ColorType::Rgb)?;
    Ok(out)
}

fn load_all_icon_rgbas(dir: &Path, asset_id: &str) -> Vec<(Vec<u8>, u32, u32)> {
    let sanitized = asset_id.replace(':', "_");
    let numeric = asset_id.split(':').nth(1).unwrap_or(asset_id);
    let prefix = format!("{sanitized}_");

    let mut matched_paths = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(&prefix) && name.ends_with(".png") {
                    matched_paths.push(p);
                }
            }
        }
    }
    matched_paths.sort();

    if matched_paths.is_empty() {
        for cand in [
            dir.join(format!("{sanitized}.png")),
            dir.join(format!("{numeric}.png")),
            dir.join(format!("f_{numeric}0.png")),
            dir.join(format!("c_{numeric}.png")),
        ] {
            if cand.is_file() {
                matched_paths.push(cand);
                break;
            }
        }
    }

    let mut out = Vec::with_capacity(matched_paths.len());
    for p in matched_paths {
        if let Ok(frame) = decode_png_to_rgba(&p, 0) {
            out.push((frame.data, frame.width, frame.height));
        }
    }
    out
}

fn append_tar_bytes<W: std::io::Write>(
    builder: &mut tar::Builder<W>,
    path: &str,
    data: &[u8],
) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(data.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder.append_data(&mut header, path, data)?;
    Ok(())
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatten_alpha_over_blends_transparent_pixels_and_keeps_opaque_ones() {
        let backdrop = [100u8, 120, 140];
        // opaque, fully transparent (black RGB like Atlas icons), half transparent
        let mut px = vec![
            10, 20, 30, 255, //
            0, 0, 0, 0, //
            200, 100, 0, 128,
        ];
        flatten_alpha_over(&mut px, backdrop);
        assert_eq!(&px[0..4], &[10, 20, 30, 255]);
        assert_eq!(&px[4..8], &[100, 120, 140, 255]);
        assert_eq!(px[11], 255);
        // 200*128 + 100*127 over 255 => ~150; 100*128 + 120*127 => ~110; 0*128 + 140*127 => ~70
        assert!((px[8] as i32 - 150).abs() <= 1, "r={}", px[8]);
        assert!((px[9] as i32 - 110).abs() <= 1, "g={}", px[9]);
        assert!((px[10] as i32 - 70).abs() <= 1, "b={}", px[10]);
    }
}

fn sha256_u64(data: &[u8]) -> u64 {
    let digest = Sha256::digest(data);
    u64::from_le_bytes(digest[..8].try_into().unwrap())
}
