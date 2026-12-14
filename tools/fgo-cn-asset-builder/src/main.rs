//! CLI entrypoint for `fgo-cn-asset-builder`.

use anyhow::{Context, Result};
use clap::Parser;
use fgo_cn_asset_builder::{
    apply_clairvoyance_ex, build_ephpack, normalize_cn_command_codes, normalize_cn_equips,
    normalize_cn_materials, normalize_cn_servants, AtlasCommandCode, AtlasEquip, AtlasJpEvent,
    AtlasServant, FGO_CN_GAME_ID,
};
use std::collections::BTreeMap;
use std::path::PathBuf;

const ATLAS_CN_SERVANTS_URL: &str = "https://api.atlasacademy.io/export/CN/nice_servant.json";
const ATLAS_CN_BASIC_SVT_URL: &str = "https://api.atlasacademy.io/export/CN/basic_svt.json";
const ATLAS_CN_EQUIPS_URL: &str = "https://api.atlasacademy.io/export/CN/basic_equip.json";
const ATLAS_CN_COMMAND_CODES_URL: &str =
    "https://api.atlasacademy.io/export/CN/basic_command_code.json";

#[derive(Debug, Parser)]
#[command(
    name = "fgo-cn-asset-builder",
    about = "Build FGO CN .ephpack catalog, Clairvoyance EX table, and visual features"
)]
struct Cli {
    /// Output `.ephpack` path.
    #[arg(long, default_value = "dist/fgo-cn-latest.ephpack")]
    output: PathBuf,

    /// Optional local CN servants JSON file (skips remote download when provided).
    #[arg(long)]
    cn_servants_json: Option<PathBuf>,

    /// Optional local CN equips JSON file.
    #[arg(long)]
    cn_equips_json: Option<PathBuf>,

    /// Optional local CN `basic_svt.json` file (for EXP 种火 & Fou 芙芙 cards).
    #[arg(long)]
    cn_basic_svt_json: Option<PathBuf>,

    /// Optional local CN `basic_command_code.json` file (for Command Codes 指令纹章).
    #[arg(long)]
    cn_command_codes_json: Option<PathBuf>,

    /// Optional local JP events JSON file for Clairvoyance EX matching.
    #[arg(long)]
    jp_events_json: Option<PathBuf>,

    /// Optional directory containing (or caching) card icon PNGs (`svt_<id>.png` / `ce_<id>.png`).
    #[arg(long)]
    icons_dir: Option<PathBuf>,

    /// Download real Atlas Academy CN face portrait PNGs into `--icons-dir` (or temp cache)
    /// to build real 64-bit dHash + 128-d visual embeddings in `features.bin`.
    #[arg(long, default_value_t = false)]
    fetch_icons: bool,

    /// Maximum concurrent HTTP icon downloads when `--fetch-icons` is enabled.
    #[arg(long, default_value_t = 24)]
    icon_concurrency: usize,

    /// Optional HTTP / SOCKS5 proxy URL (e.g. `socks5h://127.0.0.1:1080`).
    #[arg(long)]
    proxy: Option<String>,

    /// Pack version label (defaults to `fgo-cn-YYYYMMDD`).
    #[arg(long)]
    version: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let cli = Cli::parse();
    let pack_version = cli
        .version
        .unwrap_or_else(|| format!("fgo-cn-{}", chrono::Utc::now().format("%Y%m%d")));

    let mut client_builder = reqwest::Client::builder()
        .user_agent("ephemeris-fgo-cn-asset-builder/1.0")
        .timeout(std::time::Duration::from_secs(90));
    if let Some(proxy_url) = &cli.proxy {
        client_builder = client_builder.proxy(reqwest::Proxy::all(proxy_url)?);
    }
    let http = client_builder.build()?;

    let servants: Vec<AtlasServant> = match &cli.cn_servants_json {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None => {
            tracing::info!(
                url = ATLAS_CN_SERVANTS_URL,
                "fetching Atlas Academy CN servants"
            );
            http.get(ATLAS_CN_SERVANTS_URL)
                .send()
                .await
                .context("fetching Atlas Academy CN servants")?
                .error_for_status()?
                .json()
                .await?
        }
    };

    let equips: Vec<AtlasEquip> = match &cli.cn_equips_json {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None => {
            tracing::info!(
                url = ATLAS_CN_EQUIPS_URL,
                "fetching Atlas Academy CN equips"
            );
            http.get(ATLAS_CN_EQUIPS_URL)
                .send()
                .await
                .context("fetching Atlas Academy CN equips")?
                .error_for_status()?
                .json()
                .await?
        }
    };

