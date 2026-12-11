//! Dual-channel `.ephpack` asset updater (`T2-04`):
//! 1. CDN / GitHub Releases channel with HTTP/SOCKS5 proxy + SHA-256 verification
//! 2. Local offline builder fallback (`fgo-cn-asset-builder`)

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Configuration for syncing a game's `.ephpack` feature pack.
#[derive(Debug, Clone)]
pub struct AssetUpdateRequest {
    pub game_id: String,
    pub mode: String, // "cdn" | "local_builder"
    pub download_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub proxy_url: Option<String>,
    pub target_dir: PathBuf,
}

/// Verifies a file's SHA-256 hex digest matches `expected_hex` (case-insensitive).
pub fn verify_file_sha256(path: &Path, expected_hex: &str) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected_hex.trim()) {
        anyhow::bail!(
            "SHA-256 verification failed for {}: expected {}, got {}",
            path.display(),
            expected_hex.trim(),
            actual
        );
    }
    Ok(actual)
}

/// Downloads an `.ephpack` via HTTP / SOCKS5 proxy and verifies its SHA-256 checksum.
pub async fn download_and_verify_pack(req: &AssetUpdateRequest) -> Result<PathBuf> {
    let url = req
        .download_url
        .as_deref()
        .context("download_url is required for CDN update mode")?;
    std::fs::create_dir_all(&req.target_dir)?;

    let mut builder = reqwest::Client::builder()
        .user_agent("ephemerisd/0.1")
        .timeout(std::time::Duration::from_secs(120));
    if let Some(proxy) = &req.proxy_url {
        builder = builder.proxy(reqwest::Proxy::all(proxy)?);
    }
    let client = builder.build()?;
    let bytes = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("downloading feature pack from {url}"))?
        .error_for_status()?
        .bytes()
        .await?;

    let tmp_path = req.target_dir.join(format!("{}.ephpack.part", req.game_id));
    let final_path = req
        .target_dir
        .join(format!("{}-latest.ephpack", req.game_id));
    std::fs::write(&tmp_path, &bytes)?;

    if let Some(expected) = &req.expected_sha256 {
        if let Err(err) = verify_file_sha256(&tmp_path, expected) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }
    }

    std::fs::rename(&tmp_path, &final_path)?;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_verification_accepts_valid_and_rejects_tampered_pack() {
        let path = std::env::temp_dir().join(format!("eph-sha-test-{}.bin", std::process::id()));
        std::fs::write(&path, b"ephemeris-pack-payload").unwrap();
        let valid: String = Sha256::digest(b"ephemeris-pack-payload")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        assert!(verify_file_sha256(&path, &valid).is_ok());
        assert!(verify_file_sha256(&path, "0000000000000000").is_err());
        let _ = std::fs::remove_file(&path);
    }
}
