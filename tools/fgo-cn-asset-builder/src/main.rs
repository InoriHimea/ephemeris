//! CLI entrypoint for `fgo-cn-asset-builder`.

use anyhow::{Context, Result};
use clap::Parser;
use fgo_cn_asset_builder::{
    apply_clairvoyance_ex, build_ephpack, normalize_cn_equips, normalize_cn_servants, AtlasEquip,
    AtlasJpEvent, AtlasServant, FGO_CN_GAME_ID,
};
use std::collections::BTreeMap;
use std::path::PathBuf;

const ATLAS_CN_SERVANTS_URL: &str =
    "https://api.atlasacademy.io/export/CN/basic_servant_lang_zh.json";
const ATLAS_CN_EQUIPS_URL: &str = "https://api.atlasacademy.io/export/CN/basic_equip_lang_zh.json";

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

    /// Optional local JP events JSON file for Clairvoyance EX matching.
    #[arg(long)]
    jp_events_json: Option<PathBuf>,

    /// Optional directory containing card icon PNGs (`svt_<id>.png` / `ce_<id>.png`).
    #[arg(long)]
    icons_dir: Option<PathBuf>,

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
        .user_agent("ephemeris-fgo-cn-asset-builder/0.1")
        .timeout(std::time::Duration::from_secs(60));
    if let Some(proxy_url) = &cli.proxy {
        client_builder = client_builder.proxy(reqwest::Proxy::all(proxy_url)?);
    }
    let http = client_builder.build()?;

    let servants: Vec<AtlasServant> = match &cli.cn_servants_json {
        Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
        None => {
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
            http.get(ATLAS_CN_EQUIPS_URL)
                .send()
                .await
                .context("fetching Atlas Academy CN equips")?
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
    catalog.extend(normalize_cn_equips(&equips, &pack_version));

    let now_secs = chrono::Utc::now().timestamp();
    let annotated = apply_clairvoyance_ex(&mut catalog, &jp_events, now_secs);

    let manifest = build_ephpack(
        &cli.output,
        FGO_CN_GAME_ID,
        &pack_version,
        &catalog,
        cli.icons_dir.as_deref(),
        &BTreeMap::new(),
    )?;

    tracing::info!(
        output = %cli.output.display(),
        catalog_count = manifest.catalog_count,
        clairvoyance_ces = annotated,
        "built FGO CN .ephpack successfully"
    );

    Ok(())
}