    let basic_svts: Vec<AtlasServant> = match &cli.cn_basic_svt_json {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None if cli.cn_servants_json.is_some() => Vec::new(),
        None => {
            tracing::info!(
                url = ATLAS_CN_BASIC_SVT_URL,
                "fetching Atlas Academy CN basic_svt (EXP & Fou)"
            );
            http.get(ATLAS_CN_BASIC_SVT_URL)
                .send()
                .await
                .context("fetching Atlas Academy CN basic_svt")?
                .error_for_status()?
                .json()
                .await?
        }
    };

    let command_codes: Vec<AtlasCommandCode> = match &cli.cn_command_codes_json {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None if cli.cn_servants_json.is_some() => Vec::new(),
        None => {
            tracing::info!(
                url = ATLAS_CN_COMMAND_CODES_URL,
                "fetching Atlas Academy CN command codes"
            );
            http.get(ATLAS_CN_COMMAND_CODES_URL)
                .send()
                .await
                .context("fetching Atlas Academy CN command codes")?
                .error_for_status()?
                .json()
                .await?
        }
    };

    let jp_events: Vec<AtlasJpEvent> = match &cli.jp_events_json {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None => Vec::new(),
    };

    let mut catalog = normalize_cn_servants(&servants, &pack_version);
    catalog.extend(normalize_cn_materials(&basic_svts, &pack_version));
    catalog.extend(normalize_cn_equips(&equips, &pack_version));
    catalog.extend(normalize_cn_command_codes(&command_codes, &pack_version));

    let now_secs = chrono::Utc::now().timestamp();
    let annotated = apply_clairvoyance_ex(&mut catalog, &jp_events, now_secs);

    let effective_icons_dir = if cli.fetch_icons {
        let dir = cli
            .icons_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("ephemeris-fgo-cn-icons"));
        std::fs::create_dir_all(&dir)?;
        let fetched = download_face_icons(&http, &catalog, &dir, cli.icon_concurrency.max(1)).await;
        tracing::info!(
            dir = %dir.display(),
            fetched_or_cached = fetched,
            total_catalog = catalog.len(),
            "prepared real Atlas Academy card face PNGs"
        );
        Some(dir)
    } else {
        cli.icons_dir.clone()
    };

    let manifest = build_ephpack(
        &cli.output,
        FGO_CN_GAME_ID,
        &pack_version,
        &catalog,
        effective_icons_dir.as_deref(),
        &BTreeMap::new(),
    )?;

    tracing::info!(
        output = %cli.output.display(),
        catalog_count = manifest.catalog_count,
        feature_count = manifest.feature_count,
        clairvoyance_ces = annotated,
        "built FGO CN .ephpack successfully"
    );

    Ok(())
}

async fn download_face_icons(
    http: &reqwest::Client,
    catalog: &[ephemeris_plugin_sdk::CatalogEntry],
    icons_dir: &std::path::Path,
    concurrency: usize,
) -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let sem = Arc::new(tokio::sync::Semaphore::new(concurrency));
    let ok_count = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();

    let mut download_jobs: Vec<(std::path::PathBuf, String)> = Vec::new();
    for entry in catalog {
        let sanitized = entry.asset_id.replace(':', "_");
        if let Some(arr) = entry.meta_json.get("face_urls").and_then(|v| v.as_array()) {
            if !arr.is_empty() {
                for item in arr {
                    let tag = item["tag"].as_str().unwrap_or("base");
                    if let Some(url) = item["url"].as_str().filter(|s| !s.is_empty()) {
                        download_jobs.push((
                            icons_dir.join(format!("{sanitized}_{tag}.png")),
                            url.to_owned(),
                        ));
                    }
                }
                continue;
            }
        }
        if let Some(url) = entry
            .meta_json
            .get("face_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            download_jobs.push((icons_dir.join(format!("{sanitized}.png")), url.to_owned()));
        }
    }

    for (dest, url) in download_jobs {
        if dest.is_file() {
            ok_count.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let permit = sem.clone().acquire_owned().await;
        let Ok(permit) = permit else {
            break;
        };
        let http = http.clone();
        let ok_count = ok_count.clone();
        handles.push(tokio::spawn(async move {
            let _permit = permit;
            for attempt in 0..3u32 {
                if attempt > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(250 * u64::from(attempt)))
                        .await;
                }
                if let Ok(resp) = http.get(&url).send().await {
                    if resp.status().is_success() {
                        if let Ok(bytes) = resp.bytes().await {
                            if bytes.len() > 64 && std::fs::write(&dest, &bytes).is_ok() {
                                ok_count.fetch_add(1, Ordering::Relaxed);
                                break;
                            }
                        }
                    }
                }
            }
        }));
    }

    for h in handles {
        let _ = h.await;
    }

    ok_count.load(Ordering::Relaxed)
}
