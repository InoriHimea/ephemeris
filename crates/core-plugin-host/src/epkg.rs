//! Deterministic `.epkg` ZIP packaging, unpacking, `manifest.toml` parsing,
//! and Ed25519 digital signature verification with Developer Mode toggle (`T3-09`).

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use ephemeris_plugin_sdk::PluginManifest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const SIGNATURE_ENTRY: &str = "signature.ed25519";
pub const MANIFEST_ENTRY: &str = "manifest.toml";
pub const CONFIG_SCHEMA_ENTRY: &str = "config.schema.json";

#[derive(Debug, Error)]
pub enum PluginHostError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("manifest parse error: {0}")]
    ManifestParse(String),
    #[error("config schema parse error: {0}")]
    SchemaParse(String),
    #[error("unsigned plugin rejected (enable developer mode to allow unsigned .epkg)")]
    UnsignedPluginRejected,
    #[error("invalid Ed25519 signature: {0}")]
    InvalidSignature(String),
    #[error("missing required entry in .epkg: {0}")]
    MissingEntry(String),
    #[error("wasmtime sandbox error: {0}")]
    WasmError(String),
    #[error("pipeline execution error: {0}")]
    PipelineError(String),
}

/// Trust policy governing `.epkg` loading (`ipc-and-plugin-abi.md` §3.3).
#[derive(Debug, Clone)]
pub struct PluginTrustPolicy {
    pub trusted_public_keys: Vec<VerifyingKey>,
    /// When `true`, allows loading unsigned `.epkg` packages and flags `is_unsigned_dev = true`.
    pub dev_mode: bool,
}

impl PluginTrustPolicy {
    pub fn strict(trusted_public_keys: Vec<VerifyingKey>) -> Self {
        Self {
            trusted_public_keys,
            dev_mode: false,
        }
    }

    pub fn developer_mode(trusted_public_keys: Vec<VerifyingKey>) -> Self {
        Self {
            trusted_public_keys,
            dev_mode: true,
        }
    }
}

/// Declarative UI navigation pipeline JSON loaded from `pipelines/*.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PipelineDefinition {
    pub pipeline_id: String,
    pub steps: Vec<PipelineNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PipelineNode {
    WaitTemplate {
        template_id: String,
        timeout_ms: u64,
    },
    TapAnchor {
        x: f32,
        y: f32,
    },
    SleepMs {
        ms: u64,
    },
}

/// Unpacked, verified `.epkg` plugin package.
#[derive(Debug, Clone)]
pub struct LoadedEpkg {
    pub manifest: PluginManifest,
    pub config_schema: serde_json::Value,
    pub wasm_bytes: Vec<u8>,
    pub pipelines: BTreeMap<String, PipelineDefinition>,
    pub assets: BTreeMap<String, Vec<u8>>,
    pub is_unsigned_dev: bool,
    pub content_digest_hex: String,
}

/// Computes the deterministic SHA-256 manifest digest over sorted archive file paths
/// (excluding `signature.ed25519` itself) per `ipc-and-plugin-abi.md` §3.
pub fn compute_epkg_digest(files: &BTreeMap<String, Vec<u8>>) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for (path, bytes) in files {
        if path == SIGNATURE_ENTRY {
            continue;
        }
        let file_hash = Sha256::digest(bytes);
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(file_hash);
        hasher.update(b"\n");
    }
    hasher.finalize().into()
}

/// Deterministically packs an `.epkg` ZIP archive with sorted entries, fixed timestamp,
/// and optional Ed25519 signature over the sorted SHA-256 content manifest.
pub fn pack_epkg_bytes(
    files: &BTreeMap<String, Vec<u8>>,
    signing_key: Option<&SigningKey>,
) -> Result<Vec<u8>, PluginHostError> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());

        for (path, data) in files {
            if path == SIGNATURE_ENTRY {
                continue;
            }
            zip.start_file(path, opts)?;
            zip.write_all(data)?;
        }

        if let Some(key) = signing_key {
            let digest = compute_epkg_digest(files);
            let sig: Signature = key.sign(&digest);
            zip.start_file(SIGNATURE_ENTRY, opts)?;
            zip.write_all(&sig.to_bytes())?;
        }
        zip.finish()?;
    }
    Ok(buf.into_inner())
}

