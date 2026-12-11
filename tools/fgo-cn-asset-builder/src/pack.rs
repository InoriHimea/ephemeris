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
            for (rgba, w, h) in icons {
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
    for (k, v) in raw_files {
        if let Some(rest) = k.strip_prefix("templates/") {
            templates.insert(rest.to_owned(), v);
        }
    }

    Ok(UnpackedEphpack {
        manifest,
        catalog,
        feature_index,
        templates,
    })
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

fn sha256_u64(data: &[u8]) -> u64 {
    let digest = Sha256::digest(data);
    u64::from_le_bytes(digest[..8].try_into().unwrap())
}