/// Writes a deterministic `.epkg` archive to disk.
pub fn write_epkg_file(
    output: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    signing_key: Option<&SigningKey>,
) -> Result<(), PluginHostError> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = pack_epkg_bytes(files, signing_key)?;
    std::fs::write(output, bytes)?;
    Ok(())
}

/// Loads, parses, and Ed25519-verifies an `.epkg` archive from bytes.
pub fn load_epkg_bytes(
    bytes: &[u8],
    policy: &PluginTrustPolicy,
) -> Result<LoadedEpkg, PluginHostError> {
    let reader = Cursor::new(bytes);
    let mut archive = ZipArchive::new(reader)?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        files.insert(name, data);
    }

    let digest = compute_epkg_digest(&files);
    let content_digest_hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();

    let is_unsigned_dev = match files.get(SIGNATURE_ENTRY) {
        Some(sig_bytes) => {
            if sig_bytes.len() != 64 {
                return Err(PluginHostError::InvalidSignature(format!(
                    "expected 64-byte Ed25519 signature, got {}",
                    sig_bytes.len()
                )));
            }
            let sig_arr: [u8; 64] = sig_bytes.as_slice().try_into().unwrap();
            let sig = Signature::from_bytes(&sig_arr);
            let verified = policy
                .trusted_public_keys
                .iter()
                .any(|vk| vk.verify(&digest, &sig).is_ok());
            if !verified {
                return Err(PluginHostError::InvalidSignature(
                    "signature did not match any trusted root public key".into(),
                ));
            }
            false
        }
        None => {
            if policy.dev_mode {
                true
            } else {
                return Err(PluginHostError::UnsignedPluginRejected);
            }
        }
    };

    let manifest_raw = files
        .get(MANIFEST_ENTRY)
        .ok_or_else(|| PluginHostError::MissingEntry(MANIFEST_ENTRY.into()))?;
    let manifest_str = std::str::from_utf8(manifest_raw)
        .map_err(|e| PluginHostError::ManifestParse(e.to_string()))?;
    let manifest: PluginManifest =
        toml::from_str(manifest_str).map_err(|e| PluginHostError::ManifestParse(e.to_string()))?;

    let config_schema = match files.get(CONFIG_SCHEMA_ENTRY) {
        Some(raw) => {
            serde_json::from_slice(raw).map_err(|e| PluginHostError::SchemaParse(e.to_string()))?
        }
        None => serde_json::json!({ "type": "object", "properties": {} }),
    };

    let wasm_bytes = files
        .get(&manifest.runtime.entry_wasm)
        .ok_or_else(|| PluginHostError::MissingEntry(manifest.runtime.entry_wasm.clone()))?
        .clone();

    let mut pipelines = BTreeMap::new();
    let mut assets = BTreeMap::new();
    for (k, v) in files {
        if k.starts_with("pipelines/") && k.ends_with(".json") {
            let def: PipelineDefinition = serde_json::from_slice(&v)
                .map_err(|e| PluginHostError::PipelineError(format!("{k}: {e}")))?;
            pipelines.insert(def.pipeline_id.clone(), def);
        } else if let Some(rest) = k.strip_prefix("assets/") {
            assets.insert(rest.to_owned(), v);
        }
    }

    Ok(LoadedEpkg {
        manifest,
        config_schema,
        wasm_bytes,
        pipelines,
        assets,
        is_unsigned_dev,
        content_digest_hex,
    })
}

pub fn load_epkg_file(
    path: &Path,
    policy: &PluginTrustPolicy,
) -> Result<LoadedEpkg, PluginHostError> {
    let bytes = std::fs::read(path)?;
    load_epkg_bytes(&bytes, policy)
}
