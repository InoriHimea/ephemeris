//! Live hardware capture, `.ephpack` feature-pack loader, vision grid inspection with
//! debug overlay rendering, multi-page inertia-free inventory scanner, ledger gallery builder,
//! and JSON/CSV exporters.

use crate::ai_assistant::{
    configured_ai_recovery_budget, consult_error_recovery_advisor, AiRecoveryAction,
    AiRecoveryScope,
};
use crate::runtime_log::{log_debug, log_error, log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{
    decode_png_to_rgba, encode_rgba_to_png, open_live_driver, open_live_driver_for, AppDisplayHint,
    DeviceDriver, RgbaFrame, SwipeOptions, ViewportCalibrator, ViewportLayout,
};
use core_ipc::{
    DeviceCaptureParams, DeviceCaptureResult, DeviceScrollTopParams, DeviceScrollTopResult,
    DuplicateStatItemDto, InspectedCellSummary, InventoryExportParams, InventoryExportResult,
    InventoryScanParams, InventoryScanResult, InventoryScannedItem, LedgerDuplicateStatsParams,
    LedgerDuplicateStatsResult, LedgerGalleryItem, LedgerGalleryParams, LedgerGalleryResult,
    VisionInspectParams, VisionInspectResult,
};
use core_ledger::{
    now_epoch_ms, AccountProfile, ActionPolicy, DuplicateStatsConfig, LedgerStore, PolicyScope,
};
use core_vision::{
    check_card_frame_presence, compute_center_dhash64, compute_dynamic_scan_max_pages,
    crop_and_resize_rgba, decode_features_bin, detect_active_tab_capacity, detect_fgo_screen_state,
    estimate_scrollbar_thumb_y_at_x, estimate_scrollbar_thumb_y_in_range,
    extract_center_embedding_128, find_filter_kind_row_y, inspect_card_rois, is_empty_list_notice,
    viewport_diff_ratio, CellRowSignature, FeatureIndex, FgoUiScreenState, GridSegmenter,
    ScrollDeduplicator, CARD_NORM_HEIGHT, CARD_NORM_WIDTH, FGO_GRID_VIEWPORT,
    FGO_SECOND_ARCHIVE_VIEWPORT, SCROLL_END_HOLD_MS,
};
use ephemeris_plugin_sdk::{
    AssetRecord, CatalogEntry, LogicalPoint, LogicalRect, UNKNOWN_ASSET_ID,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::sync::watch;

/// Canonical FGO CN right-edge scrollbar track X coordinates on `1920x1080`.
const SCROLLBAR_TRACK_X_INVENTORY: f32 = 1857.0;
const SCROLLBAR_TRACK_X_SECOND_ARCHIVE: f32 = 1522.0;
/// Top resting Y coordinate of the FGO CN scrollbar thumb on `1920x1080` (`<= 295px` means at top).
const SCROLLBAR_TOP_Y: f32 = 252.0;
const SCROLLBAR_AT_TOP_MAX_Y: f32 = 295.0;

/// Pixel-calibrated `1920x1080` FGO CN navigation & filter button coordinates.
const PT_CLOSE_BACK: LogicalPoint = LogicalPoint::new(140.0, 58.0);
/// Top-right white `X` close box of full-screen overlays (`游戏公告`, event pop-ups).
const PT_TOP_RIGHT_CLOSE: LogicalPoint = LogicalPoint::new(1858.0, 52.0);
const PT_BOTTOM_RIGHT_MENU: LogicalPoint = LogicalPoint::new(1778.0, 978.0);
const PT_FORMATION_INVENTORY: LogicalPoint = LogicalPoint::new(1400.0, 709.0);
const PT_FORMATION_SECOND_ARCHIVE: LogicalPoint = LogicalPoint::new(1380.0, 934.0);
const PT_SA_SHOW_ARCHIVE_BTN: LogicalPoint = LogicalPoint::new(1730.0, 350.0);
const PT_TAB_CENTERS: [LogicalPoint; 3] = [
    LogicalPoint::new(150.0, 190.0), // 从者
    LogicalPoint::new(430.0, 190.0), // 概念礼装
    LogicalPoint::new(710.0, 190.0), // 指令纹章
];
const PT_FILTER_OPEN: LogicalPoint = LogicalPoint::new(1459.0, 196.0);
/// Fallback vertical center of the `种类（从者/经验值/芙芙）` row, used only when the dynamic
/// `find_filter_kind_row_y` locator fails right before tapping (final sample still validates).
const PT_FILTER_KIND_SERVANT: LogicalPoint = LogicalPoint::new(641.0, 674.0);
const PT_FILTER_KIND_EXP: LogicalPoint = LogicalPoint::new(960.0, 674.0);
const PT_FILTER_KIND_FOU: LogicalPoint = LogicalPoint::new(1278.0, 674.0);
const PT_FILTER_CANCEL: LogicalPoint = LogicalPoint::new(1229.0, 951.0);
const PT_FILTER_CONFIRM: LogicalPoint = LogicalPoint::new(1581.0, 951.0);
/// `回到初始设定` (reset to defaults) button at the left end of the `筛选设定` modal's bottom bar
/// (calibrated on the 2026-12-15 `filter_debug` frames; the bar is `回到初始设定 · 全选 · 取消 · 决定`).
const PT_FILTER_RESET: LogicalPoint = LogicalPoint::new(337.0, 953.0);
/// Normalized-1080p x positions (at `PT_FILTER_OPEN.y`) of two interior probe patches on the
/// hexagonal `筛选` button, clear of its centered caption.
const FILTER_BUTTON_PROBE_XS: [f32; 2] = [1410.0, 1510.0];
/// Max attempts of the pre-scan filter reset (open dialog → 回到初始设定 → 决定 → re-sample).
const MAX_FILTER_RESET_ATTEMPTS: u32 = 2;
/// A full-list stage (`inventory` 礼装/纹章, no in-game filter, no page cap) that returns fewer than
/// this fraction of the header's `current / capacity` count is refused instead of committed.
const MIN_FULL_LIST_HEADER_RATIO: f32 = 0.85;
/// Consecutive anomalous frames tolerated (no swipe, re-capture only) before the stage is aborted.
const MAX_PAGE_ANOMALY_RETRIES: u32 = 12;
/// Delay between anomalous-frame re-captures (≈ 12 × 1.5 s ≈ 18 s of patience in total).
const PAGE_ANOMALY_RETRY_DELAY_MS: u64 = 1500;
/// Scrollbar thumb jump (px, vs. the last accepted page) that can only mean the screen changed:
/// a real page step is 5–18 px.
const PAGE_THUMB_JUMP_MAX_PX: f32 = 120.0;
/// Minimum number of unrecognised cells on a page without a single match to call it garbage.
const PAGE_ALL_UNKNOWN_MIN_CELLS: usize = 3;
/// Max content-drag rounds used to bring the `种类` row of the `筛选设定` modal into view
/// (the longest list, measured 2026-12-15, needs 8 rounds from the top).
const MAX_FILTER_SCROLL_ROUNDS: u32 = 12;

#[allow(clippy::type_complexity)]
static PACK_CACHE: OnceLock<Mutex<HashMap<PathBuf, (u64, u64, Arc<LoadedFeaturePack>)>>> =
    OnceLock::new();

/// Verified in-memory `.ephpack` loaded by `ephemerisd` for live visual matching.
#[derive(Debug, Clone)]
pub struct LoadedFeaturePack {
    pub pack_version: String,
    pub path: PathBuf,
    pub catalog: HashMap<String, CatalogEntry>,
    pub catalog_order: Vec<CatalogEntry>,
    pub feature_index: FeatureIndex,
    /// Bundled offline `56x56` JPEG thumbnails (`thumbs/<sanitized>.jpg`).
    pub thumbs: BTreeMap<String, Vec<u8>>,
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

        let mut catalog_vec: Vec<CatalogEntry> = serde_json::from_slice(
            raw_files
                .get("catalog.json")
                .context("missing catalog.json")?,
        )?;
        for entry in &mut catalog_vec {
            entry.display_name = localize_cn_display_name(&entry.asset_id, &entry.display_name);
        }

        let mut records = decode_features_bin(
            raw_files
                .get("features.bin")
                .context("missing features.bin")?,
        )?;
        // Exclude non-obtainable enemy bosses (`svt:99xxxxx`, e.g. Beast III/R) and battle-only
        // transformation forms (`collection_no == 0`, e.g. `svt:2501500` Super Aoko, `svt:600710` Hyde)
        // from runtime vision matching so they never cause `margin = 0.0` collisions with playable cards.
        records.retain(|rec| {
            let Some(entry) = catalog_vec.get(rec.asset_id_idx as usize) else {
                return false;
            };
            if let Some(num_str) = entry.asset_id.strip_prefix("svt:") {
                let col_no = entry
                    .meta_json
                    .get("collection_no")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1);
                if col_no == 0 {
                    return false;
                }
                if let Ok(id) = num_str.parse::<u32>() {
                    if (9_900_000..10_000_000).contains(&id) {
                        return false;
                    }
                }
            }
            true
        });
        let asset_ids: Vec<String> = catalog_vec.iter().map(|c| c.asset_id.clone()).collect();
        let feature_index = FeatureIndex::new(asset_ids, records);
        let catalog = catalog_vec
            .iter()
            .cloned()
            .map(|c| (c.asset_id.clone(), c))
            .collect();

        let mut thumbs = BTreeMap::new();
        for (k, v) in raw_files {
            if let Some(rest) = k.strip_prefix("thumbs/") {
                thumbs.insert(rest.to_owned(), v);
            }
        }

        Ok(Self {
            pack_version,
            path: path.to_path_buf(),
            catalog,
            catalog_order: catalog_vec,
            feature_index,
            thumbs,
        })
    }

    /// Extracts bundled `thumbs/*.jpg` once into `cache_dir` (skipped when the `.pack_version`
    /// marker matches) so the Windows GUI can render 3000+ card portraits 100% offline.
    pub fn ensure_thumb_cache(&self, cache_dir: &Path) -> Option<PathBuf> {
        if self.thumbs.is_empty() {
            return cache_dir.is_dir().then(|| cache_dir.to_path_buf());
        }
        let marker_path = cache_dir.join(".pack_version");
        let marker_matches = std::fs::read_to_string(&marker_path)
            .map(|s| s.trim() == self.pack_version)
            .unwrap_or(false);
        if marker_matches {
            return Some(cache_dir.to_path_buf());
        }
        if std::fs::create_dir_all(cache_dir).is_err() {
            return None;
        }
        for (fname, bytes) in &self.thumbs {
            // Prevent path traversal in malformed archives
            if fname.contains('/') || fname.contains('\\') || fname.contains("..") {
                continue;
            }
            let _ = std::fs::write(cache_dir.join(fname), bytes);
        }
        let _ = std::fs::write(&marker_path, &self.pack_version);
        Some(cache_dir.to_path_buf())
    }

    /// Loads an `.ephpack` via an in-process `(path, len, mtime)` cache so repeated 3-second
    /// live previews and gallery refreshes never re-decompress or re-hash the archive from disk.
    pub fn load_cached(path: &Path) -> Result<Arc<Self>> {
        let meta = std::fs::metadata(path).with_context(|| format!("stat {}", path.display()))?;
        let file_len = meta.len();
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let key = path.to_path_buf();
        let cache = PACK_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock() {
            if let Some((cached_len, cached_mtime, pack)) = guard.get(&key) {
                if *cached_len == file_len && *cached_mtime == mtime_ms {
                    return Ok(Arc::clone(pack));
                }
            }
        }
        let loaded = Arc::new(Self::load(path)?);
        if let Ok(mut guard) = cache.lock() {
            guard.insert(key, (file_len, mtime_ms, Arc::clone(&loaded)));
        }
        Ok(loaded)
    }
}

/// Immediately seeds the local SQLite `catalog_entries` table and extracts all bundled offline
/// `96x96` JPEG portraits into `<data_dir>/icon_cache/` from the bundled `.ephpack` on daemon
/// startup so the entire FGO CN catalog works 100% offline from the very first millisecond.
pub fn seed_offline_catalog_from_default_pack(
    ledger: &LedgerStore,
) -> Option<(String, usize, usize)> {
    let pack_path = auto_discover_default_ephpack()?;
    let pack = LoadedFeaturePack::load_cached(&pack_path).ok()?;
    let cache_dir = ledger.data_root().join("icon_cache");
    pack.ensure_thumb_cache(&cache_dir);

    let existing = ledger
        .list_catalog_entries("game-fgo-cn")
        .unwrap_or_default();
    let needs_import = existing.is_empty()
        || existing.len() < pack.catalog_order.len()
        || existing
            .first()
            .map(|c| c.pack_version != pack.pack_version)
            .unwrap_or(true);
    if needs_import {
        let _ = ledger.import_catalog_entries(&pack.catalog_order);
    }
    Some((
        pack.pack_version.clone(),
        pack.catalog_order.len(),
        pack.thumbs.len(),
    ))
}

/// Resolves the local cached thumbnail path (`<cache_dir>/<sanitized_asset_id>.jpg`) if present.
pub fn resolve_cached_icon_path(cache_dir: Option<&Path>, asset_id: &str) -> Option<String> {
    let dir = cache_dir?;
    if asset_id == UNKNOWN_ASSET_ID {
        return None;
    }
    let cand = dir.join(format!("{}.jpg", asset_id.replace(':', "_")));
    cand.is_file().then(|| cand.to_string_lossy().into_owned())
}

/// Extracts the primary remote `face_url` from a `CatalogEntry`'s `meta_json`.
pub fn catalog_face_url(meta: &serde_json::Value) -> Option<String> {
    meta.get("face_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            meta.get("face_urls")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
                .and_then(|item| item.get("url"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
}

/// Applies CN display-name localization & un-harmonization fallbacks (matching Mooncell / fgo.wiki).
pub fn localize_cn_display_name(asset_id: &str, raw_name: &str) -> String {
    let trimmed = raw_name.trim();
    match asset_id {
        "svt:106300" => "帕森莉普〔Saber〕".to_owned(),
        "svt:303100" => "哪吒".to_owned(),
        "svt:303500" => "秦良玉".to_owned(),
        "svt:304400" => "虞美人〔Lancer〕".to_owned(),
        "svt:400800" => "爱德华·蒂奇".to_owned(),
        "svt:505200" => "武则天〔Caster〕".to_owned(),
        "svt:601100" => "荆轲".to_owned(),
        "svt:602700" => "武则天".to_owned(),
        "svt:603500" => "虞美人".to_owned(),
        "svt:604600" => "呼延灼".to_owned(),
        "svt:700300" => "吕布奉先".to_owned(),
        "svt:705200" => "呼延灼〔Berserker〕".to_owned(),
        "svt:1000100" => "帕森莉普".to_owned(),
        "svt:1000200" => "梅尔特莉莉丝".to_owned(),
        "svt:1000300" => "杀生院祈荒".to_owned(),
        "svt:1000900" => "帝王花".to_owned(),
        "svt:1001400" => "徐福".to_owned(),
        "svt:1001800" => "卡兹拉德罗普".to_owned(),
        "svt:1101900" => "徐福〔Avenger〕".to_owned(),
        "svt:2300400" => "杀生院祈荒〔MoonCancer〕".to_owned(),
        "svt:2500400" => "杨贵妃".to_owned(),
        "svt:2800900" => "幻想月姬".to_owned(),
        _ => trimmed.replace('\u{e000}', "♥"),
    }
}

/// Sub-window offsets `(dx, dy)` in logical px tried, in order, when a card's first crop is rejected
/// by the Fail-Closed gates. A card that is a couple of pixels off the nominal grid (or whose artwork
/// is small and alignment sensitive, such as command codes) can pass the very same gates one jittered
/// crop later; the gates themselves are never relaxed. Shared by the warehouse scan and the lock audit
/// so both recognise the same cards.
pub(crate) const MICRO_SHIFT_RETRY_OFFSETS: [(f32, f32); 12] = [
    (0.0, -4.0),
    (0.0, 4.0),
    (-3.0, 0.0),
    (3.0, 0.0),
    (-3.0, -4.0),
    (3.0, -4.0),
    (-3.0, 4.0),
    (3.0, 4.0),
    (0.0, -6.0),
    (0.0, 6.0),
    (-5.0, 0.0),
    (5.0, 0.0),
];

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
    let opened = match params
        .game_hint
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("mm" | "mementomori" | "game-mementomori") => {
            open_live_driver_for(&params.device_uri, &AppDisplayHint::MEMENTO_MORI).await?
        }
        Some("pcr" | "pcr-tw" | "princessconnect" | "game-pcr-tw") => {
            open_live_driver_for(&params.device_uri, &AppDisplayHint::PCR_TW).await?
        }
        _ => open_live_driver(&params.device_uri).await?,
    };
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

/// Internal per-frame vision analysis output shared by `vision.inspect` and `inventory.scan`.
struct AnalyzedPage {
    width: u32,
    height: u32,
    layout: &'static str,
    screen_state_label: String,
    cols: usize,
    rows: usize,
    dropped_partial_rows: usize,
    norm_frame: RgbaFrame,
    overlay_frame: Option<RgbaFrame>,
    cells: Vec<InspectedCellSummary>,
    matched_count: usize,
    unknown_count: usize,
    locked_count: usize,
    header_current_count: Option<u32>,
    header_capacity_limit: Option<u32>,
    vision_ms: u64,
}

fn format_fgo_screen_state_label(state: FgoUiScreenState) -> String {
    let tab_name = |t: usize| match t {
        0 => "从者",
        1 => "概念礼装",
        2 => "指令纹章",
        _ => "未知页签",
    };
    match state {
        FgoUiScreenState::FormationMenu => "编制菜单".to_owned(),
        FgoUiScreenState::Inventory { active_tab } => {
            format!("灵基一览 · {}", tab_name(active_tab))
        }
        FgoUiScreenState::SecondArchive {
            active_tab,
            showing_archive_contents,
            ..
        } => format!(
            "灵基保管室({}) · {}",
            if showing_archive_contents {
                "保管室内容"
            } else {
                "所持→保管室"
            },
            tab_name(active_tab)
        ),
        FgoUiScreenState::FilterDialog => "筛选设定弹窗".to_owned(),
        FgoUiScreenState::MenuDockOpen { .. } => "底部菜单栏（已展开）".to_owned(),
        FgoUiScreenState::HubWithMenuButton => "主界面/功能页（含菜单入口）".to_owned(),
        FgoUiScreenState::SubPageWithBackButton => "子界面（含返回按钮）".to_owned(),
        FgoUiScreenState::ModalWithTopRightClose => "全屏弹层（右上角关闭）".to_owned(),
        FgoUiScreenState::LoadingTransition => "场景切换/加载过渡中".to_owned(),
        FgoUiScreenState::ReturnShop => "灵基变还（售出页，只读保护）".to_owned(),
        FgoUiScreenState::Unknown => "通用/未知界面".to_owned(),
    }
}

fn make_ui_anchor_cell(
    idx: usize,
    id: &str,
    name: String,
    bounds: LogicalRect,
    is_selected: bool,
) -> InspectedCellSummary {
    InspectedCellSummary {
        cell_index: idx,
        row: 0,
        col: idx,
        asset_id: format!("ui:{id}"),
        display_name: Some(name),
        asset_category: Some("ui_anchor".to_owned()),
        rarity: 0,
        hard_protected: false,
        bounds_x: bounds.x,
        bounds_y: bounds.y,
        bounds_width: bounds.width,
        bounds_height: bounds.height,
        confidence: 1.0,
        margin: 1.0,
        is_unknown: false,
        is_locked: false,
        is_mlb: false,
        is_selected,
        is_dimmed: false,
        gold_star_detected: false,
        icon_path: None,
        face_url: None,
    }
}

/// Samples a `24x16` clean interior patch inside the left blank half of an FGO CN Filter modal
/// option button (`从者` / `经验值` / `芙芙`) at vertical center `pt.y` (dodging centered Chinese
/// text and top/bottom borders). Returns `(Some(true), rgb)` if white selected, `(Some(false), rgb)`
/// if blue unselected.
fn sample_filter_button_state(
    frame: &RgbaFrame,
    pt: LogicalPoint,
) -> (Option<bool>, (i32, i32, i32)) {
    let cx = (pt.x - 95.0)
        .round()
        .clamp(12.0, (frame.width.saturating_sub(13)) as f32) as u32;
    let cy =
        pt.y.round()
            .clamp(8.0, (frame.height.saturating_sub(9)) as f32) as u32;
    let mut r_sum = 0i64;
    let mut g_sum = 0i64;
    let mut b_sum = 0i64;
    let mut cnt = 0i64;
    for y in cy.saturating_sub(8)..=(cy + 8).min(frame.height.saturating_sub(1)) {
        for x in cx.saturating_sub(12)..=(cx + 12).min(frame.width.saturating_sub(1)) {
            let idx = ((y * frame.width + x) * 4) as usize;
            if idx + 2 < frame.data.len() {
                r_sum += frame.data[idx] as i64;
                g_sum += frame.data[idx + 1] as i64;
                b_sum += frame.data[idx + 2] as i64;
                cnt += 1;
            }
        }
    }
    if cnt == 0 {
        return (None, (0, 0, 0));
    }
    let r = (r_sum / cnt) as i32;
    let g = (g_sum / cnt) as i32;
    let b = (b_sum / cnt) as i32;
    let state = if r > 180 && g > 180 && b > 175 && (r - b).abs() < 35 {
        Some(true)
    } else if b - r > 40 && b > 120 {
        Some(false)
    } else {
        None
    };
    (state, (r, g, b))
}

/// Fault-tolerant per-page check (`RC41-01`): returns why a captured page cannot be a genuine page
/// of the warehouse list, or `None` when it looks fine.
///
/// On 2026-12-21 three frames (an `8x2` grid of 16 unrecognised cells, a vanished scrollbar and a
/// thumb at the top of the track) slipped past the screen-state guards and were committed as 36
/// `__unknown__` rows. The recognition-based rules (`recognition_checks`) only apply with a
/// feature pack loaded (without one every cell is unknown by construction) and outside the servant
/// `skip_materials` mode, whose EXP/Fou tail is all-unknown by design.
///
/// - no cell matched while several were unrecognised,
/// - a column count other than the warehouse's `6` (灵基一览) or `5` (灵基保管室),
/// - the scrollbar thumb vanished, or jumped by more than [`PAGE_THUMB_JUMP_MAX_PX`], relative to
///   the last accepted page (`prev_thumb`).
fn page_anomaly_reason(
    recognition_checks: bool,
    cols: usize,
    matched: usize,
    unknown: usize,
    prev_thumb: Option<f32>,
    curr_thumb: Option<f32>,
) -> Option<String> {
    if recognition_checks && matched == 0 && unknown >= PAGE_ALL_UNKNOWN_MIN_CELLS {
        return Some(format!("整页无已识别卡片（{unknown} 格全部未知）"));
    }
    if recognition_checks && cols != 5 && cols != 6 {
        return Some(format!("网格列数异常（{cols} 列，仓库列表应为 5 或 6 列）"));
    }
    match (prev_thumb, curr_thumb) {
        (Some(_), None) => Some("滚动条消失".to_owned()),
        (Some(prev), Some(curr)) if (curr - prev).abs() > PAGE_THUMB_JUMP_MAX_PX => Some(format!(
            "滚动条位置突变（{prev:.0} -> {curr:.0}，单页正常步长不足 20px）"
        )),
        _ => None,
    }
}

/// Mean RGB of the `(2*half_w+1) x (2*half_h+1)` patch centered on `(cx, cy)` of a normalized
/// frame; `None` when no pixel of the patch is readable.
fn mean_rgb_patch(
    frame: &RgbaFrame,
    cx: f32,
    cy: f32,
    half_w: u32,
    half_h: u32,
) -> Option<(i32, i32, i32)> {
    let cx = cx.round().max(0.0) as u32;
    let cy = cy.round().max(0.0) as u32;
    let mut r_sum = 0i64;
    let mut g_sum = 0i64;
    let mut b_sum = 0i64;
    let mut cnt = 0i64;
    for y in cy.saturating_sub(half_h)..=cy.saturating_add(half_h) {
        for x in cx.saturating_sub(half_w)..=cx.saturating_add(half_w) {
            if let Some(px) = frame.pixel(x, y) {
                r_sum += px[0] as i64;
                g_sum += px[1] as i64;
                b_sum += px[2] as i64;
                cnt += 1;
            }
        }
    }
    if cnt == 0 {
        return None;
    }
    Some((
        (r_sum / cnt) as i32,
        (g_sum / cnt) as i32,
        (b_sum / cnt) as i32,
    ))
}

/// Reads the state of the `筛选` button on a normalized-1080p warehouse frame: `Some(true)` when it
/// is the orange "filter in effect" button, `Some(false)` when it is the plain blue one, and `None`
/// when the probe patches match neither (dialog open, different screen, unexpected theme).
///
/// Calibrated on live frames (2026-12-21 / 2026-12-16): orange patches measure `≈(228,126,22)` /
/// `(220,94,7)`, blue ones `≈(21,94,185)` / `(8,69,167)`; both probe patches must agree.
pub(crate) fn detect_filter_button_active(frame: &RgbaFrame) -> Option<bool> {
    let mut active = 0usize;
    let mut inactive = 0usize;
    for x in FILTER_BUTTON_PROBE_XS {
        let (r, _g, b) = mean_rgb_patch(frame, x, PT_FILTER_OPEN.y, 12, 8)?;
        if r > 170 && b < 110 && r - b > 100 {
            active += 1;
        } else if b > 130 && r < 80 && b - r > 70 {
            inactive += 1;
        }
    }
    if active == FILTER_BUTTON_PROBE_XS.len() {
        Some(true)
    } else if inactive == FILTER_BUTTON_PROBE_XS.len() {
        Some(false)
    } else {
        None
    }
}

/// Fault-tolerant pre-scan check: an in-game `筛选` left over from an earlier session or run
/// silently truncates the list (12-18 / 12-21 field runs scanned 429 / 369 of 841 craft essences
/// with the button lit orange), so every unfiltered stage verifies the button first.
///
/// `first_page_norm` is the already-normalized frame the scan loop is about to use as its first
/// page, so the common "no filter" path costs no extra capture (a capture advances replay drivers
/// and re-reads the screen on live devices).
///
/// - Blue (no filter) or unreadable: returns `Ok` (unreadable is logged, never blocks a scan).
/// - Orange and `allow_reset`: opens the dialog, taps `回到初始设定` then `决定`, and re-samples
///   until the button is blue. Still orange after [`MAX_FILTER_RESET_ATTEMPTS`] fails the stage
///   (fail-closed: nothing is scanned or written to the ledger).
/// - Orange and `!allow_reset` (user drives the UI manually): warns only.
///
/// Returns `Ok(true)` when a filter was reset (the caller must re-capture its first page).
async fn ensure_in_game_filter_cleared<F>(
    driver: &dyn DeviceDriver,
    first_page_norm: &RgbaFrame,
    wait_for_settle: bool,
    allow_reset: bool,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: &mut F,
) -> Result<bool>
where
    F: FnMut(String, u8),
{
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let tap_hold = Duration::from_millis(60);
    let capture_norm = || async {
        let frame = driver.capture_rgba_frame().await?;
        let cal = ViewportCalibrator::calibrate_frame(&frame)?;
        let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
        Ok::<RgbaFrame, anyhow::Error>(norm)
    };

    let init_state = detect_fgo_screen_state(
        first_page_norm.data.as_slice(),
        first_page_norm.width,
        first_page_norm.height,
    );
    if !matches!(
        init_state,
        FgoUiScreenState::Inventory { .. } | FgoUiScreenState::SecondArchive { .. }
    ) {
        // Navigation / screen guards own this case; nothing to probe here.
        return Ok(false);
    }
    match detect_filter_button_active(first_page_norm) {
        Some(false) => {
            log_info("filter", "前置检查：「筛选」按钮为未激活（蓝色），无需复位");
            return Ok(false);
        }
        None => {
            log_warn(
                "filter",
                "前置检查：无法判定「筛选」按钮状态（采样色不在已知橙/蓝范围），跳过复位；若扫描数量明显少于页头容量，请手动检查筛选条件",
            );
            return Ok(false);
        }
        Some(true) => {}
    }
    if !allow_reset {
        log_warn(
            "filter",
            "前置检查：「筛选」按钮为橙色（游戏内筛选生效中），本次未自动复位，扫描结果可能不完整",
        );
        return Ok(false);
    }
    log_warn(
        "filter",
        "前置检查：「筛选」按钮为橙色（游戏内筛选生效中），先恢复初始设定再盘点",
    );
    on_progress("filter:检测到游戏内筛选，正在恢复初始设定".to_owned(), 3);

    let max_polls = if wait_for_settle { 11u32 } else { 1u32 };
    for attempt in 0..MAX_FILTER_RESET_ATTEMPTS {
        if is_cancelled() {
            anyhow::bail!("filter reset cancelled by stop/panic-stop");
        }
        log_info(
            "filter",
            format!(
                "复位筛选：点击「筛选」({:.0}, {:.0}) 打开弹窗 (尝试 {}/{})",
                PT_FILTER_OPEN.x,
                PT_FILTER_OPEN.y,
                attempt + 1,
                MAX_FILTER_RESET_ATTEMPTS
            ),
        );
        driver.tap(PT_FILTER_OPEN, tap_hold).await?;
        let mut opened = false;
        for _ in 0..max_polls {
            if is_cancelled() {
                anyhow::bail!("filter reset cancelled by stop/panic-stop");
            }
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
            let probe = capture_norm().await?;
            if matches!(
                detect_fgo_screen_state(&probe.data, probe.width, probe.height),
                FgoUiScreenState::FilterDialog
            ) {
                opened = true;
                if wait_for_settle {
                    tokio::time::sleep(Duration::from_millis(220)).await;
                }
                break;
            }
        }
        if !opened {
            log_warn("filter", "复位筛选：等待 2.4s 后仍未检测到筛选弹窗");
            continue;
        }

        log_info(
            "filter",
            format!(
                "复位筛选：点击「回到初始设定」({:.0}, {:.0}) 后点击「决定」({:.0}, {:.0})",
                PT_FILTER_RESET.x, PT_FILTER_RESET.y, PT_FILTER_CONFIRM.x, PT_FILTER_CONFIRM.y
            ),
        );
        driver.tap(PT_FILTER_RESET, tap_hold).await?;
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
        driver.tap(PT_FILTER_CONFIRM, tap_hold).await?;

        let mut closed = false;
        for _ in 0..max_polls {
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
            let probe = capture_norm().await?;
            if !matches!(
                detect_fgo_screen_state(&probe.data, probe.width, probe.height),
                FgoUiScreenState::FilterDialog
            ) {
                closed = true;
                break;
            }
        }
        if !closed {
            log_warn(
                "filter",
                "复位筛选：点击「决定」后弹窗仍未关闭，改点「取消」收起后重试",
            );
            driver.tap(PT_FILTER_CANCEL, tap_hold).await?;
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(450)).await;
            }
            continue;
        }

        // The list reloads after the dialog closes; let it settle before re-sampling the button.
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        let after = capture_norm().await?;
        match detect_filter_button_active(&after) {
            Some(false) => {
                log_info("filter", "复位筛选：「筛选」按钮已恢复蓝色，继续盘点");
                return Ok(true);
            }
            other => {
                log_warn(
                    "filter",
                    format!("复位筛选：复位后「筛选」按钮仍不是未激活状态 ({other:?})"),
                );
            }
        }
    }

    log_error(
        "filter",
        "多次尝试后仍无法清除游戏内筛选；中止本阶段（未扫描、未写入账本）。请手动在游戏中清除筛选后重试",
    );
    anyhow::bail!("in-game filter is active and could not be reset before the scan")
}

/// Detects empty trailing dark-blue background slots on the final partially-filled row of an FGO CN
/// warehouse list (e.g. `247` items on 6 cols leaves 5 empty translucent dark-blue slots).
fn is_empty_fgo_grid_slot(rgba_128x140: &[u8]) -> bool {
    let expected = (CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize;
    if rgba_128x140.len() != expected {
        return false;
    }
    let mut sum = [0.0f64; 3];
    let mut sum_sq = [0.0f64; 3];
    let mut bright_px = 0usize;
    let mut total = 0usize;
    for y in (8..132u32).step_by(2) {
        for x in (8..120u32).step_by(2) {
            let idx = ((y * CARD_NORM_WIDTH + x) * 4) as usize;
            let r = rgba_128x140[idx] as f64;
            let g = rgba_128x140[idx + 1] as f64;
            let b = rgba_128x140[idx + 2] as f64;
            sum[0] += r;
            sum[1] += g;
            sum[2] += b;
            sum_sq[0] += r * r;
            sum_sq[1] += g * g;
            sum_sq[2] += b * b;
            if 0.299 * r + 0.587 * g + 0.114 * b > 175.0 {
                bright_px += 1;
            }
            total += 1;
        }
    }
    if total == 0 {
        return false;
    }
    let n = total as f64;
    let mr = sum[0] / n;
    let mg = sum[1] / n;
    let mb = sum[2] / n;
    let std_r = (sum_sq[0] / n - mr * mr).max(0.0).sqrt();
    let std_g = (sum_sq[1] / n - mg * mg).max(0.0).sqrt();
    let std_b = (sum_sq[2] / n - mb * mb).max(0.0).sqrt();
    let max_std = std_r.max(std_g).max(std_b);
    let bright_ratio = bright_px as f64 / n;
    // Empty FGO slot: dark/slate blue translucent background with no bright card border or artwork.
    // The list background carries faint light-ray texture, so live empty slots measure
    // `max_std` 20.5–34.9 (rc.23 command-code tail page); every real card seen so far
    // (matched or unknown) measures >= 43.8 and has bright (>175 luma) pixels.
    max_std < 40.0 && bright_ratio < 0.02 && mb + 8.0 >= mr && mr < 120.0
}

fn analyze_rgba_frame(
    frame: &RgbaFrame,
    loaded_pack: Option<&LoadedFeaturePack>,
    icon_cache_dir: Option<&Path>,
    render_overlay: bool,
) -> Result<AnalyzedPage> {
    let t_vis = Instant::now();
    let cal = ViewportCalibrator::calibrate_frame(frame)?;
    let norm = ViewportCalibrator::normalize_frame_to_1080p(frame, &cal.transform)?;
    let screen_state = detect_fgo_screen_state(&norm.data, norm.width, norm.height);
    let screen_state_label = format_fgo_screen_state_label(screen_state);

    // Scene-aware ROI display: on non-grid UI screens (`FormationMenu`, `FilterDialog`, `MenuDockOpen`,
    // `HubWithMenuButton`, `SubPageWithBackButton`, `LoadingTransition`), show calibrated interactive
    // UI anchors instead of running card grid segmentation over menus/transitions.
    if matches!(
        screen_state,
        FgoUiScreenState::FormationMenu
            | FgoUiScreenState::FilterDialog
            | FgoUiScreenState::MenuDockOpen { .. }
            | FgoUiScreenState::HubWithMenuButton
            | FgoUiScreenState::SubPageWithBackButton
            | FgoUiScreenState::ModalWithTopRightClose
            | FgoUiScreenState::LoadingTransition
            | FgoUiScreenState::ReturnShop
    ) {
        let mut anchors: Vec<InspectedCellSummary> = Vec::new();
        let mut overlay = render_overlay.then(|| norm.clone());
        match screen_state {
            FgoUiScreenState::FormationMenu => {
                let defs = [
                    (
                        "back",
                        "关闭返回",
                        LogicalRect::new(28.0, 14.0, 224.0, 88.0),
                        false,
                    ),
                    (
                        "party",
                        "队伍编制",
                        LogicalRect::new(1020.0, 180.0, 810.0, 156.0),
                        false,
                    ),
                    (
                        "support",
                        "助战编制",
                        LogicalRect::new(1020.0, 405.0, 810.0, 156.0),
                        false,
                    ),
                    (
                        "inventory",
                        "灵基一览",
                        LogicalRect::new(1020.0, 631.0, 810.0, 156.0),
                        false,
                    ),
                    (
                        "second_archive",
                        "灵基保管室",
                        LogicalRect::new(1020.0, 856.0, 620.0, 156.0),
                        false,
                    ),
                ];
                for (i, (id, name, rect, sel)) in defs.into_iter().enumerate() {
                    if let Some(ref mut ov) = overlay {
                        draw_rect(ov, rect, [0, 220, 140, 255], 3);
                    }
                    anchors.push(make_ui_anchor_cell(i, id, name.to_owned(), rect, sel));
                }
            }
            FgoUiScreenState::FilterDialog => {
                let thumb_y = estimate_scrollbar_thumb_y_in_range(
                    &norm.data,
                    norm.width,
                    norm.height,
                    1706,
                    145,
                    885,
                );
                let mut defs: Vec<(&str, String, LogicalRect, bool)> = vec![
                    (
                        "filter_reset",
                        "回到初始设定".to_owned(),
                        LogicalRect::new(172.0, 912.0, 330.0, 78.0),
                        false,
                    ),
                    (
                        "filter_all",
                        "全选".to_owned(),
                        LogicalRect::new(524.0, 912.0, 330.0, 78.0),
                        false,
                    ),
                    (
                        "filter_cancel",
                        "取消".to_owned(),
                        LogicalRect::new(1064.0, 912.0, 330.0, 78.0),
                        false,
                    ),
                    (
                        "filter_confirm",
                        "决定".to_owned(),
                        LogicalRect::new(1416.0, 912.0, 330.0, 78.0),
                        false,
                    ),
                ];
                if let Some(ty) = thumb_y {
                    defs.push((
                        "filter_scrollbar",
                        format!("滚动条滑块 y={ty:.0}"),
                        LogicalRect::new(1682.0, (ty - 46.0).clamp(145.0, 800.0), 48.0, 92.0),
                        false,
                    ));
                    if (335.0..=440.0).contains(&ty) {
                        if let Some(kind_y) =
                            find_filter_kind_row_y(&norm.data, norm.width, norm.height)
                        {
                            for (id, label, cx) in [
                                ("kind_servant", "种类:从者", PT_FILTER_KIND_SERVANT.x),
                                ("kind_exp", "种类:经验值", PT_FILTER_KIND_EXP.x),
                                ("kind_fou", "种类:芙芙", PT_FILTER_KIND_FOU.x),
                            ] {
                                let pt = LogicalPoint::new(cx, kind_y);
                                let (sel_opt, _) = sample_filter_button_state(&norm, pt);
                                let tag = match sel_opt {
                                    Some(true) => format!("{label}[已选中]"),
                                    Some(false) => format!("{label}[未选]"),
                                    None => label.to_owned(),
                                };
                                defs.push((
                                    id,
                                    tag,
                                    LogicalRect::new(pt.x - 140.0, pt.y - 42.0, 280.0, 84.0),
                                    sel_opt == Some(true),
                                ));
                            }
                        }
                    }
                }
                for (i, (id, name, rect, sel)) in defs.into_iter().enumerate() {
                    if let Some(ref mut ov) = overlay {
                        let color = if sel {
                            [0, 220, 90, 255]
                        } else {
                            [0, 200, 255, 255]
                        };
                        draw_rect(ov, rect, color, 3);
                    }
                    anchors.push(make_ui_anchor_cell(i, id, name, rect, sel));
                }
            }
            FgoUiScreenState::MenuDockOpen {
                formation_x,
                formation_y,
            } => {
                let defs = [
                    (
                        "dock_formation",
                        "底部菜单:编队",
                        LogicalRect::new(
                            (formation_x as f32 - 110.0).max(16.0),
                            (formation_y as f32 - 55.0).max(880.0),
                            220.0,
                            110.0,
                        ),
                        true,
                    ),
                    (
                        "dock_close",
                        "关闭菜单",
                        LogicalRect::new(1660.0, 932.0, 236.0, 92.0),
                        false,
                    ),
                ];
                for (i, (id, name, rect, sel)) in defs.into_iter().enumerate() {
                    if let Some(ref mut ov) = overlay {
                        draw_rect(ov, rect, [0, 220, 140, 255], 3);
                    }
                    anchors.push(make_ui_anchor_cell(i, id, name.to_owned(), rect, sel));
                }
            }
            FgoUiScreenState::HubWithMenuButton => {
                let rect = LogicalRect::new(1660.0, 932.0, 236.0, 92.0);
                if let Some(ref mut ov) = overlay {
                    draw_rect(ov, rect, [0, 220, 140, 255], 3);
                }
                anchors.push(make_ui_anchor_cell(
                    0,
                    "hub_menu",
                    "右下角「菜单」入口".to_owned(),
                    rect,
                    true,
                ));
            }
            FgoUiScreenState::SubPageWithBackButton => {
                let rect = LogicalRect::new(28.0, 14.0, 228.0, 94.0);
                if let Some(ref mut ov) = overlay {
                    draw_rect(ov, rect, [0, 200, 255, 255], 3);
                }
                anchors.push(make_ui_anchor_cell(
                    0,
                    "subpage_back",
                    "左上角「关闭/返回」".to_owned(),
                    rect,
                    false,
                ));
            }
            FgoUiScreenState::ModalWithTopRightClose => {
                let rect = LogicalRect::new(1806.0, 2.0, 104.0, 102.0);
                if let Some(ref mut ov) = overlay {
                    draw_rect(ov, rect, [0, 200, 255, 255], 3);
                }
                anchors.push(make_ui_anchor_cell(
                    0,
                    "modal_close",
                    "右上角「关闭」".to_owned(),
                    rect,
                    false,
                ));
            }
            FgoUiScreenState::LoadingTransition => {}
            _ => {}
        }
        let matched_count = anchors.len();
        return Ok(AnalyzedPage {
            width: frame.width,
            height: frame.height,
            layout: layout_label(cal.layout),
            screen_state_label,
            cols: 0,
            rows: 0,
            dropped_partial_rows: 0,
            norm_frame: norm,
            overlay_frame: overlay,
            cells: anchors,
            matched_count,
            unknown_count: 0,
            locked_count: 0,
            header_current_count: None,
            header_capacity_limit: None,
            vision_ms: t_vis.elapsed().as_millis() as u64,
        });
    }

    let active_viewport = match screen_state {
        FgoUiScreenState::SecondArchive { .. } => FGO_SECOND_ARCHIVE_VIEWPORT,
        _ => FGO_GRID_VIEWPORT,
    };
    let segmented =
        GridSegmenter::segment_frame(&norm.data, norm.width, norm.height, active_viewport)?;

    let mut cells = Vec::with_capacity(segmented.cells.len());
    let mut matched_count = 0usize;
    let mut unknown_count = 0usize;
    let mut locked_count = 0usize;

    let mut overlay = if render_overlay {
        let mut ov = norm.clone();
        draw_rect(&mut ov, active_viewport, [0, 220, 255, 255], 3);
        Some(ov)
    } else {
        None
    };

    // Restrict matching to the active FGO warehouse tab category so cross-category artwork
    // (e.g. Bond CEs / Command Codes depicting the same servant) never degrades Top-1/Top-2 margin.
    let allowed_prefixes: &[&str] = match screen_state {
        FgoUiScreenState::Inventory { active_tab: 0 }
        | FgoUiScreenState::SecondArchive { active_tab: 0, .. } => &["svt:", "exp:", "fou:"],
        FgoUiScreenState::Inventory { active_tab: 1 }
        | FgoUiScreenState::SecondArchive { active_tab: 1, .. } => &["ce:"],
        FgoUiScreenState::Inventory { active_tab: 2 } => &["cc:"],
        _ => &[],
    };
    let in_verified_warehouse = matches!(
        screen_state,
        FgoUiScreenState::Inventory { .. } | FgoUiScreenState::SecondArchive { .. }
    );

    for cell in &segmented.cells {
        let presence = check_card_frame_presence(&cell.normalized_128x140)?;
        // Structural pre-match guard (TODO.md safety gate): skip empty translucent/shimmer/notice
        // background slots BEFORE cosine matching so flat background patches can NEVER spoof high
        // L2-normalized similarity (e.g. rc.22 empty filter notice matching `源赖光` at 0.996).
        if in_verified_warehouse
            && (presence.is_empty_background || is_empty_fgo_grid_slot(&cell.normalized_128x140))
        {
            continue;
        }
        let roi = inspect_card_rois(&cell.normalized_128x140)?;
        let padlock_detected = detect_card_padlock(&norm, cell.bounds);
        let (
            asset_id,
            display_name,
            asset_category,
            rarity,
            hard_protected,
            confidence,
            margin,
            is_unknown,
            force_locked,
            face_url,
        ) = if let Some(pack) = loaded_pack {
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
            let mut decision =
                pack.feature_index
                    .search_with_prefixes(phash, &emb, allowed_prefixes);
            // If structural card content is weak inside a verified warehouse (e.g. partial text
            // notice / empty UI overlap), fail-closed to `__unknown__` rather than trusting cosine.
            if in_verified_warehouse && !presence.has_real_card_content {
                decision.asset_id = UNKNOWN_ASSET_ID.to_owned();
                decision.is_unknown = true;
                decision.force_locked = true;
            }
            // Strict Fail-Closed micro-shift retry: if the initial crop missed by 2–6px jitter,
            // probe neighboring sub-windows with identical category-scoped Fail-Closed gates.
            if decision.is_unknown && (!in_verified_warehouse || presence.has_real_card_content) {
                for (dx, dy) in MICRO_SHIFT_RETRY_OFFSETS {
                    if (dx.abs() > 4.0 || dy.abs() > 4.0) && decision.top1_similarity < 0.80 {
                        break;
                    }
                    let shifted = LogicalRect::new(
                        (cell.bounds.x + dx).clamp(0.0, (norm.width.saturating_sub(16)) as f32),
                        (cell.bounds.y + dy).clamp(0.0, (norm.height.saturating_sub(16)) as f32),
                        cell.bounds.width,
                        cell.bounds.height,
                    );
                    let patch = crop_and_resize_rgba(
                        &norm.data,
                        norm.width,
                        norm.height,
                        shifted,
                        CARD_NORM_WIDTH,
                        CARD_NORM_HEIGHT,
                    );
                    if let (Ok(sp), Ok(se)) = (
                        compute_center_dhash64(&patch, CARD_NORM_WIDTH, CARD_NORM_HEIGHT),
                        extract_center_embedding_128(&patch, CARD_NORM_WIDTH, CARD_NORM_HEIGHT),
                    ) {
                        let cand =
                            pack.feature_index
                                .search_with_prefixes(sp, &se, allowed_prefixes);
                        if !cand.is_unknown {
                            decision = cand;
                            break;
                        } else if cand.top1_similarity > decision.top1_similarity {
                            decision = cand;
                        }
                    }
                }
            }
            let cat_entry = if decision.is_unknown {
                None
            } else {
                pack.catalog.get(&decision.asset_id)
            };
            (
                decision.asset_id,
                cat_entry.map(|c| c.display_name.clone()),
                cat_entry.map(|c| c.asset_category.clone()),
                cat_entry.map(|c| c.rarity).unwrap_or(0),
                cat_entry.map(|c| c.hard_protected).unwrap_or(false),
                decision.top1_similarity,
                decision.margin,
                decision.is_unknown,
                decision.force_locked,
                cat_entry.and_then(|c| catalog_face_url(&c.meta_json)),
            )
        } else {
            (
                UNKNOWN_ASSET_ID.to_owned(),
                None,
                None,
                0,
                false,
                0.0,
                0.0,
                true,
                true,
                None,
            )
        };
        let icon_path = resolve_cached_icon_path(icon_cache_dir, &asset_id);

        // Lock state comes only from the real padlock icon (outside-left strip) or the fail-closed
        // `force_locked` of unrecognised cards. `roi.is_locked` (bright top-left artwork) and the
        // in-frame left-edge probe are intentionally NOT used here: they flagged unlocked cards with
        // pale artwork / silver frames. The write-mode guard in `auto_lock` keeps using them.
        let is_locked = padlock_detected || force_locked;
        // MLB star indicator only applies to Craft Essences (not Servants' grail/star strip).
        let is_mlb = roi.is_mlb
            && matches!(
                asset_category.as_deref(),
                Some("craft_essence") | Some("ce_exp") | None
            );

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
            asset_category,
            rarity,
            hard_protected,
            bounds_x: cell.bounds.x,
            bounds_y: cell.bounds.y,
            bounds_width: cell.bounds.width,
            bounds_height: cell.bounds.height,
            confidence,
            margin,
            is_unknown,
            is_locked,
            is_mlb,
            is_selected: roi.is_selected,
            is_dimmed: roi.is_dimmed,
            gold_star_detected: roi.is_mlb,
            icon_path,
            face_url,
        });
    }

    let vision_ms = t_vis.elapsed().as_millis() as u64;
    let (header_current_count, header_capacity_limit) = match screen_state {
        FgoUiScreenState::SecondArchive {
            showing_archive_contents: true,
            archive_current: Some(cur),
            archive_capacity: Some(cap),
            ..
        } => (Some(cur), Some(cap)),
        _ => {
            let tab_cap = detect_active_tab_capacity(&norm.data, norm.width, norm.height, None);
            (
                tab_cap.map(|r| r.current_count),
                tab_cap.map(|r| r.capacity_limit),
            )
        }
    };

    Ok(AnalyzedPage {
        width: frame.width,
        height: frame.height,
        layout: layout_label(cal.layout),
        screen_state_label,
        cols: segmented.layout.cols,
        rows: segmented.layout.rows,
        dropped_partial_rows: segmented.layout.dropped_partial_rows,
        norm_frame: norm,
        overlay_frame: overlay,
        cells,
        matched_count,
        unknown_count,
        locked_count,
        header_current_count,
        header_capacity_limit,
        vision_ms,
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
        Some(p) => Some(LoadedFeaturePack::load_cached(Path::new(p))?),
        None => auto_discover_default_ephpack()
            .as_deref()
            .and_then(|p| LoadedFeaturePack::load_cached(p).ok()),
    };

    let icon_cache_dir = loaded_pack.as_ref().and_then(|pack| {
        let base = params
            .overlay_output_path
            .as_deref()
            .and_then(|p| Path::new(p).parent())
            .and_then(|p| p.parent())
            .map(|p| p.join("icon_cache"))
            .unwrap_or_else(|| std::env::temp_dir().join("ephemeris_icon_cache"));
        pack.ensure_thumb_cache(&base)
    });

    let analyzed = analyze_rgba_frame(
        &frame,
        loaded_pack.as_deref(),
        icon_cache_dir.as_deref(),
        params.overlay_output_path.is_some(),
    )?;

    let overlay_saved =
        if let (Some(out_str), Some(ov)) = (&params.overlay_output_path, analyzed.overlay_frame) {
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
        width: analyzed.width,
        height: analyzed.height,
        layout: analyzed.layout.to_owned(),
        capture_ms,
        vision_ms: analyzed.vision_ms,
        cols: analyzed.cols,
        rows: analyzed.rows,
        dropped_partial_rows: analyzed.dropped_partial_rows,
        pack_loaded: loaded_pack.map(|p| format!("{} ({})", p.pack_version, p.path.display())),
        matched_count: analyzed.matched_count,
        unknown_count: analyzed.unknown_count,
        locked_count: analyzed.locked_count,
        screen_state: Some(analyzed.screen_state_label),
        header_current_count: analyzed.header_current_count,
        header_capacity_limit: analyzed.header_capacity_limit,
        overlay_output_path: overlay_saved,
        cells: analyzed.cells,
    })
}

/// Scrolls an FGO CN warehouse list (`灵基一览` or `灵基保管室`) cleanly back to the top by
/// dragging the active scrollbar thumb directly to `y = 252`, with fast upward swipe fallback.
/// Returns `(already_at_top, actions_performed, final_thumb_y)`.
pub async fn scroll_list_to_top(
    driver: &dyn DeviceDriver,
    wait_for_settle: bool,
    cancel_rx: Option<&watch::Receiver<bool>>,
) -> Result<(bool, u32, Option<f32>)> {
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let capture_norm = || async {
        let frame = driver.capture_rgba_frame().await?;
        let cal = ViewportCalibrator::calibrate_frame(&frame)?;
        let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
        Ok::<RgbaFrame, anyhow::Error>(norm)
    };

    let mut norm = capture_norm().await?;
    let is_sa = matches!(
        detect_fgo_screen_state(&norm.data, norm.width, norm.height),
        FgoUiScreenState::SecondArchive { .. }
    );
    let track_x = if is_sa {
        SCROLLBAR_TRACK_X_SECOND_ARCHIVE
    } else {
        SCROLLBAR_TRACK_X_INVENTORY
    };
    let grid_vp = if is_sa {
        FGO_SECOND_ARCHIVE_VIEWPORT
    } else {
        FGO_GRID_VIEWPORT
    };

    let mut thumb_y =
        estimate_scrollbar_thumb_y_at_x(&norm.data, norm.width, norm.height, track_x as u32);
    if thumb_y.is_none_or(|y| y <= SCROLLBAR_AT_TOP_MAX_Y) {
        log_debug(
            "nav",
            format!(
                "列表已在顶部 (is_sa={is_sa}, thumb_y={:?})，无需回顶",
                thumb_y
            ),
        );
        return Ok((true, 0, thumb_y));
    }
    log_info(
        "nav",
        format!(
            "开始滚动回顶 (is_sa={is_sa}, track_x={track_x:.0}, 当前 thumb_y={:?})",
            thumb_y
        ),
    );

    let mut actions = 0u32;
    for attempt in 0..5u32 {
        if is_cancelled() {
            anyhow::bail!("scroll-to-top cancelled by stop/panic-stop");
        }
        let Some(cur_y) = thumb_y else {
            break;
        };
        if cur_y <= SCROLLBAR_AT_TOP_MAX_Y {
            break;
        }

        // First two attempts: drag the scrollbar thumb straight to the top of the track.
        // Remaining attempts: fast downward finger swipe across the grid center as fallback.
        if attempt < 2 {
            let start = LogicalPoint::new(track_x, cur_y.clamp(280.0, 1020.0));
            let end = LogicalPoint::new(track_x, SCROLLBAR_TOP_Y);
            let opts = SwipeOptions {
                duration_ms: 320,
                end_hold_ms: 120,
                steps: 16,
            };
            driver.swipe(start, end, opts).await?;
        } else {
            let center_x = grid_vp.x + grid_vp.width * 0.5;
            let start = LogicalPoint::new(center_x, 360.0);
            let end = LogicalPoint::new(center_x, 960.0);
            let opts = SwipeOptions {
                duration_ms: 200,
                end_hold_ms: 0,
                steps: 10,
            };
            driver.swipe(start, end, opts).await?;
        }
        actions += 1;

        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(340)).await;
        }
        let next_norm = capture_norm().await?;
        let next_thumb = estimate_scrollbar_thumb_y_at_x(
            &next_norm.data,
            next_norm.width,
            next_norm.height,
            track_x as u32,
        );
        let vp_diff = viewport_diff_ratio(
            &norm.data,
            &next_norm.data,
            next_norm.width,
            next_norm.height,
            grid_vp,
            18,
        );
        norm = next_norm;
        thumb_y = next_thumb;
        if thumb_y.is_none_or(|y| y <= SCROLLBAR_AT_TOP_MAX_Y) {
            break;
        }
        if attempt >= 2 && vp_diff < 0.025 {
            break;
        }
    }

    Ok((false, actions, thumb_y))
}

/// Executes at most one guardrail-validated corrective action proposed by the AI Error-Recovery
/// Advisor when a deterministic step fails. Returns `Ok(true)` if a safe corrective action ran.
#[allow(clippy::too_many_arguments)]
async fn execute_bounded_ai_recovery(
    driver: &dyn DeviceDriver,
    data_root: &Path,
    ai_budget: &mut u32,
    norm_frame: &RgbaFrame,
    scope: AiRecoveryScope,
    screen_state: FgoUiScreenState,
    goal: &str,
    failure_context: &str,
    wait_for_settle: bool,
) -> Result<bool> {
    if !wait_for_settle || *ai_budget == 0 {
        return Ok(false);
    }
    *ai_budget -= 1;
    let remaining = *ai_budget;
    let Some(decision) = consult_error_recovery_advisor(
        data_root,
        norm_frame,
        scope,
        screen_state,
        goal,
        failure_context,
    )
    .await
    else {
        return Ok(false);
    };

    if decision.blocked_by_guardrail.is_some() {
        return Ok(false);
    }

    match decision.action {
        AiRecoveryAction::Tap(pt) => {
            log_info(
                "ai",
                format!(
                    "执行 AI 纠偏点击 ({:.0}, {:.0}) [剩余额度 {remaining}]: {}",
                    pt.x, pt.y, decision.reason
                ),
            );
            driver.tap(pt, Duration::from_millis(65)).await?;
            tokio::time::sleep(Duration::from_millis(650)).await;
            Ok(true)
        }
        AiRecoveryAction::Swipe(p1, p2) => {
            log_info(
                "ai",
                format!(
                    "执行 AI 纠偏滑动 ({:.0}, {:.0}) -> ({:.0}, {:.0}) [剩余额度 {remaining}]: {}",
                    p1.x, p1.y, p2.x, p2.y, decision.reason
                ),
            );
            driver
                .swipe(
                    p1,
                    p2,
                    SwipeOptions {
                        duration_ms: 420,
                        end_hold_ms: 140,
                        steps: 18,
                    },
                )
                .await?;
            tokio::time::sleep(Duration::from_millis(450)).await;
            Ok(true)
        }
        AiRecoveryAction::Wait(ms) => {
            log_info(
                "ai",
                format!(
                    "执行 AI 纠偏等待 {ms}ms [剩余额度 {remaining}]: {}",
                    decision.reason
                ),
            );
            tokio::time::sleep(Duration::from_millis(ms.min(2000))).await;
            Ok(true)
        }
        AiRecoveryAction::Abort(msg) => {
            log_warn("ai", format!("AI 纠偏建议安全中止: {msg}"));
            Ok(false)
        }
    }
}

/// Outcome of `ensure_target_container_and_tab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavOutcome {
    /// Target warehouse tab is on screen and ready to scan.
    Ready,
    /// Target container is confirmed empty (e.g. `灵基保管室空间 0/300`).
    ReadyEmpty,
    /// Navigation gave up without reaching a recognized warehouse screen. Callers must NOT scan.
    NotReached,
}

/// Automatically navigates between `编制` / `灵基一览` (`inventory`) / `灵基保管室` (`second_archive`),
/// switches `灵基保管室 → 所持栏位` view mode when scanning Second Archive, and taps the target
/// `从者` / `概念礼装` / `指令纹章` tab if not already active.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ensure_target_container_and_tab<F>(
    driver: &dyn DeviceDriver,
    data_root: &Path,
    ai_budget: &mut u32,
    container_id: &str,
    asset_category: &str,
    wait_for_settle: bool,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: &mut F,
) -> Result<NavOutcome>
where
    F: FnMut(String, u8),
{
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let tap_hold = Duration::from_millis(60);
    let nav_sleep = if wait_for_settle {
        Duration::from_millis(650)
    } else {
        Duration::from_millis(5)
    };
    let capture_norm_and_state = || async {
        let frame = driver.capture_rgba_frame().await?;
        let cal = ViewportCalibrator::calibrate_frame(&frame)?;
        let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
        let state = detect_fgo_screen_state(&norm.data, norm.width, norm.height);
        Ok::<(RgbaFrame, FgoUiScreenState), anyhow::Error>((norm, state))
    };

    // Wait smoothly for FGO CN fade-in/fade-out/scene transitions (up to 3.1s, polling every 220ms).
    // Crucially, NEVER exit early on `LoadingTransition` or `Unknown` — wait until a real settled
    // FGO UI screen appears so we never scan a black fade frame or double-tap mid-animation!
    let wait_until_state_changes = |prev_state: FgoUiScreenState| async move {
        if !wait_for_settle {
            tokio::time::sleep(Duration::from_millis(5)).await;
            return Ok::<(), anyhow::Error>(());
        }
        for _ in 0..14u32 {
            if is_cancelled() {
                anyhow::bail!("navigation cancelled by stop/panic-stop");
            }
            tokio::time::sleep(Duration::from_millis(220)).await;
            let frame = driver.capture_rgba_frame().await?;
            let cal = ViewportCalibrator::calibrate_frame(&frame)?;
            let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
            let curr = detect_fgo_screen_state(&norm.data, norm.width, norm.height);
            let is_settled_ui = !matches!(
                curr,
                FgoUiScreenState::LoadingTransition | FgoUiScreenState::Unknown
            );
            if curr != prev_state && is_settled_ui {
                tokio::time::sleep(Duration::from_millis(280)).await;
                break;
            }
        }
        Ok(())
    };
    let _ = nav_sleep;

    let want_sa = container_id == "second_archive";
    let target_tab = match asset_category {
        "craft_essence" | "ce_exp" => 1usize,
        "command_code" if !want_sa => 2usize,
        _ => 0usize,
    };

    let mut back_taps = 0u32;
    let mut close_taps = 0u32;
    let mut loading_waits = 0u32;
    let mut unknown_rechecks = 0u32;
    // 8 overlay closes + 4 back taps + loading waits + 3 unknown rechecks + hub/menu/formation hops
    // + tab switch.
    for step in 0..24u32 {
        if is_cancelled() {
            anyhow::bail!("navigation cancelled by stop/panic-stop");
        }
        let (norm, state) = capture_norm_and_state().await?;
        log_info(
            "nav",
            format!(
                "自动导航步进 #{}: 目标={container_id}/{asset_category} (tab#{target_tab}) · 当前画面={state:?}",
                step + 1
            ),
        );
        match state {
            FgoUiScreenState::FilterDialog => {
                on_progress("nav:dismiss_filter_dialog".to_owned(), 1);
                log_warn(
                    "nav",
                    format!(
                        "检测到筛选弹窗遮挡，点击「取消」({:.0}, {:.0}) 关闭",
                        PT_FILTER_CANCEL.x, PT_FILTER_CANCEL.y
                    ),
                );
                driver.tap(PT_FILTER_CANCEL, tap_hold).await?;
                wait_until_state_changes(state).await?;
            }
            FgoUiScreenState::FormationMenu => {
                if want_sa {
                    on_progress("nav:进入灵基保管室".to_owned(), 2);
                    log_info(
                        "nav",
                        format!(
                            "位于编制菜单，点击「灵基保管室」({:.0}, {:.0})",
                            PT_FORMATION_SECOND_ARCHIVE.x, PT_FORMATION_SECOND_ARCHIVE.y
                        ),
                    );
                    driver.tap(PT_FORMATION_SECOND_ARCHIVE, tap_hold).await?;
                } else {
                    on_progress("nav:进入灵基一览".to_owned(), 2);
                    log_info(
                        "nav",
                        format!(
                            "位于编制菜单，点击「灵基一览」({:.0}, {:.0})",
                            PT_FORMATION_INVENTORY.x, PT_FORMATION_INVENTORY.y
                        ),
                    );
                    driver.tap(PT_FORMATION_INVENTORY, tap_hold).await?;
                }
                wait_until_state_changes(state).await?;
            }
            FgoUiScreenState::Inventory { active_tab } => {
                if want_sa {
                    on_progress("nav:返回编制菜单切换至灵基保管室".to_owned(), 1);
                    log_info(
                        "nav",
                        format!(
                            "当前在灵基一览，点击左上「关闭」({:.0}, {:.0}) 返回编制菜单",
                            PT_CLOSE_BACK.x, PT_CLOSE_BACK.y
                        ),
                    );
                    driver.tap(PT_CLOSE_BACK, tap_hold).await?;
                    wait_until_state_changes(state).await?;
                } else if active_tab != target_tab {
                    on_progress(format!("nav:切换页签 -> tab#{target_tab}"), 2);
                    log_info(
                        "nav",
                        format!(
                            "灵基一览切换页签 tab#{active_tab} -> tab#{target_tab}，点击 ({:.0}, {:.0})",
                            PT_TAB_CENTERS[target_tab].x, PT_TAB_CENTERS[target_tab].y
                        ),
                    );
                    driver.tap(PT_TAB_CENTERS[target_tab], tap_hold).await?;
                    wait_until_state_changes(state).await?;
                } else {
                    log_info("nav", format!("已就绪：灵基一览 tab#{active_tab}"));
                    return Ok(NavOutcome::Ready);
                }
            }
            FgoUiScreenState::SecondArchive {
                active_tab,
                showing_archive_contents,
                archive_current,
                archive_capacity,
            } => {
                if !want_sa {
                    on_progress("nav:返回编制菜单切换至灵基一览".to_owned(), 1);
                    log_info(
                        "nav",
                        format!(
                            "当前在灵基保管室，点击左上「关闭」({:.0}, {:.0}) 返回编制菜单",
                            PT_CLOSE_BACK.x, PT_CLOSE_BACK.y
                        ),
                    );
                    driver.tap(PT_CLOSE_BACK, tap_hold).await?;
                    wait_until_state_changes(state).await?;
                } else if !showing_archive_contents {
                    on_progress("nav:切换为「灵基保管室 → 所持栏位」视图".to_owned(), 2);
                    log_info(
                        "nav",
                        format!(
                            "灵基保管室当前为所持视图，点击右上「保管室→所持」({:.0}, {:.0}) 切换查看保管室真实内容",
                            PT_SA_SHOW_ARCHIVE_BTN.x, PT_SA_SHOW_ARCHIVE_BTN.y
                        ),
                    );
                    driver.tap(PT_SA_SHOW_ARCHIVE_BTN, tap_hold).await?;
                    wait_until_state_changes(state).await?;
                } else if active_tab != target_tab {
                    on_progress(format!("nav:保管室切换页签 -> tab#{target_tab}"), 2);
                    log_info(
                        "nav",
                        format!(
                            "灵基保管室切换页签 tab#{active_tab} -> tab#{target_tab}，点击 ({:.0}, {:.0})",
                            PT_TAB_CENTERS[target_tab].x, PT_TAB_CENTERS[target_tab].y
                        ),
                    );
                    driver.tap(PT_TAB_CENTERS[target_tab], tap_hold).await?;
                    wait_until_state_changes(state).await?;
                } else {
                    let is_empty = archive_current == Some(0);
                    log_info(
                        "nav",
                        format!(
                            "已就绪：灵基保管室 tab#{active_tab} (空间={:?}/{:?} empty={is_empty})",
                            archive_current, archive_capacity
                        ),
                    );
                    return Ok(if is_empty {
                        NavOutcome::ReadyEmpty
                    } else {
                        NavOutcome::Ready
                    });
                }
            }
            FgoUiScreenState::LoadingTransition => {
                loading_waits += 1;
                if loading_waits > 5 {
                    log_warn("nav", "持续检测到黑屏/加载过渡画面，停止导航（不扫描）");
                    return Ok(NavOutcome::NotReached);
                }
                on_progress("nav:等待场景切换动画完成".to_owned(), 1);
                log_info(
                    "nav",
                    format!("检测到场景加载/黑屏过渡，等待稳定 ({loading_waits}/5)"),
                );
                if wait_for_settle {
                    tokio::time::sleep(Duration::from_millis(450)).await;
                }
            }
            FgoUiScreenState::HubWithMenuButton => {
                on_progress("nav:点击右下角「菜单」打开导航栏".to_owned(), 1);
                log_info(
                    "nav",
                    format!(
                        "位于主界面/功能页，点击右下角「菜单」({:.0}, {:.0}) 展开底部导航",
                        PT_BOTTOM_RIGHT_MENU.x, PT_BOTTOM_RIGHT_MENU.y
                    ),
                );
                driver.tap(PT_BOTTOM_RIGHT_MENU, tap_hold).await?;
                wait_until_state_changes(state).await?;
            }
            FgoUiScreenState::MenuDockOpen {
                formation_x,
                formation_y,
            } => {
                let pt = LogicalPoint::new(formation_x as f32, formation_y as f32);
                on_progress("nav:点击底部菜单「编队」进入编制界面".to_owned(), 2);
                log_info(
                    "nav",
                    format!(
                        "底部菜单已展开，点击「编队」({formation_x}, {formation_y}) 进入编制菜单"
                    ),
                );
                driver.tap(pt, tap_hold).await?;
                wait_until_state_changes(state).await?;
            }
            FgoUiScreenState::ModalWithTopRightClose => {
                // FGO CN chains multiple announcement pages: each `X` tap reveals the next one,
                // so allow up to 8 consecutive close taps and NEVER interleave back-button taps
                // between them (that is what caused the rc.20 close/back ping-pong loop).
                if close_taps >= 8 {
                    log_warn(
                        "nav",
                        "连续 8 次点击右上角「关闭」后仍有弹层，停止导航（不扫描）",
                    );
                    return Ok(NavOutcome::NotReached);
                }
                close_taps += 1;
                on_progress(format!("nav:关闭全屏弹层 ({close_taps}/8)"), 1);
                log_info(
                    "nav",
                    format!(
                        "检测到全屏弹层（如游戏公告），点击右上角「关闭」({:.0}, {:.0}) ({close_taps}/8)",
                        PT_TOP_RIGHT_CLOSE.x, PT_TOP_RIGHT_CLOSE.y
                    ),
                );
                driver.tap(PT_TOP_RIGHT_CLOSE, tap_hold).await?;
                wait_until_state_changes(state).await?;
            }
            // `灵基变还` looks like a warehouse but a card tap there selects it for sale: only ever
            // tap its top-left `关闭`, exactly like any other sub-page.
            FgoUiScreenState::SubPageWithBackButton | FgoUiScreenState::ReturnShop => {
                if back_taps < 4 {
                    back_taps += 1;
                    on_progress(format!("nav:返回上级界面 ({back_taps}/4)"), 1);
                    log_info(
                        "nav",
                        format!(
                            "位于非仓库子界面，点击左上角「关闭/返回」({:.0}, {:.0}) 退回上级 ({back_taps}/4)",
                            PT_CLOSE_BACK.x, PT_CLOSE_BACK.y
                        ),
                    );
                    driver.tap(PT_CLOSE_BACK, tap_hold).await?;
                    wait_until_state_changes(state).await?;
                } else if wait_for_settle && *ai_budget > 0 {
                    let goal = format!(
                        "从当前子界面安全返回并导航至 FGO {} 的 {} 页签",
                        if want_sa {
                            "灵基保管室"
                        } else {
                            "灵基一览"
                        },
                        asset_category
                    );
                    if execute_bounded_ai_recovery(
                        driver,
                        data_root,
                        ai_budget,
                        &norm,
                        AiRecoveryScope::Navigation,
                        state,
                        &goal,
                        "连续点击左上角返回 4 次后仍位于子界面",
                        wait_for_settle,
                    )
                    .await?
                    {
                        continue;
                    }
                    return Ok(NavOutcome::NotReached);
                } else {
                    log_warn(
                        "nav",
                        "连续返回 4 次后仍未到达编制/主界面，停止导航（不扫描）",
                    );
                    return Ok(NavOutcome::NotReached);
                }
            }
            FgoUiScreenState::Unknown => {
                // `Unknown` can be a transient frame (scene fade-in right after tapping into the
                // warehouse). Re-capture a few times before concluding the screen is truly unknown.
                if wait_for_settle && unknown_rechecks < 3 {
                    unknown_rechecks += 1;
                    log_info(
                        "nav",
                        format!("画面暂未识别 (Unknown)，等待稳定后复核 ({unknown_rechecks}/3)"),
                    );
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                if wait_for_settle && *ai_budget > 0 {
                    let goal = format!(
                        "导航至 FGO {} 的 {} 页签（若存在公告/活动弹窗请先安全关闭，或在主界面点击右下角菜单进入编队）",
                        if want_sa {
                            "灵基保管室"
                        } else {
                            "灵基一览"
                        },
                        asset_category
                    );
                    if execute_bounded_ai_recovery(
                        driver,
                        data_root,
                        ai_budget,
                        &norm,
                        AiRecoveryScope::Navigation,
                        state,
                        &goal,
                        "本地规则未识别到标准 FGO 导航入口 (Unknown)",
                        wait_for_settle,
                    )
                    .await?
                    {
                        continue;
                    }
                }
                log_warn(
                    "nav",
                    "未识别到标准 FGO 编制/仓库/菜单界面 (Unknown)，停止导航且不扫描（请手动进入灵基一览后重试）",
                );
                // Unknown screen (e.g. battle or synthetic test grid): do not tap blindly, and
                // never fall through to scanning an unrecognized screen.
                return Ok(NavOutcome::NotReached);
            }
        }
    }
    log_warn("nav", "导航步数用尽仍未到达目标仓库页，停止导航（不扫描）");
    Ok(NavOutcome::NotReached)
}

/// Best-effort evidence dump for the in-game filter automation: saves the normalized modal frame
/// as `<data_root>/filter_debug/<epoch_ms>_<tag>.png` plus a sibling `.txt` with probe values, and
/// keeps only the 12 most recent PNG/TXT pairs (ordered by file modification time). Never fails the scan.
fn dump_filter_debug_frame(data_root: &Path, tag: &str, frame: &RgbaFrame, note: &str) {
    let dir = data_root.join("filter_debug");
    let stem = format!("{}_{}", now_epoch_ms(), tag);
    let png = dir.join(format!("{stem}.png"));
    if write_parent_dir(&png).is_err() || encode_rgba_to_png(frame, &png).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join(format!("{stem}.txt")), note);
    // Retention: keep newest 12 pairs. Sort by mtime (stable name tie-break) so two dumps written in
    // the same millisecond are never mis-ordered, and delete each PNG together with its TXT.
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = match std::fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) != Some("png") {
                    return None;
                }
                let mt = e.metadata().and_then(|m| m.modified()).ok()?;
                Some((mt, p))
            })
            .collect(),
        Err(_) => return,
    };
    files.sort();
    if files.len() <= 12 {
        return;
    }
    for (_, old_png) in &files[..files.len() - 12] {
        let _ = std::fs::remove_file(old_png.with_extension("txt"));
        let _ = std::fs::remove_file(old_png);
    }
}

/// Automatically applies FGO CN's in-game `筛选 → 种类：仅从者` filter (`从者=白选中, 经验值=蓝, 芙芙=蓝`).
async fn apply_servant_only_in_game_filter<F>(
    driver: &dyn DeviceDriver,
    data_root: &Path,
    ai_budget: &mut u32,
    wait_for_settle: bool,
    cancel_rx: Option<&watch::Receiver<bool>>,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(String, u8),
{
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let tap_hold = Duration::from_millis(60);
    let capture_norm = || async {
        let frame = driver.capture_rgba_frame().await?;
        let cal = ViewportCalibrator::calibrate_frame(&frame)?;
        let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
        Ok::<RgbaFrame, anyhow::Error>(norm)
    };

    let init = capture_norm().await?;
    let init_state = detect_fgo_screen_state(&init.data, init.width, init.height);
    if !matches!(
        init_state,
        FgoUiScreenState::Inventory { .. } | FgoUiScreenState::SecondArchive { .. }
    ) {
        log_error(
            "filter",
            format!("已要求游戏内筛选，但当前画面不是仓库列表 ({init_state:?})；中止本阶段（未扫描、未写入账本）"),
        );
        anyhow::bail!("in-game filter requested on a non-warehouse screen ({init_state:?})");
    }

    on_progress("filter:打开游戏内「筛选」并设为仅从者".to_owned(), 3);
    let mut opened = false;
    for open_try in 0..2u32 {
        log_info(
            "filter",
            format!(
                "点击「筛选」({:.0}, {:.0}) 打开筛选设定弹窗 (尝试 {}/2)",
                PT_FILTER_OPEN.x,
                PT_FILTER_OPEN.y,
                open_try + 1
            ),
        );
        driver.tap(PT_FILTER_OPEN, tap_hold).await?;
        // Poll up to 2.4s (11 × 220ms) for FGO CN's FilterDialog fade-in animation to complete
        let max_polls = if wait_for_settle { 11u32 } else { 1u32 };
        let mut last_state = init_state;
        for _ in 0..max_polls {
            if is_cancelled() {
                anyhow::bail!("filter cancelled by stop/panic-stop");
            }
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(220)).await;
            }
            let probe = capture_norm().await?;
            last_state = detect_fgo_screen_state(&probe.data, probe.width, probe.height);
            if matches!(last_state, FgoUiScreenState::FilterDialog) {
                opened = true;
                if wait_for_settle {
                    // Let the fade-in animation finish; the settled frame is captured below.
                    tokio::time::sleep(Duration::from_millis(220)).await;
                }
                break;
            }
        }
        if opened {
            break;
        }
        log_warn(
            "filter",
            format!(
                "点击筛选第 {} 次等待 2.4s 后仍未检测到 FilterDialog（当前={last_state:?}）",
                open_try + 1
            ),
        );
    }
    if !opened {
        log_error(
            "filter",
            "未能打开筛选设定弹窗；中止本阶段（未应用筛选、未扫描、未写入账本）",
        );
        anyhow::bail!("in-game filter dialog did not open");
    }

    // NOTE: do NOT pre-scroll after opening. On live 2026-12-15 frames the dialog opens with the
    // `种类` row already visible; the old unconditional `1706,340 -> 1706,392` thumb drag pushed
    // it straight out of view (rc.20 field log 17:12:40).

    // `种类` row visibility check + scroll-to-row, calibrated on live 2026-12-15 frames:
    // - The dialog opens at the TOP of the effect-checkbox list (`攻击力提升…`), with the
    //   `种类（从者/经验值/芙芙）` row ABOVE it (`y ≈ 320..400`) and fully visible at open time
    //   (thumb ≈ 395, list track ≈ 145..530 for its 2-step thumb).
    // - The full-height button band is `>= 64px` tall; interior drags move the thumb only ~24px
    //   per 300px drag (rubber-band), so scrolling MUST be driven by measured thumb deltas,
    //   not fixed interior drags.
    // A located `种类` row counts as ready only when all three kind buttons sample as white/blue.
    let row_ready_at = |frame: &RgbaFrame, ky: f32| -> bool {
        (280.0..=780.0).contains(&ky)
            && sample_filter_button_state(frame, LogicalPoint::new(PT_FILTER_KIND_SERVANT.x, ky))
                .0
                .is_some()
            && sample_filter_button_state(frame, LogicalPoint::new(PT_FILTER_KIND_EXP.x, ky))
                .0
                .is_some()
            && sample_filter_button_state(frame, LogicalPoint::new(PT_FILTER_KIND_FOU.x, ky))
                .0
                .is_some()
    };

    // Step 1: check whether the row is already visible; do NOT scroll when it is.
    let mut scrolled = capture_norm().await?;
    let mut after_thumb = estimate_scrollbar_thumb_y_in_range(
        &scrolled.data,
        scrolled.width,
        scrolled.height,
        1706,
        145,
        885,
    );
    let mut kind_y = find_filter_kind_row_y(&scrolled.data, scrolled.width, scrolled.height);
    let mut row_ready = kind_y.is_some_and(|ky| row_ready_at(&scrolled, ky));
    log_info(
        "filter",
        format!(
            "打开后直接检测: thumb={after_thumb:?} kind_y={:?} ready={row_ready}",
            kind_y.map(|y| y.round())
        ),
    );

    // Step 2: if not visible, step the modal CONTENT (not the scrollbar thumb) in small measured
    // drags and re-detect after every step.
    // Field-measured 2026-12-15 (rc.21, 灵基保管室): the dialog may open at the list top
    // (`稀有度` / `职阶`, thumb ≈ 205) and a thumb drag only ever lands on either end (205 or 480),
    // skipping the `种类` row that sits between them (found at thumb ≈ 376..392). A 250px
    // hold-terminated content drag moves the list ≈ 190px (thumb ≈ +16) with no inertia.
    if !row_ready {
        dump_filter_debug_frame(
            data_root,
            "initial",
            &scrolled,
            &format!(
                "thumb={after_thumb:?} kind_y={:?} ready=false",
                kind_y.map(|y| y.round())
            ),
        );
        const KIND_THUMB_CENTER: f32 = 384.0;
        let mut go_down = after_thumb.is_none_or(|ty| ty < KIND_THUMB_CENTER);
        let mut reversed = false;
        let mut prev_thumb = after_thumb;
        for round in 0..MAX_FILTER_SCROLL_ROUNDS {
            if is_cancelled() {
                anyhow::bail!("filter cancelled by stop/panic-stop");
            }
            log_info(
                "filter",
                format!(
                    "第 {}/{} 轮在弹窗内容区拖动 (方向={})",
                    round + 1,
                    MAX_FILTER_SCROLL_ROUNDS,
                    if go_down { "向下" } else { "向上" }
                ),
            );
            let (drag_from, drag_to) = if go_down {
                (760.0, 510.0)
            } else {
                (510.0, 760.0)
            };
            driver
                .swipe(
                    LogicalPoint::new(960.0, drag_from),
                    LogicalPoint::new(960.0, drag_to),
                    SwipeOptions {
                        duration_ms: 360,
                        end_hold_ms: 180,
                        steps: 16,
                    },
                )
                .await?;
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(450)).await;
            }
            scrolled = capture_norm().await?;
            after_thumb = estimate_scrollbar_thumb_y_in_range(
                &scrolled.data,
                scrolled.width,
                scrolled.height,
                1706,
                145,
                885,
            );
            kind_y = find_filter_kind_row_y(&scrolled.data, scrolled.width, scrolled.height);
            row_ready = kind_y.is_some_and(|ky| row_ready_at(&scrolled, ky));
            log_info(
                "filter",
                format!(
                    "第 {}/{} 轮后: thumb={after_thumb:?} kind_y={:?} ready={row_ready}",
                    round + 1,
                    MAX_FILTER_SCROLL_ROUNDS,
                    kind_y.map(|y| y.round())
                ),
            );
            if row_ready {
                break;
            }
            dump_filter_debug_frame(
                data_root,
                &format!("scroll_round{}", round + 1),
                &scrolled,
                &format!(
                    "thumb={after_thumb:?} kind_y={:?} ready=false",
                    kind_y.map(|y| y.round())
                ),
            );
            // An unmoved thumb means the list hit that end: reverse once, then give up.
            let moved = match (prev_thumb, after_thumb) {
                (Some(before), Some(now)) => (before - now).abs() > 3.0,
                _ => true,
            };
            prev_thumb = after_thumb;
            if moved {
                continue;
            }
            if reversed {
                break;
            }
            reversed = true;
            go_down = !go_down;
            log_warn(
                "filter",
                format!(
                    "弹窗列表已到{}端仍未见到「种类」行，反向继续",
                    if go_down { "上" } else { "下" }
                ),
            );
        }
    }

    // The `种类` row must be located on screen before anything is toggled: never tap a guessed `y`.
    if !row_ready && wait_for_settle && *ai_budget > 0 {
        let recovered = execute_bounded_ai_recovery(
            driver,
            data_root,
            ai_budget,
            &scrolled,
            AiRecoveryScope::FilterDialog,
            FgoUiScreenState::FilterDialog,
            "在筛选设定弹窗中滑动使「种类（从者 / 经验值 / 芙芙）」三个按钮居中可见",
            &format!("规则滚动后 thumb={after_thumb:?} 仍未定位到「种类」行",),
            wait_for_settle,
        )
        .await?;
        if recovered {
            scrolled = capture_norm().await?;
            kind_y = find_filter_kind_row_y(&scrolled.data, scrolled.width, scrolled.height);
            row_ready = kind_y.is_some_and(|ky| row_ready_at(&scrolled, ky));
            log_info(
                "filter",
                format!(
                    "AI 纠偏后重检: kind_y={:?} ready={row_ready}",
                    kind_y.map(|y| y.round())
                ),
            );
        }
    }
    if !row_ready {
        dump_filter_debug_frame(
            data_root,
            "kind_not_found",
            &scrolled,
            &format!("thumb={after_thumb:?} kind_y={kind_y:?} ready=false"),
        );
        log_error(
            "filter",
            "筛选设定弹窗内未能定位「种类」行，已点击「取消」并中止本阶段（未应用筛选、未扫描、未写入账本）",
        );
        driver.tap(PT_FILTER_CANCEL, tap_hold).await?;
        anyhow::bail!(
            "in-game filter could not locate the `种类` row; stage aborted without scanning"
        );
    }
    let Some(kind_y) = kind_y else {
        unreachable!("row_ready implies a located `种类` row");
    };
    let pt_svt = LogicalPoint::new(PT_FILTER_KIND_SERVANT.x, kind_y);
    let pt_exp = LogicalPoint::new(PT_FILTER_KIND_EXP.x, kind_y);
    let pt_fou = LogicalPoint::new(PT_FILTER_KIND_FOU.x, kind_y);

    let (svt_sel, svt_rgb) = sample_filter_button_state(&scrolled, pt_svt);
    let (exp_sel, exp_rgb) = sample_filter_button_state(&scrolled, pt_exp);
    let (fou_sel, fou_rgb) = sample_filter_button_state(&scrolled, pt_fou);
    log_info(
        "filter",
        format!(
            "种类行采样 (thumb={:?} kind_y={kind_y:.1}): 从者={svt_sel:?} rgb={svt_rgb:?} · 经验值={exp_sel:?} rgb={exp_rgb:?} · 芙芙={fou_sel:?} rgb={fou_rgb:?}",
            after_thumb
        ),
    );

    // `row_ready` guarantees all three kind buttons sampled as white/blue above.
    let (Some(svt_on), Some(exp_on), Some(fou_on)) = (svt_sel, exp_sel, fou_sel) else {
        dump_filter_debug_frame(
            data_root,
            "kind_unsampled",
            &scrolled,
            &format!("kind_y={kind_y:.1} svt={svt_rgb:?} exp={exp_rgb:?} fou={fou_rgb:?}"),
        );
        log_error(
            "filter",
            "「种类」行按钮颜色未全部匹配白/蓝；已点击「取消」并中止本阶段（未应用筛选、未扫描、未写入账本）",
        );
        driver.tap(PT_FILTER_CANCEL, tap_hold).await?;
        anyhow::bail!(
            "in-game filter `种类` buttons not all recognized; stage aborted without scanning"
        );
    };
    if !svt_on {
        log_info(
            "filter",
            format!("勾选「从者」 ({:.0}, {:.0})", pt_svt.x, pt_svt.y),
        );
        driver.tap(pt_svt, tap_hold).await?;
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    if exp_on {
        log_info(
            "filter",
            format!("取消勾选「经验值」 ({:.0}, {:.0})", pt_exp.x, pt_exp.y),
        );
        driver.tap(pt_exp, tap_hold).await?;
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    if fou_on {
        log_info(
            "filter",
            format!("取消勾选「芙芙」 ({:.0}, {:.0})", pt_fou.x, pt_fou.y),
        );
        driver.tap(pt_fou, tap_hold).await?;
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(240)).await;
        }
    }
    if wait_for_settle {
        let verify_frame = capture_norm().await?;
        let (v1, _) = sample_filter_button_state(&verify_frame, pt_svt);
        let (v2, _) = sample_filter_button_state(&verify_frame, pt_exp);
        let (v3, _) = sample_filter_button_state(&verify_frame, pt_fou);
        log_info(
            "filter",
            format!("筛选点击后校验: 从者={v1:?} · 经验值={v2:?} · 芙芙={v3:?}"),
        );
        if v1 != Some(true) || v2 != Some(false) || v3 != Some(false) {
            log_error(
                "filter",
                "筛选勾选后校验未得到「从者=选中, 经验值/芙芙=未选」；已点击「取消」并中止本阶段（未扫描、未写入账本）",
            );
            driver.tap(PT_FILTER_CANCEL, tap_hold).await?;
            anyhow::bail!("in-game filter verification failed; stage aborted without scanning");
        }
    }
    log_info(
        "filter",
        format!(
            "点击筛选「决定」({:.0}, {:.0}) 生效并关闭弹窗",
            PT_FILTER_CONFIRM.x, PT_FILTER_CONFIRM.y
        ),
    );
    driver.tap(PT_FILTER_CONFIRM, tap_hold).await?;

    // Poll up to 2.0s for FilterDialog fade-out animation to finish cleanly
    let close_polls = if wait_for_settle { 9u32 } else { 1u32 };
    let mut still_open = false;
    for _ in 0..close_polls {
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(220)).await;
        }
        let verify_closed = capture_norm().await?;
        still_open = matches!(
            detect_fgo_screen_state(
                &verify_closed.data,
                verify_closed.width,
                verify_closed.height
            ),
            FgoUiScreenState::FilterDialog
        );
        if !still_open {
            break;
        }
    }
    if still_open {
        log_warn(
            "filter",
            "筛选弹窗仍未关闭，再次点击「取消」(1229, 951) 强制收起",
        );
        driver.tap(PT_FILTER_CANCEL, tap_hold).await?;
        if wait_for_settle {
            tokio::time::sleep(Duration::from_millis(800)).await;
        }
    }
    Ok(())
}

/// RPC helper for `device.scroll_to_top`.
pub async fn scroll_device_to_top(params: &DeviceScrollTopParams) -> Result<DeviceScrollTopResult> {
    let opened = open_live_driver(&params.device_uri).await?;
    let (already_at_top, actions_performed, final_thumb_y) =
        scroll_list_to_top(opened.driver.as_ref(), true, None).await?;
    Ok(DeviceScrollTopResult {
        device_uri: params.device_uri.clone(),
        transport: opened.transport,
        already_at_top,
        actions_performed,
        final_thumb_y,
    })
}

/// Runs a read-only single-page or multi-page auto-scrolling FGO Box inventory scan against a live
/// device, deduplicates overlapping rows via `ScrollDeduplicator`, commits the snapshot to
/// `core-ledger` SQLite, streams per-page live preview snapshots, and optionally writes JSON + CSV.
pub async fn scan_live_inventory<F, P>(
    params: &InventoryScanParams,
    ledger: &LedgerStore,
    cancel_rx: Option<watch::Receiver<bool>>,
    on_progress: F,
    on_page_preview: P,
) -> Result<InventoryScanResult>
where
    F: FnMut(String, u8),
    P: FnMut(VisionInspectResult),
{
    let opened = open_live_driver(&params.device_uri).await?;
    let loaded_pack = match &params.pack_path {
        Some(p) => Some(LoadedFeaturePack::load_cached(Path::new(p))?),
        None => auto_discover_default_ephpack()
            .as_deref()
            .and_then(|p| LoadedFeaturePack::load_cached(p).ok()),
    };

    scan_inventory_with_driver(
        opened.driver.as_ref(),
        opened.transport,
        loaded_pack.as_deref(),
        params,
        ledger,
        cancel_rx,
        true,
        on_progress,
        on_page_preview,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn scan_inventory_with_driver<F, P>(
    driver: &dyn DeviceDriver,
    transport: String,
    loaded_pack: Option<&LoadedFeaturePack>,
    params: &InventoryScanParams,
    ledger: &LedgerStore,
    cancel_rx: Option<watch::Receiver<bool>>,
    wait_for_settle: bool,
    mut on_progress: F,
    mut on_page_preview: P,
) -> Result<InventoryScanResult>
where
    F: FnMut(String, u8),
    P: FnMut(VisionInspectResult),
{
    let started = Instant::now();
    let mut effective_max_pages = if params.single_page {
        1
    } else {
        compute_dynamic_scan_max_pages(
            6,
            None,
            (params.max_pages > 0).then_some(params.max_pages),
            params.fallback_capacity_limit,
            params.overflow_allowance,
            params.safety_margin_pages,
        )
    };
    let mut header_current_count: Option<u32> = None;
    let mut header_capacity_limit: Option<u32> = None;
    let skip_materials_for_servant = params.skip_materials && params.asset_category == "servant";

    let is_cancelled = || cancel_rx.as_ref().is_some_and(|rx| *rx.borrow());

    let mut dedup: ScrollDeduplicator<InspectedCellSummary> = ScrollDeduplicator::new();
    let mut pages_scanned = 0u32;
    let mut first_overlay: Option<RgbaFrame> = None;
    let mut prev_page_norm: Option<RgbaFrame> = None;
    let mut prev_thumb_y: Option<f32> = None;
    let mut prev_live_preview_file: Option<PathBuf> = None;
    let mut consecutive_unmoved_pages = 0u32;
    let mut reached_pixel_end = false;
    let mut total_servants_seen = 0usize;
    let mut consecutive_zero_servant_pages = 0u32;
    let pack_label = loaded_pack.map(|p| format!("{} ({})", p.pack_version, p.path.display()));
    let preview_dir = ledger.data_root().join("live_preview");
    let icon_cache_dir = loaded_pack
        .and_then(|pack| pack.ensure_thumb_cache(&ledger.data_root().join("icon_cache")));

    // 1. Automatic container navigation (`灵基一览` <-> `灵基保管室`) and Tab switching (`从者`/`礼装`/`纹章`)
    log_info(
        "scan",
        format!(
            "开始仓库盘点: device={} container={} category={} single_page={} auto_nav={} filter={} skip_materials={} transport={}",
            params.device_uri,
            params.container_id,
            params.asset_category,
            params.single_page,
            params.auto_navigate,
            params.apply_in_game_filter,
            params.skip_materials,
            transport
        ),
    );
    let mut ai_budget = if wait_for_settle {
        configured_ai_recovery_budget(ledger.data_root())
    } else {
        0
    };
    let mut container_known_empty = false;
    if params.auto_navigate {
        match ensure_target_container_and_tab(
            driver,
            ledger.data_root(),
            &mut ai_budget,
            &params.container_id,
            &params.asset_category,
            wait_for_settle,
            cancel_rx.as_ref(),
            &mut on_progress,
        )
        .await?
        {
            NavOutcome::ReadyEmpty => {
                container_known_empty = true;
                log_info("scan", "目标仓库识别为空 (0/300)，无需翻页直接完成");
            }
            NavOutcome::Ready => {}
            NavOutcome::NotReached => {
                // Fail-closed: never segment / swipe / commit a ledger snapshot on an
                // unrecognized screen (e.g. `游戏公告`, battle, shop).
                log_error(
                    "scan",
                    "未能自动导航到目标仓库页，已中止本次盘点（未扫描、未写入账本）；请手动进入灵基一览/灵基保管室后重试",
                );
                on_progress("nav:failed_not_reached".to_owned(), 2);
                anyhow::bail!(
                    "auto-navigation did not reach the target warehouse screen ({}/{})",
                    params.container_id,
                    params.asset_category
                );
            }
        }
    }

    // 2. Optional in-game `筛选 → 种类：仅从者` filter automation
    if !container_known_empty && params.apply_in_game_filter && params.asset_category == "servant" {
        apply_servant_only_in_game_filter(
            driver,
            ledger.data_root(),
            &mut ai_budget,
            wait_for_settle,
            cancel_rx.as_ref(),
            &mut on_progress,
        )
        .await?;
    }

    // 2b. Fault-tolerant pre-check: stages that expect the FULL list (no in-game filter requested)
    // must not run under a leftover `筛选` condition, which silently truncates the list.
    // The check runs inside the page loop on the frame it already captures for page 1, so the
    // common "no filter" path costs no extra capture.

    // 3. Before a full multi-page scan, automatically reset the scrollbar to the very top so every
    // scan starts cleanly from Row 0 regardless of where the user or an earlier scan stopped.
    if !params.single_page && !container_known_empty {
        on_progress(
            format!(
                "resetting_top:{}:{}",
                params.container_id, params.asset_category
            ),
            4,
        );
        let _ = scroll_list_to_top(driver, wait_for_settle, cancel_rx.as_ref()).await?;
    }

    let mut page_idx = 0u32;
    let mut filter_precheck_pending =
        !container_known_empty && !params.apply_in_game_filter && !params.single_page;
    let mut filter_dismiss_retries = 0u32;
    let mut loading_wait_retries = 0u32;
    let mut page_anomaly_retries = 0u32;
    while !container_known_empty && page_idx < effective_max_pages {
        if is_cancelled() {
            anyhow::bail!("inventory scan cancelled by stop/panic-stop");
        }

        let t_cap = Instant::now();
        let frame = driver.capture_rgba_frame().await?;
        let capture_ms = t_cap.elapsed().as_millis() as u64;
        let render_ov = page_idx == 0 && params.overlay_output_path.is_some();
        let analyzed =
            analyze_rgba_frame(&frame, loaded_pack, icon_cache_dir.as_deref(), render_ov)?;
        let screen_now = detect_fgo_screen_state(
            &analyzed.norm_frame.data,
            analyzed.norm_frame.width,
            analyzed.norm_frame.height,
        );

        // Automation owns the UI only when it navigated there itself; a manually driven scan just warns.
        if filter_precheck_pending
            && matches!(
                screen_now,
                FgoUiScreenState::Inventory { .. } | FgoUiScreenState::SecondArchive { .. }
            )
        {
            filter_precheck_pending = false;
            if ensure_in_game_filter_cleared(
                driver,
                &analyzed.norm_frame,
                wait_for_settle,
                params.auto_navigate,
                cancel_rx.as_ref(),
                &mut on_progress,
            )
            .await?
            {
                // The list was reloaded: scan the refreshed screen from page 1 again.
                continue;
            }
        }
        // Guard: if a LoadingTransition fade frame or unexpected FilterDialog covers the grid,
        // wait / dismiss and retry cleanly instead of scanning transition frames as `__unknown__`.
        let curr_screen = screen_now;
        if matches!(curr_screen, FgoUiScreenState::LoadingTransition) && loading_wait_retries < 6 {
            loading_wait_retries += 1;
            log_info(
                "scan",
                format!(
                    "第 {} 页检测到场景加载黑屏过渡，等待稳定后重截 ({loading_wait_retries}/6)",
                    page_idx + 1
                ),
            );
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(360)).await;
            }
            continue;
        }
        loading_wait_retries = 0;
        // Never scan (or swipe on) the return shop: its grid is a sell list, not a warehouse.
        if matches!(curr_screen, FgoUiScreenState::ReturnShop) {
            log_error(
                "scan",
                "当前画面是「灵基变还」售出页，拒绝盘点/滑动（未扫描、未写入账本）；请先关闭该页面",
            );
            anyhow::bail!("scan refused on the 灵基变还 return shop screen");
        }
        if matches!(curr_screen, FgoUiScreenState::FilterDialog) {
            filter_dismiss_retries += 1;
            if filter_dismiss_retries > 2 {
                if wait_for_settle
                    && ai_budget > 0
                    && execute_bounded_ai_recovery(
                        driver,
                        ledger.data_root(),
                        &mut ai_budget,
                        &analyzed.norm_frame,
                        AiRecoveryScope::ScanGuard,
                        curr_screen,
                        "关闭意外遮挡的筛选设定弹窗以恢复仓库列表盘点",
                        "连续 2 次点击取消 (1229, 951) 未能关闭筛选弹窗",
                        wait_for_settle,
                    )
                    .await?
                {
                    filter_dismiss_retries = 1;
                    continue;
                }
                log_warn(
                    "scan",
                    "筛选弹窗连续 2 次未能自动关闭，安全中止本次盘点（请先手动关闭弹窗）",
                );
                break;
            }
            log_warn(
                "scan",
                format!(
                    "第 {} 页检测到筛选弹窗遮挡画面，自动点击「取消」(1229, 951) 关闭并重截 ({}/2)",
                    page_idx + 1,
                    filter_dismiss_retries
                ),
            );
            driver
                .tap(PT_FILTER_CANCEL, Duration::from_millis(60))
                .await?;
            if wait_for_settle {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            continue;
        }
        filter_dismiss_retries = 0;
        // Mid-scan popup / Bilibili SDK / unexpected navigation watchdog (`FEAT-FGO-02`):
        // Requires 2 consecutive confirmations (~350ms apart) so transient 1-frame animations
        // never false-trigger, while persistent mid-scan overlays fail-closed without committing
        // a truncated/corrupted warehouse snapshot.
        if page_idx > 0 {
            let mid_state = detect_fgo_screen_state(
                &analyzed.norm_frame.data,
                analyzed.norm_frame.width,
                analyzed.norm_frame.height,
            );
            let is_mid_interruption = |st: FgoUiScreenState| {
                matches!(
                    st,
                    FgoUiScreenState::ModalWithTopRightClose
                        | FgoUiScreenState::FormationMenu
                        | FgoUiScreenState::HubWithMenuButton
                        | FgoUiScreenState::MenuDockOpen { .. }
                        | FgoUiScreenState::ReturnShop
                )
            };
            if is_mid_interruption(mid_state) {
                if wait_for_settle {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                }
                if let Ok(recheck_raw) = driver.capture_rgba_frame().await {
                    if let Ok(recheck_cal) = ViewportCalibrator::calibrate_frame(&recheck_raw) {
                        if let Ok(recheck_norm) = ViewportCalibrator::normalize_frame_to_1080p(
                            &recheck_raw,
                            &recheck_cal.transform,
                        ) {
                            let st2 = detect_fgo_screen_state(
                                &recheck_norm.data,
                                recheck_norm.width,
                                recheck_norm.height,
                            );
                            if is_mid_interruption(st2) {
                                log_error(
                                    "scan",
                                    format!(
                                        "第 {} 页盘点中途检测到非仓库/弹层中断（{mid_state:?} -> {st2:?}），按 fail-closed 安全中止且不写残缺快照",
                                        page_idx + 1
                                    ),
                                );
                                anyhow::bail!(
                                    "盘点中途被弹窗或界面跳转中断（{st2:?}），已安全中止且未写入残缺账本"
                                );
                            }
                        }
                    }
                }
            }
        }
        // An in-game filter that matches nothing replaces the grid with a centered
        // `没有符合设定条件的对象。` notice; record the stage as empty instead of segmenting the
        // bare background into phantom cells.
        if page_idx == 0
            && is_empty_list_notice(
                &analyzed.norm_frame.data,
                analyzed.norm_frame.width,
                analyzed.norm_frame.height,
            )
        {
            log_info(
                "scan",
                "列表显示「没有符合设定条件的对象。」，本阶段按 0 件记录（不切格、不识别）",
            );
            reached_pixel_end = true;
            break;
        }
        // Page-anomaly guard (`RC41-01`): a frame that cannot be a page of the warehouse list
        // (garbage grid, vanished or teleporting scrollbar — e.g. the emulator was touched, a card
        // detail screen opened, another app came to the front) is neither merged nor swiped on.
        // Re-capture for a while in case it is transient; if it persists, abort fail-closed so
        // nothing partial or polluted reaches the ledger.
        if !params.single_page {
            let guard_track_x = if matches!(screen_now, FgoUiScreenState::SecondArchive { .. }) {
                SCROLLBAR_TRACK_X_SECOND_ARCHIVE as u32
            } else {
                SCROLLBAR_TRACK_X_INVENTORY as u32
            };
            let guard_thumb = estimate_scrollbar_thumb_y_at_x(
                &analyzed.norm_frame.data,
                analyzed.norm_frame.width,
                analyzed.norm_frame.height,
                guard_track_x,
            );
            // The servant `skip_materials` mode runs into the all-unknown EXP/Fou tail on purpose
            // (it has its own early stop), so recognition-based rules stay off there.
            if let Some(reason) = page_anomaly_reason(
                loaded_pack.is_some() && !skip_materials_for_servant,
                analyzed.cols,
                analyzed.matched_count,
                analyzed.unknown_count,
                prev_thumb_y,
                guard_thumb,
            ) {
                page_anomaly_retries += 1;
                if page_anomaly_retries > MAX_PAGE_ANOMALY_RETRIES {
                    log_error(
                        "scan",
                        format!(
                            "第 {} 页起画面持续异常（{reason}），已重截 {MAX_PAGE_ANOMALY_RETRIES} 次仍未恢复；安全中止本阶段，未写入账本（请确认模拟器/游戏停在列表页且未被操作后重试）",
                            page_idx + 1
                        ),
                    );
                    on_progress("scan:anomaly_abort".to_owned(), 95);
                    anyhow::bail!(
                        "scan aborted: persistent anomalous frames ({reason}); snapshot not committed"
                    );
                }
                log_warn(
                    "scan",
                    format!(
                        "第 {} 页画面异常（{reason}），不合并、不滑动，等待后重截 ({page_anomaly_retries}/{MAX_PAGE_ANOMALY_RETRIES})",
                        page_idx + 1
                    ),
                );
                if wait_for_settle {
                    tokio::time::sleep(Duration::from_millis(PAGE_ANOMALY_RETRY_DELAY_MS)).await;
                }
                continue;
            }
            page_anomaly_retries = 0;
        }
        if page_idx == 0 {
            first_overlay = analyzed.overlay_frame;
            // Live-calibrate dynamic page ceiling from actual active tab `current / capacity_limit`
            // (adapts automatically to anniversary capacity expansions & Second Archive Mana Prism expansions).
            let preferred_tab = match params.asset_category.as_str() {
                "craft_essence" | "ce_exp" => Some(1),
                "command_code" => Some(2),
                _ => Some(0),
            };
            let live_cap = if params.auto_detect_capacity {
                detect_active_tab_capacity(
                    &analyzed.norm_frame.data,
                    analyzed.norm_frame.width,
                    analyzed.norm_frame.height,
                    preferred_tab,
                )
            } else {
                None
            };
            header_current_count = live_cap.map(|r| r.current_count);
            header_capacity_limit = live_cap.map(|r| r.capacity_limit);
            if !params.single_page {
                effective_max_pages = compute_dynamic_scan_max_pages(
                    analyzed.cols.max(5),
                    live_cap,
                    (params.max_pages > 0).then_some(params.max_pages),
                    params.fallback_capacity_limit,
                    params.overflow_allowance,
                    params.safety_margin_pages,
                );
            }
            log_info(
                "scan",
                format!(
                    "首页容量标定: 网格={}x{} · 实时容量={:?}/{:?} · 动态最大页数={}",
                    analyzed.cols,
                    analyzed.rows,
                    header_current_count,
                    header_capacity_limit,
                    effective_max_pages
                ),
            );
        }
        pages_scanned += 1;

        // Measure real-time scrollbar thumb progress (0%..100%) using Inventory (x=1857) or Second Archive (x=1522)
        let is_sa_screen = matches!(
            detect_fgo_screen_state(
                &analyzed.norm_frame.data,
                analyzed.norm_frame.width,
                analyzed.norm_frame.height
            ),
            FgoUiScreenState::SecondArchive { .. }
        );
        let active_vp = if is_sa_screen {
            FGO_SECOND_ARCHIVE_VIEWPORT
        } else {
            FGO_GRID_VIEWPORT
        };
        let active_track_x = if is_sa_screen {
            SCROLLBAR_TRACK_X_SECOND_ARCHIVE as u32
        } else {
            SCROLLBAR_TRACK_X_INVENTORY as u32
        };
        let curr_thumb_y = estimate_scrollbar_thumb_y_at_x(
            &analyzed.norm_frame.data,
            analyzed.norm_frame.width,
            analyzed.norm_frame.height,
            active_track_x,
        );
        let (scroll_pct_display, progress_pct) = if params.single_page {
            (100u8, 60u8)
        } else if let Some(ty) = curr_thumb_y {
            let ratio = ((ty - 265.0) / (1010.0 - 265.0)).clamp(0.0, 1.0);
            let disp = (ratio * 100.0).round() as u8;
            let bar = (5.0 + ratio * 87.0).round().clamp(5.0, 92.0) as u8;
            (disp, bar)
        } else {
            let fallback = (((page_idx + 1) * 90) / effective_max_pages.max(1)).clamp(5, 90) as u8;
            (fallback, fallback)
        };
        let cap_hint = match (header_current_count, header_capacity_limit) {
            (Some(cur), Some(cap)) => format!(" · 容量 {cur}/{cap}"),
            _ => String::new(),
        };
        on_progress(
            if params.single_page {
                format!(
                    "scanning:{}:{} 单页盘点{cap_hint}",
                    params.container_id, params.asset_category
                )
            } else {
                format!(
                    "scanning:{}:{} 第 {} 页 · 滚动进度 {}%{cap_hint}（自动触底停止）",
                    params.container_id,
                    params.asset_category,
                    page_idx + 1,
                    scroll_pct_display
                )
            },
            progress_pct,
        );

        // Write normalized live preview PNG and stream page inspection snapshot to subscribers
        let live_preview_path = {
            let p = preview_dir.join(format!("scan_{}_{}.png", now_epoch_ms(), page_idx));
            if write_parent_dir(&p).is_ok() && encode_rgba_to_png(&analyzed.norm_frame, &p).is_ok()
            {
                if let Some(old) = prev_live_preview_file.replace(p.clone()) {
                    let _ = std::fs::remove_file(old);
                }
                Some(p.to_string_lossy().into_owned())
            } else {
                None
            }
        };
        on_page_preview(VisionInspectResult {
            source: params.device_uri.clone(),
            transport: transport.clone(),
            width: analyzed.norm_frame.width,
            height: analyzed.norm_frame.height,
            layout: analyzed.layout.to_owned(),
            capture_ms,
            vision_ms: analyzed.vision_ms,
            cols: analyzed.cols,
            rows: analyzed.rows,
            dropped_partial_rows: analyzed.dropped_partial_rows,
            pack_loaded: pack_label.clone(),
            matched_count: analyzed.matched_count,
            unknown_count: analyzed.unknown_count,
            locked_count: analyzed.locked_count,
            screen_state: Some(analyzed.screen_state_label.clone()),
            header_current_count: analyzed.header_current_count,
            header_capacity_limit: analyzed.header_capacity_limit,
            overlay_output_path: live_preview_path,
            cells: analyzed.cells.clone(),
        });

        // Viewport-scoped pixel & scrollbar-thumb bottom-of-list check:
        // Uses `channel_tolerance = 18` inside `FGO_GRID_VIEWPORT` (ignoring FGO's floating
        // background light particles / gold star shimmer) paired with scrollbar thumb stability
        // (`|dy| <= 4px`), stopping reliably within 2 swipes once the true bottom is reached.
        let mut viewport_clearly_moved = page_idx == 0;
        let mut last_vp_diff = 1.0f32;
        if let Some(ref prev_norm) = prev_page_norm {
            let vp_diff = viewport_diff_ratio(
                &prev_norm.data,
                &analyzed.norm_frame.data,
                analyzed.norm_frame.width,
                analyzed.norm_frame.height,
                active_vp,
                18,
            );
            last_vp_diff = vp_diff;
            let thumb_stuck = match (prev_thumb_y, curr_thumb_y) {
                (Some(py), Some(cy)) => (cy - py).abs() <= 4.0,
                _ => true,
            };
            if vp_diff < 0.025 && thumb_stuck {
                consecutive_unmoved_pages += 1;
                if consecutive_unmoved_pages >= 2 {
                    log_info(
                        "scan",
                        format!(
                            "第 {} 页检测到列表触底（连续 2 页 vp_diff={vp_diff:.3} 且 thumb_y={:?} 静止），自动停扫",
                            page_idx + 1,
                            curr_thumb_y
                        ),
                    );
                    reached_pixel_end = true;
                    break;
                }
            } else {
                consecutive_unmoved_pages = 0;
                viewport_clearly_moved = vp_diff >= 0.05 || !thumb_stuck;
            }
        }
        log_debug(
            "scan",
            format!(
                "第 {} 页: {}x{} 命中={} 未知={} 锁定={} 进度={}% thumb={:?} vp_diff={:.3} 耗时={}ms 截图={}ms",
                page_idx + 1,
                analyzed.cols,
                analyzed.rows,
                analyzed.matched_count,
                analyzed.unknown_count,
                analyzed.locked_count,
                scroll_pct_display,
                curr_thumb_y,
                last_vp_diff,
                analyzed.vision_ms,
                capture_ms
            ),
        );
        let curr_norm = analyzed.norm_frame;

        // Track servant vs bottom material-only pages when `skip_materials` is enabled
        let page_servants = analyzed
            .cells
            .iter()
            .filter(|c| !c.is_unknown && c.asset_category.as_deref() == Some("servant"))
            .count();
        total_servants_seen += page_servants;
        if skip_materials_for_servant && !params.single_page && total_servants_seen >= 12 {
            if page_servants == 0 {
                consecutive_zero_servant_pages += 1;
                if consecutive_zero_servant_pages >= 3 {
                    log_info(
                        "scan",
                        format!(
                            "第 {} 页已连续 3 页进入底部种火/芙芙区（累计已扫从者 {}），自动提前停扫",
                            page_idx + 1,
                            total_servants_seen
                        ),
                    );
                    reached_pixel_end = true;
                    break;
                }
            } else {
                consecutive_zero_servant_pages = 0;
            }
        }

        // Only merge rows when the screen actually advanced (or on page 0)
        if page_idx == 0 || consecutive_unmoved_pages == 0 {
            let mut screen_rows = group_cells_by_row(analyzed.cells);
            if skip_materials_for_servant && total_servants_seen >= 12 && page_servants == 0 {
                // Skip trailing pure-material rows (EXP/Fou zone) when scanning Servants only
                screen_rows.clear();
            }
            if !screen_rows.is_empty() {
                dedup.merge_screen_with_motion(screen_rows, viewport_clearly_moved);
            }
        }

        if params.single_page || dedup.is_at_end() || page_idx + 1 >= effective_max_pages {
            break;
        }

        if is_cancelled() {
            anyhow::bail!("inventory scan cancelled before scroll");
        }

        // Inertia-free vertical drag (~0.97 card row = 290px) centered in active grid viewport so
        // every consecutive page preserves >= 1 complete overlapping row for ScrollDeduplicator.
        let swipe_x = active_vp.x + active_vp.width * 0.5;
        let swipe_start = LogicalPoint::new(swipe_x, 760.0);
        let swipe_end = LogicalPoint::new(swipe_x, 470.0);
        let swipe_opts = SwipeOptions {
            duration_ms: 480,
            end_hold_ms: SCROLL_END_HOLD_MS,
            steps: 24,
        };
        driver.swipe(swipe_start, swipe_end, swipe_opts).await?;

        if wait_for_settle {
            let mut prev = curr_norm.clone();
            for step in 0..7 {
                if is_cancelled() {
                    anyhow::bail!("inventory scan cancelled during settle wait");
                }
                tokio::time::sleep(Duration::from_millis(140)).await;
                let probe = driver.capture_rgba_frame().await?;
                let probe_cal = ViewportCalibrator::calibrate_frame(&probe)?;
                let probe_norm =
                    ViewportCalibrator::normalize_frame_to_1080p(&probe, &probe_cal.transform)?;
                // Use viewport-scoped tolerance=14 so subtle background particles don't prevent
                // settling, while Unity's elastic rubber-band overscroll finishes springing back.
                let settled = viewport_diff_ratio(
                    &prev.data,
                    &probe_norm.data,
                    probe_norm.width,
                    probe_norm.height,
                    FGO_GRID_VIEWPORT,
                    14,
                ) < 0.012;
                prev = probe_norm;
                if settled && step >= 1 {
                    break;
                }
            }
        }
        prev_page_norm = Some(curr_norm);
        prev_thumb_y = curr_thumb_y;
        page_idx += 1;
    }

    // After a full multi-page scan finishes normally (and was not cancelled), smoothly return
    // the scrollbar thumb back to the top so the game list is left cleanly at Row 0.
    if !params.single_page && !is_cancelled() && pages_scanned > 1 {
        on_progress(
            format!(
                "returning_top:{}:{}",
                params.container_id, params.asset_category
            ),
            94,
        );
        let _ = scroll_list_to_top(driver, wait_for_settle, cancel_rx.as_ref()).await;
    }

    let reached_end = dedup.is_at_end() || reached_pixel_end;
    let mut flat_cells = dedup.into_items();
    if skip_materials_for_servant {
        flat_cells.retain(|c| {
            !matches!(
                c.asset_category.as_deref(),
                Some("exp") | Some("fou") | Some("ce_exp")
            )
        });
    }
    let now_ms = now_epoch_ms();

    // Completeness guard: a full-list stage that returns far fewer items than the header's
    // `current / capacity` count was truncated (leftover in-game filter, swallowed swipes, early
    // end-of-list). Refuse to commit it so a partial snapshot never replaces a good one.
    // Servant lists are exempt (the header also counts EXP/Fou materials), as are page-capped and
    // single-page scans and the 灵基保管室 (its header counts slots, not listed cards).
    let full_list_expected = params.container_id == "inventory"
        && matches!(
            params.asset_category.as_str(),
            "craft_essence" | "command_code"
        )
        && !params.apply_in_game_filter
        && !params.single_page
        && params.max_pages == 0;
    if full_list_expected {
        if let Some(header_count) = header_current_count.filter(|c| *c >= 20) {
            let min_expected = (header_count as f32 * MIN_FULL_LIST_HEADER_RATIO).floor() as usize;
            if flat_cells.len() < min_expected {
                log_error(
                    "scan",
                    format!(
                        "盘点结果不完整: container={} category={} 页头容量 {header_count} 件，仅识别到 {} 件（< {:.0}%），已拒绝写入账本；请检查游戏内筛选条件或重试",
                        params.container_id,
                        params.asset_category,
                        flat_cells.len(),
                        MIN_FULL_LIST_HEADER_RATIO * 100.0
                    ),
                );
                on_progress("scan:incomplete_refused".to_owned(), 95);
                anyhow::bail!(
                    "scan incomplete: recognised {} of {header_count} items in the header ({}/{}); snapshot not committed",
                    flat_cells.len(),
                    params.container_id,
                    params.asset_category
                );
            }
        }
    }
    ensure_account_profile(
        ledger,
        &params.account_profile_id,
        &params.game_id,
        &params.device_uri,
    )?;

    let mut items = Vec::with_capacity(flat_cells.len());
    let mut asset_records = Vec::with_capacity(flat_cells.len());
    let mut matched_count = 0usize;
    let mut unknown_count = 0usize;
    let mut locked_count = 0usize;

    for (idx, cell) in flat_cells.into_iter().enumerate() {
        if cell.is_unknown {
            unknown_count += 1;
        } else {
            matched_count += 1;
        }
        if cell.is_locked {
            locked_count += 1;
        }

        let effective_cat = cell
            .asset_category
            .clone()
            .unwrap_or_else(|| params.asset_category.clone());
        let display_name = cell
            .display_name
            .clone()
            .unwrap_or_else(|| cell.asset_id.clone());

        asset_records.push(AssetRecord {
            instance_uid: String::new(),
            snapshot_id: String::new(),
            account_profile_id: params.account_profile_id.clone(),
            game_id: params.game_id.clone(),
            container_id: params.container_id.clone(),
            asset_id: cell.asset_id.clone(),
            asset_category: effective_cat.clone(),
            rarity: cell.rarity,
            is_locked: cell.is_locked,
            confidence: cell.confidence,
            grid_order_index: idx as u32,
            attrs_json: json!({
                "display_name": display_name,
                "is_mlb": cell.is_mlb,
                "hard_protected": cell.hard_protected,
                "margin": cell.margin,
            }),
            captured_at: now_ms,
        });

        items.push(InventoryScannedItem {
            grid_order_index: idx as u32,
            asset_id: cell.asset_id,
            display_name,
            asset_category: effective_cat,
            rarity: cell.rarity,
            is_locked: cell.is_locked,
            is_mlb: cell.is_mlb,
            hard_protected: cell.hard_protected,
            confidence: cell.confidence,
            margin: cell.margin,
            is_unknown: cell.is_unknown,
        });
    }

    let snapshot = ledger.record_completed_snapshot(
        &params.account_profile_id,
        &params.game_id,
        &params.container_id,
        &params.asset_category,
        &asset_records,
        now_ms,
    )?;
    log_info(
        "scan",
        format!(
            "盘点完成: container={} category={} pages={} items={} matched={} unknown={} locked={} reached_end={} 耗时={}ms",
            params.container_id,
            params.asset_category,
            pages_scanned,
            items.len(),
            matched_count,
            unknown_count,
            locked_count,
            reached_end,
            started.elapsed().as_millis()
        ),
    );

    let overlay_saved =
        if let (Some(out_str), Some(ov)) = (&params.overlay_output_path, first_overlay) {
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

    let out_json_saved = if let Some(ref json_path) = params.output_json_path {
        let p = PathBuf::from(json_path);
        write_parent_dir(&p)?;
        std::fs::write(&p, serde_json::to_string_pretty(&items)?)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    let out_csv_saved = if let Some(ref csv_path) = params.output_csv_path {
        let p = PathBuf::from(csv_path);
        write_parent_dir(&p)?;
        write_scanned_items_csv(&p, &params.container_id, &items)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    on_progress(
        format!(
            "committing:{}:{} pages={} items={} matched={} locked={}",
            params.container_id,
            params.asset_category,
            pages_scanned,
            items.len(),
            matched_count,
            locked_count
        ),
        98,
    );

    Ok(InventoryScanResult {
        snapshot_id: snapshot.snapshot_id,
        account_profile_id: params.account_profile_id.clone(),
        game_id: params.game_id.clone(),
        device_uri: params.device_uri.clone(),
        transport,
        container_id: params.container_id.clone(),
        asset_category: params.asset_category.clone(),
        pages_scanned,
        effective_max_pages,
        header_current_count,
        header_capacity_limit,
        reached_end,
        total_items: items.len(),
        matched_count,
        unknown_count,
        locked_count,
        elapsed_ms: started.elapsed().as_millis() as u64,
        pack_loaded: loaded_pack.map(|p| format!("{} ({})", p.pack_version, p.path.display())),
        output_json_path: out_json_saved,
        output_csv_path: out_csv_saved,
        overlay_output_path: overlay_saved,
        items,
    })
}

fn group_cells_by_row(
    cells: Vec<InspectedCellSummary>,
) -> Vec<(Vec<CellRowSignature>, Vec<InspectedCellSummary>)> {
    let mut by_row: BTreeMap<usize, Vec<InspectedCellSummary>> = BTreeMap::new();
    for cell in cells {
        by_row.entry(cell.row).or_default().push(cell);
    }
    by_row
        .into_values()
        .map(|mut row_cells| {
            row_cells.sort_by_key(|c| c.col);
            let sigs = row_cells
                .iter()
                .map(|c| CellRowSignature {
                    asset_id: c.asset_id.clone(),
                    level: None,
                    is_locked: c.is_locked,
                })
                .collect();
            (sigs, row_cells)
        })
        .collect()
}

/// Exports the latest persisted `inventory` and `second_archive` snapshots for an account
/// to JSON and/or UTF-8 BOM CSV.
pub fn export_inventory_from_ledger(
    params: &InventoryExportParams,
    ledger: &LedgerStore,
) -> Result<InventoryExportResult> {
    let mut rows: Vec<(String, AssetRecord)> = Vec::new();
    for container in ["inventory", "second_archive"] {
        for rec in ledger.query_latest_assets(&params.account_profile_id, container, None)? {
            rows.push((container.to_owned(), rec));
        }
    }

    let catalog_map: HashMap<String, CatalogEntry> = ledger
        .list_catalog_entries(&params.game_id)?
        .into_iter()
        .map(|c| (c.asset_id.clone(), c))
        .collect();

    let export_json_rows: Vec<serde_json::Value> = rows
        .iter()
        .map(|(container, r)| {
            let name = r
                .attrs_json
                .get("display_name")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .or_else(|| catalog_map.get(&r.asset_id).map(|c| c.display_name.clone()))
                .unwrap_or_else(|| r.asset_id.clone());
            json!({
                "container_id": container,
                "grid_order_index": r.grid_order_index,
                "asset_id": r.asset_id,
                "display_name": name,
                "asset_category": r.asset_category,
                "rarity": r.rarity,
                "is_locked": r.is_locked,
                "is_mlb": r.attrs_json.get("is_mlb").and_then(|v| v.as_bool()).unwrap_or(false),
                "confidence": r.confidence,
                "captured_at": r.captured_at,
            })
        })
        .collect();

    let out_json_saved = if let Some(ref json_path) = params.output_json_path {
        let p = PathBuf::from(json_path);
        write_parent_dir(&p)?;
        std::fs::write(&p, serde_json::to_string_pretty(&export_json_rows)?)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    let out_csv_saved = if let Some(ref csv_path) = params.output_csv_path {
        let p = PathBuf::from(csv_path);
        write_parent_dir(&p)?;
        let mut csv = String::from("\u{FEFF}container_id,grid_order_index,asset_id,display_name,asset_category,rarity,is_locked,is_mlb,confidence\r\n");
        for item in &export_json_rows {
            let container = item["container_id"].as_str().unwrap_or("");
            let idx = item["grid_order_index"].as_u64().unwrap_or(0);
            let aid = item["asset_id"].as_str().unwrap_or("");
            let name = escape_csv(item["display_name"].as_str().unwrap_or(""));
            let cat = item["asset_category"].as_str().unwrap_or("");
            let rarity = item["rarity"].as_u64().unwrap_or(0);
            let locked = item["is_locked"].as_bool().unwrap_or(false);
            let mlb = item["is_mlb"].as_bool().unwrap_or(false);
            let conf = item["confidence"].as_f64().unwrap_or(0.0);
            csv.push_str(&format!(
                "{container},{idx},{aid},{name},{cat},{rarity},{locked},{mlb},{conf:.4}\r\n"
            ));
        }
        std::fs::write(&p, csv)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    Ok(InventoryExportResult {
        account_profile_id: params.account_profile_id.clone(),
        total_records: rows.len(),
        output_json_path: out_json_saved,
        output_csv_path: out_csv_saved,
    })
}

/// Builds the real Asset Gallery view combining `.ephpack` / SQLite catalog entries,
/// latest scanned `inventory` + `second_archive` snapshots, and saved retention policies.
pub fn build_ledger_gallery(
    params: &LedgerGalleryParams,
    ledger: &LedgerStore,
    fallback_pack: Option<&LoadedFeaturePack>,
) -> Result<LedgerGalleryResult> {
    let icon_cache_dir = fallback_pack
        .and_then(|pack| pack.ensure_thumb_cache(&ledger.data_root().join("icon_cache")))
        .or_else(|| {
            let d = ledger.data_root().join("icon_cache");
            d.is_dir().then_some(d)
        });

    let mut catalog = ledger.list_catalog_entries(&params.game_id)?;
    let needs_pack_refresh = match fallback_pack {
        Some(pack) => {
            catalog.is_empty()
                || catalog.len() < pack.catalog_order.len()
                || catalog
                    .first()
                    .map(|c| c.pack_version != pack.pack_version)
                    .unwrap_or(true)
        }
        None => false,
    };
    let pack_version = if needs_pack_refresh {
        if let Some(pack) = fallback_pack {
            let _ = ledger.import_catalog_entries(&pack.catalog_order);
            catalog = pack.catalog_order.clone();
            Some(pack.pack_version.clone())
        } else {
            None
        }
    } else {
        catalog.first().map(|c| c.pack_version.clone())
    };

    let inv_assets = ledger.query_latest_assets(&params.account_profile_id, "inventory", None)?;
    let sa_assets =
        ledger.query_latest_assets(&params.account_profile_id, "second_archive", None)?;

    #[derive(Default)]
    struct Counts {
        inv: u32,
        sa: u32,
        locked: u32,
        locked_mlb: u32,
        fallback_name: Option<String>,
        fallback_cat: Option<String>,
        fallback_rarity: u8,
    }

    let mut counts: HashMap<String, Counts> = HashMap::new();
    for rec in &inv_assets {
        let entry = counts.entry(rec.asset_id.clone()).or_default();
        entry.inv += 1;
        if rec.is_locked {
            entry.locked += 1;
            if rec
                .attrs_json
                .get("is_mlb")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                entry.locked_mlb += 1;
            }
        }
        if entry.fallback_name.is_none() {
            entry.fallback_name = rec
                .attrs_json
                .get("display_name")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
        }
        entry.fallback_cat = Some(rec.asset_category.clone());
        entry.fallback_rarity = entry.fallback_rarity.max(rec.rarity);
    }
    for rec in &sa_assets {
        let entry = counts.entry(rec.asset_id.clone()).or_default();
        entry.sa += 1;
        if rec.is_locked {
            entry.locked += 1;
            if rec
                .attrs_json
                .get("is_mlb")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                entry.locked_mlb += 1;
            }
        }
    }

    let policies = ledger.list_retention_policies(&params.account_profile_id)?;
    let mut policy_by_asset: HashMap<String, (bool, u32, u32)> = HashMap::new();
    for p in policies {
        if p.scope == PolicyScope::AssetOverride {
            let whitelisted = p.action_policy == ActionPolicy::AllowBurnOverflow;
            policy_by_asset.insert(
                p.target_key,
                (whitelisted, p.keep_maxed_copies, p.keep_extra_copies),
            );
        }
    }

    let mut items = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    let mut owned_unique = 0usize;
    let mut offline_icon_count = 0usize;

    for cat in &catalog {
        seen_ids.insert(cat.asset_id.clone());
        let c = counts.get(&cat.asset_id);
        let inv_count = c.map(|x| x.inv).unwrap_or(0);
        let sa_count = c.map(|x| x.sa).unwrap_or(0);
        let total_owned = inv_count + sa_count;
        if total_owned > 0 {
            owned_unique += 1;
        }
        let icon_path = resolve_cached_icon_path(icon_cache_dir.as_deref(), &cat.asset_id);
        if icon_path.is_some() {
            offline_icon_count += 1;
        }
        if params.owned_only && total_owned == 0 {
            continue;
        }

        let clairvoyance_events: Vec<String> = cat
            .meta_json
            .get("clairvoyance_events")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| {
                        e.as_str()
                            .map(str::to_owned)
                            .or_else(|| e.get("name").and_then(|n| n.as_str()).map(str::to_owned))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let (whitelisted, keep_n, keep_m) = policy_by_asset
            .get(&cat.asset_id)
            .copied()
            .unwrap_or((false, 2, 0));

        items.push(LedgerGalleryItem {
            asset_id: cat.asset_id.clone(),
            display_name: localize_cn_display_name(&cat.asset_id, &cat.display_name),
            category: cat.asset_category.clone(),
            rarity: cat.rarity,
            collection_no: cat
                .meta_json
                .get("collection_no")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            class_id: cat
                .meta_json
                .get("class_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            obtain_source: cat
                .meta_json
                .get("obtain_source")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            protection_reason: cat.protection_reason.clone(),
            burn_rare_prism: cat
                .meta_json
                .get("burn_rare_prism")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            burn_mana_prism: cat
                .meta_json
                .get("burn_mana_prism")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            inventory_count: inv_count,
            second_archive_count: sa_count,
            has_locked_anchor: c.map(|x| x.locked > 0).unwrap_or(false),
            locked_count: c.map(|x| x.locked).unwrap_or(0),
            locked_mlb_count: c.map(|x| x.locked_mlb).unwrap_or(0),
            hard_protected: cat.hard_protected,
            clairvoyance_events,
            whitelisted_for_high_star_burn: whitelisted,
            keep_maxed_n: keep_n,
            keep_extra_m: keep_m,
            icon_path,
            face_url: catalog_face_url(&cat.meta_json),
        });
    }

    // Include scanned items even if catalog hasn't been imported yet
    for (aid, c) in &counts {
        if seen_ids.contains(aid) {
            continue;
        }
        owned_unique += 1;
        items.push(LedgerGalleryItem {
            asset_id: aid.clone(),
            display_name: c.fallback_name.clone().unwrap_or_else(|| aid.clone()),
            category: c
                .fallback_cat
                .clone()
                .unwrap_or_else(|| "servant".to_owned()),
            rarity: c.fallback_rarity,
            collection_no: 0,
            class_id: None,
            obtain_source: None,
            protection_reason: None,
            burn_rare_prism: 0,
            burn_mana_prism: 0,
            inventory_count: c.inv,
            second_archive_count: c.sa,
            has_locked_anchor: c.locked > 0,
            locked_count: c.locked,
            locked_mlb_count: c.locked_mlb,
            hard_protected: aid == UNKNOWN_ASSET_ID,
            clairvoyance_events: vec![],
            whitelisted_for_high_star_burn: false,
            keep_maxed_n: 2,
            keep_extra_m: 0,
            icon_path: resolve_cached_icon_path(icon_cache_dir.as_deref(), aid),
            face_url: None,
        });
    }

    // Put owned items first, then higher rarity
    items.sort_by(|a, b| {
        let a_owned = (a.inventory_count + a.second_archive_count) > 0;
        let b_owned = (b.inventory_count + b.second_archive_count) > 0;
        b_owned
            .cmp(&a_owned)
            .then_with(|| {
                (b.inventory_count + b.second_archive_count)
                    .cmp(&(a.inventory_count + a.second_archive_count))
            })
            .then_with(|| b.rarity.cmp(&a.rarity))
            .then_with(|| a.asset_id.cmp(&b.asset_id))
    });

    Ok(LedgerGalleryResult {
        account_profile_id: params.account_profile_id.clone(),
        game_id: params.game_id.clone(),
        pack_version,
        total_catalog: catalog.len(),
        offline_icon_count,
        owned_unique,
        total_inventory_scanned: inv_assets.len(),
        total_second_archive_scanned: sa_assets.len(),
        items,
    })
}

/// Ensures an `account_profiles` row exists with a schema-valid `device_driver` before writing
/// foreign-keyed rows (`warehouse_snapshots`, `retention_policies`, `cron_schedules`, `audit_logs`).
pub fn ensure_account_profile(
    ledger: &LedgerStore,
    account_profile_id: &ephemeris_plugin_sdk::AccountProfileId,
    game_id: &str,
    device_uri: &str,
) -> Result<()> {
    if ledger.get_account_profile(account_profile_id)?.is_some() {
        return Ok(());
    }
    let driver_kind = match device_uri.split("://").next().unwrap_or("") {
        "mumu12" => "mumu12",
        "ldplayer9" => "ldplayer9",
        "adb" => "android_direct",
        _ => "mock_replay",
    };
    let now_ms = now_epoch_ms();
    ledger.upsert_account_profile(&AccountProfile {
        account_profile_id: account_profile_id.clone(),
        display_name: account_profile_id.as_str().to_owned(),
        game_id: game_id.to_owned(),
        device_driver: driver_kind.to_owned(),
        device_uri: device_uri.to_owned(),
        plugin_configs_json: json!({}),
        created_at: now_ms,
        updated_at: now_ms,
    })?;
    Ok(())
}

fn write_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

fn write_scanned_items_csv(
    path: &Path,
    container_id: &str,
    items: &[InventoryScannedItem],
) -> Result<()> {
    let mut csv = String::from(
        "\u{FEFF}container_id,grid_order_index,asset_id,display_name,asset_category,rarity,is_locked,is_mlb,hard_protected,confidence,margin\r\n",
    );
    for it in items {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{:.4},{:.4}\r\n",
            container_id,
            it.grid_order_index,
            it.asset_id,
            escape_csv(&it.display_name),
            it.asset_category,
            it.rarity,
            it.is_locked,
            it.is_mlb,
            it.hard_protected,
            it.confidence,
            it.margin
        ));
    }
    std::fs::write(path, csv)?;
    Ok(())
}

/// Computes `FEAT-FGO-15` dual-warehouse duplicate statistics, enriches each entry with offline
/// icon paths / face URLs, and optionally exports Excel-friendly UTF-8 BOM CSV and/or JSON.
pub fn compute_and_export_duplicate_stats(
    params: &LedgerDuplicateStatsParams,
    ledger: &LedgerStore,
    fallback_pack: Option<&LoadedFeaturePack>,
) -> Result<LedgerDuplicateStatsResult> {
    let icon_cache_dir = fallback_pack
        .and_then(|pack| pack.ensure_thumb_cache(&ledger.data_root().join("icon_cache")))
        .or_else(|| {
            let d = ledger.data_root().join("icon_cache");
            d.is_dir().then_some(d)
        });

    let cfg = DuplicateStatsConfig {
        servant_keep_target: params.servant_keep_target.max(1),
        ce_keep_target: params.ce_keep_target.max(1),
        cc_keep_target: params.cc_keep_target.max(1),
        categories: params.categories.clone(),
    };

    let report =
        ledger.compute_duplicate_stats(&params.account_profile_id, &params.game_id, &cfg)?;
    let catalog_map: HashMap<String, CatalogEntry> = ledger
        .list_catalog_entries(&params.game_id)
        .unwrap_or_default()
        .into_iter()
        .map(|c| (c.asset_id.clone(), c))
        .collect();

    let items: Vec<DuplicateStatItemDto> = report
        .items
        .into_iter()
        .map(|it| {
            let icon_path = resolve_cached_icon_path(icon_cache_dir.as_deref(), &it.asset_id);
            let face_url = catalog_map
                .get(&it.asset_id)
                .and_then(|c| catalog_face_url(&c.meta_json));
            DuplicateStatItemDto {
                asset_id: it.asset_id,
                display_name: it.display_name,
                asset_category: it.asset_category,
                rarity: it.rarity,
                inventory_count: it.inventory_count,
                second_archive_count: it.second_archive_count,
                total_count: it.total_count,
                locked_count: it.locked_count,
                unlocked_count: it.unlocked_count,
                inventory_unlocked_count: it.inventory_unlocked_count,
                second_archive_unlocked_count: it.second_archive_unlocked_count,
                locked_mlb_count: it.locked_mlb_count,
                retention_target: it.retention_target,
                lock_candidates: it.lock_candidates,
                sell_candidates: it.sell_candidates,
                anomaly_below_target_unprotected: it.anomaly_below_target_unprotected,
                anomaly_all_unlocked: it.anomaly_all_unlocked,
                hard_protected: it.hard_protected,
                protection_reason: it.protection_reason,
                reconciled: it.reconciled,
                icon_path,
                face_url,
            }
        })
        .collect();

    let out_json_saved = if let Some(out_json) = &params.output_json_path {
        let p = PathBuf::from(out_json);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let payload = json!({
            "account_profile_id": report.account_profile_id.as_str(),
            "game_id": report.game_id,
            "servant_keep_target": report.servant_keep_target,
            "ce_keep_target": report.ce_keep_target,
            "cc_keep_target": report.cc_keep_target,
            "total_unique_assets": report.total_unique_assets,
            "total_cards_counted": report.total_cards_counted,
            "total_locked": report.total_locked,
            "total_unlocked": report.total_unlocked,
            "total_lock_candidates": report.total_lock_candidates,
            "total_sell_candidates": report.total_sell_candidates,
            "anomaly_below_target_count": report.anomaly_below_target_count,
            "anomaly_all_unlocked_count": report.anomaly_all_unlocked_count,
            "unknown_skipped_count": report.unknown_skipped_count,
            "items": items,
        });
        std::fs::write(&p, serde_json::to_string_pretty(&payload)?)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    let out_csv_saved = if let Some(out_csv) = &params.output_csv_path {
        let p = PathBuf::from(out_csv);
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let mut csv = String::from(
            "\u{FEFF}asset_id,display_name,category,rarity,inventory_count,second_archive_count,total_count,locked_count,unlocked_count,retention_target,lock_candidates,sell_candidates,anomaly_below_target_unprotected,anomaly_all_unlocked,hard_protected,reconciled\r\n",
        );
        for it in &items {
            csv.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
                escape_csv(&it.asset_id),
                escape_csv(&it.display_name),
                escape_csv(&it.asset_category),
                it.rarity,
                it.inventory_count,
                it.second_archive_count,
                it.total_count,
                it.locked_count,
                it.unlocked_count,
                it.retention_target,
                it.lock_candidates,
                it.sell_candidates,
                it.anomaly_below_target_unprotected,
                it.anomaly_all_unlocked,
                it.hard_protected,
                it.reconciled,
            ));
        }
        std::fs::write(&p, csv)?;
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    };

    Ok(LedgerDuplicateStatsResult {
        account_profile_id: report.account_profile_id,
        game_id: report.game_id,
        servant_keep_target: report.servant_keep_target,
        ce_keep_target: report.ce_keep_target,
        cc_keep_target: report.cc_keep_target,
        total_unique_assets: report.total_unique_assets,
        total_cards_counted: report.total_cards_counted,
        total_locked: report.total_locked,
        total_unlocked: report.total_unlocked,
        total_lock_candidates: report.total_lock_candidates,
        total_sell_candidates: report.total_sell_candidates,
        anomaly_below_target_count: report.anomaly_below_target_count,
        anomaly_all_unlocked_count: report.anomaly_all_unlocked_count,
        unknown_skipped_count: report.unknown_skipped_count,
        output_json_path: out_json_saved,
        output_csv_path: out_csv_saved,
        items,
    })
}

pub(crate) fn escape_csv(raw: &str) -> String {
    if raw.contains(',') || raw.contains('"') || raw.contains('\n') || raw.contains('\r') {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_owned()
    }
}

/// Detects the crisp white padlock (`🔒`) sitting along the mid-left edge of a real FGO CN card
/// (`x ∈ [card.x - 9%..card.x + 7%]`, `y ∈ [card.y + 35%..card.y + 56%]`).
#[cfg(test)]
pub(crate) fn detect_left_edge_padlock(frame: &RgbaFrame, card: LogicalRect) -> bool {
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

/// Minimum fraction of bright pixels in the outside-left strip to declare a visible padlock.
///
/// Live measurement over 192 cards (6 scan pages, inventory + second archive): cards without a
/// padlock scored `0.000` (the strip only holds the dark-blue UI backdrop) and cards with one
/// scored `0.38–0.46`, so `0.20` sits in the middle of an empty gap.
const CARD_PADLOCK_MIN_BRIGHT_RATIO: f32 = 0.20;

/// Detects the padlock (`🔒`) FGO CN draws on a locked card.
///
/// The icon straddles the card's left frame edge (`x ∈ [card.x - 20px .. card.x + 22px]`,
/// `y ∈ [card.y + 40% .. card.y + 61%]`). Only the part *outside* the frame is sampled
/// (`x ∈ [card.x - 7.5%w .. card.x - 1.2%w]`, `y ∈ [card.y + 38% .. card.y + 64%]`), where an
/// unlocked card has nothing but the dark UI backdrop. Sampling inside the frame, as
/// [`detect_left_edge_padlock`] does, also catches the silver left border of ≤3★ cards and bright
/// artwork, which made every low-rarity craft essence / command code read as locked.
pub(crate) fn detect_card_padlock(frame: &RgbaFrame, card: LogicalRect) -> bool {
    let x0 = (card.x - card.width * 0.075).max(0.0).round() as u32;
    let x1 = ((card.x - card.width * 0.012).max(0.0).round() as u32).min(frame.width);
    let y0 = (card.y + card.height * 0.38).max(0.0).round() as u32;
    let y1 = ((card.y + card.height * 0.64).round() as u32).min(frame.height);
    if x1 <= x0 || y1 <= y0 {
        return false;
    }
    let mut bright = 0u32;
    let mut total = 0u32;
    for y in y0..y1 {
        for x in x0..x1 {
            if let Some(px) = frame.pixel(x, y) {
                let luma = 0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32;
                if luma > 165.0 {
                    bright += 1;
                }
                total += 1;
            }
        }
    }
    total > 0 && (bright as f32 / total as f32) >= CARD_PADLOCK_MIN_BRIGHT_RATIO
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
    use core_hal::MockReplayDriver;
    use ephemeris_plugin_sdk::AccountProfileId;

    fn make_card_grid_frame(seed_offset: u8) -> RgbaFrame {
        let mut frame = RgbaFrame::solid(1920, 1080, [18, 22, 34, 255], 0);
        let cell_w = FGO_GRID_VIEWPORT.width / 6.0;
        let cell_h = cell_w * (300.0 / 281.0);
        for r in 0..2 {
            for c in 0..6 {
                let rect = LogicalRect::new(
                    FGO_GRID_VIEWPORT.x + c as f32 * cell_w + 18.0,
                    FGO_GRID_VIEWPORT.y + r as f32 * cell_h + 15.0,
                    cell_w - 36.0,
                    cell_h - 30.0,
                );
                let tone = 90u8.wrapping_add(seed_offset.wrapping_add((r * 6 + c) as u8 * 17));
                draw_rect(&mut frame, rect, [220, 200, tone, 255], 4);
            }
        }
        frame
    }

    /// Synthetic normalized-1080p warehouse frame whose `筛选` button patches are painted `rgb`
    /// (two probe patches at `FILTER_BUTTON_PROBE_XS`, `PT_FILTER_OPEN.y`).
    fn make_filter_button_frame(rgb: [u8; 3]) -> RgbaFrame {
        let mut frame = RgbaFrame::solid(1920, 1080, [18, 22, 34, 255], 0);
        for x in FILTER_BUTTON_PROBE_XS {
            draw_rect(
                &mut frame,
                LogicalRect::new(x - 20.0, PT_FILTER_OPEN.y - 20.0, 40.0, 40.0),
                [rgb[0], rgb[1], rgb[2], 255],
                40,
            );
        }
        frame
    }

    #[test]
    fn filter_button_probe_reads_orange_as_active_and_blue_as_inactive() {
        // Live-calibrated patch colours (2026-12-21 orange / 2026-12-16 blue reference frames).
        assert_eq!(
            detect_filter_button_active(&make_filter_button_frame([228, 126, 22])),
            Some(true)
        );
        assert_eq!(
            detect_filter_button_active(&make_filter_button_frame([220, 94, 7])),
            Some(true)
        );
        assert_eq!(
            detect_filter_button_active(&make_filter_button_frame([21, 94, 185])),
            Some(false)
        );
        assert_eq!(
            detect_filter_button_active(&make_filter_button_frame([8, 69, 167])),
            Some(false)
        );
    }

    #[test]
    fn filter_button_probe_reports_unknown_when_unreadable_or_mixed() {
        // Backdrop only (no button under the probes, e.g. a dialog covering the screen).
        assert_eq!(
            detect_filter_button_active(&RgbaFrame::solid(1920, 1080, [18, 22, 34, 255], 0)),
            None
        );
        // Exactly one probe patch orange and the other one blue -> inconsistent, not a verdict.
        let mut frame = make_filter_button_frame([228, 126, 22]);
        draw_rect(
            &mut frame,
            LogicalRect::new(
                FILTER_BUTTON_PROBE_XS[1] - 20.0,
                PT_FILTER_OPEN.y - 20.0,
                40.0,
                40.0,
            ),
            [21, 94, 185, 255],
            40,
        );
        assert_eq!(detect_filter_button_active(&frame), None);
    }

    #[test]
    fn page_anomaly_guard_flags_garbage_frames_but_not_normal_pages() {
        // 2026-12-21 16:58 field frames (pages 82-84 of the rc.41 craft-essence scan).
        assert!(page_anomaly_reason(true, 5, 0, 3, Some(709.0), None).is_some()); // 5x1, thumb gone
        assert!(page_anomaly_reason(true, 8, 0, 16, Some(709.0), Some(753.0)).is_some()); // 8x2
        assert!(page_anomaly_reason(true, 8, 0, 16, Some(709.0), Some(249.0)).is_some()); // 8x2 + jump
                                                                                          // Normal pages: 6 columns in 灵基一览, 5 in 灵基保管室, a 5-18 px thumb step.
        assert_eq!(
            page_anomaly_reason(true, 6, 12, 0, Some(709.0), Some(714.0)),
            None
        );
        assert_eq!(
            page_anomaly_reason(true, 5, 10, 0, Some(840.0), Some(852.0)),
            None
        );
        // First page (no previous thumb) and a list too short to have a scrollbar are fine.
        assert_eq!(page_anomaly_reason(true, 6, 12, 0, None, Some(298.0)), None);
        assert_eq!(page_anomaly_reason(true, 6, 4, 0, None, None), None);
        // A page with a couple of unrecognised cards among matches, or a lone unknown last row.
        assert_eq!(
            page_anomaly_reason(true, 6, 10, 2, Some(900.0), Some(906.0)),
            None
        );
        assert_eq!(
            page_anomaly_reason(true, 6, 0, 1, Some(900.0), Some(906.0)),
            None
        );
    }

    #[test]
    fn page_anomaly_guard_rules_that_read_recognition_need_a_loaded_pack() {
        // Without a feature pack every cell is `__unknown__` by construction, so neither the
        // all-unknown nor the column-count rule may fire; the scrollbar rules still do.
        assert_eq!(page_anomaly_reason(false, 8, 0, 16, None, None), None);
        assert_eq!(
            page_anomaly_reason(false, 6, 0, 12, Some(300.0), Some(306.0)),
            None
        );
        assert!(page_anomaly_reason(false, 6, 0, 12, Some(300.0), None).is_some());
        assert!(page_anomaly_reason(false, 6, 0, 12, Some(300.0), Some(700.0)).is_some());
    }

    #[tokio::test]
    async fn inspects_local_png_and_renders_debug_overlay() {
        let tmp = std::env::temp_dir().join(format!("ephemeris-live-vis-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let src_png = tmp.join("sample_1080p.png");
        let ov_png = tmp.join("overlay.png");
        let frame = make_card_grid_frame(0);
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
        assert!(res.cells[0].bounds_width > 100.0);
        assert!(ov_png.is_file());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn multi_page_scan_commits_ledger_and_exports_json_csv() {
        let tmp = std::env::temp_dir().join(format!("ephemeris-scan-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let frames = vec![
            make_card_grid_frame(0),
            make_card_grid_frame(40),
            make_card_grid_frame(40),
            make_card_grid_frame(40),
        ];
        let driver =
            MockReplayDriver::from_frames("mock://scan-test", "Mock Scan", frames, true).unwrap();
        let ledger = LedgerStore::open_in_memory(&tmp).unwrap();
        let out_json = tmp.join("box.json");
        let out_csv = tmp.join("box.csv");

        let params = InventoryScanParams {
            account_profile_id: AccountProfileId::new("acc-main"),
            game_id: "game-fgo-cn".to_owned(),
            device_uri: "mock://scan-test".to_owned(),
            container_id: "inventory".to_owned(),
            asset_category: "servant".to_owned(),
            max_pages: 5,
            single_page: false,
            skip_materials: true,
            auto_navigate: false,
            apply_in_game_filter: false,
            auto_detect_capacity: true,
            fallback_capacity_limit: 1000,
            overflow_allowance: 100,
            safety_margin_pages: 20,
            pack_path: None,
            output_json_path: Some(out_json.to_string_lossy().into_owned()),
            output_csv_path: Some(out_csv.to_string_lossy().into_owned()),
            overlay_output_path: None,
        };

        let mut progress_steps = Vec::new();
        let res = scan_inventory_with_driver(
            &driver,
            "mock_replay".to_owned(),
            None,
            &params,
            &ledger,
            None,
            false,
            |step, pct| progress_steps.push((step, pct)),
            |_| {},
        )
        .await
        .unwrap();

        assert!(res.pages_scanned >= 2);
        assert!(res.reached_end);
        assert!(res.total_items > 0);
        assert!(out_json.is_file());
        assert!(out_csv.is_file());
        assert!(progress_steps.last().unwrap().1 >= 98);

        // Verify persisted ledger gallery & export
        let gallery = build_ledger_gallery(
            &LedgerGalleryParams {
                account_profile_id: AccountProfileId::new("acc-main"),
                game_id: "game-fgo-cn".to_owned(),
                owned_only: true,
            },
            &ledger,
            None,
        )
        .unwrap();
        assert_eq!(gallery.total_inventory_scanned, res.total_items);

        let exp_json = tmp.join("export.json");
        let exp_csv = tmp.join("export.csv");
        let exp = export_inventory_from_ledger(
            &InventoryExportParams {
                account_profile_id: AccountProfileId::new("acc-main"),
                game_id: "game-fgo-cn".to_owned(),
                output_json_path: Some(exp_json.to_string_lossy().into_owned()),
                output_csv_path: Some(exp_csv.to_string_lossy().into_owned()),
            },
            &ledger,
        )
        .unwrap();
        assert_eq!(exp.total_records, res.total_items);
        assert!(exp_json.is_file());
        assert!(exp_csv.is_file());
        assert!(std::fs::read_to_string(&exp_csv)
            .unwrap()
            .starts_with('\u{FEFF}'));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn empty_grid_slot_detection_tolerates_background_texture_but_not_cards() {
        let build = |f: &dyn Fn(u32, u32) -> [u8; 3]| -> Vec<u8> {
            let mut v = Vec::with_capacity((CARD_NORM_WIDTH * CARD_NORM_HEIGHT * 4) as usize);
            for y in 0..CARD_NORM_HEIGHT {
                for x in 0..CARD_NORM_WIDTH {
                    let [r, g, b] = f(x, y);
                    v.extend_from_slice(&[r, g, b, 255]);
                }
            }
            v
        };
        // Textured slate-blue background (live empty slots measured max channel std 20.5–34.9).
        let texture = |x: u32, y: u32| -> [u8; 3] {
            let n = ((x * 37 + y * 91) % 101) as i32 - 50; // uniform in [-50, 50], std ~29
            [
                (45 + n).clamp(0, 255) as u8,
                (75 + n).clamp(0, 255) as u8,
                (95 + n).clamp(0, 255) as u8,
            ]
        };
        assert!(is_empty_fgo_grid_slot(&build(&texture)));
        // Card-like content: bright border + high-contrast artwork must never count as empty.
        let card = |x: u32, y: u32| -> [u8; 3] {
            if (x / 8 + y / 8).is_multiple_of(2) {
                [230, 230, 235]
            } else {
                [20, 25, 40]
            }
        };
        assert!(!is_empty_fgo_grid_slot(&build(&card)));
    }

    #[test]
    fn card_padlock_detection_ignores_silver_frames_and_bright_artwork() {
        let backdrop = [40u8, 70, 90, 255];
        let card = LogicalRect::new(400.0, 500.0, 247.0, 265.0);
        let paint = |frame: &mut RgbaFrame, x0: u32, y0: u32, x1: u32, y1: u32, c: [u8; 4]| {
            for y in y0..y1 {
                for x in x0..x1 {
                    frame.set_pixel(x, y, c);
                }
            }
        };

        // Unlocked card: dark backdrop outside, dark artwork inside, no icon.
        let mut unlocked = RgbaFrame::solid(1920, 1080, backdrop, 0);
        paint(&mut unlocked, 400, 500, 647, 765, [60, 40, 50, 255]);
        assert!(!detect_card_padlock(&unlocked, card));

        // Unlocked ≤3★ card: silver frame (4px white bar on the card's left edge) + pale artwork
        // in the top-left corner. Both used to read as "locked".
        let mut silver = unlocked.clone();
        paint(&mut silver, 401, 500, 405, 765, [235, 235, 238, 255]);
        paint(&mut silver, 405, 505, 440, 540, [240, 240, 240, 255]);
        assert!(
            detect_left_edge_padlock(&silver, card),
            "old probe is fooled"
        );
        assert!(!detect_card_padlock(&silver, card));

        // Locked card: padlock straddling the left edge (x 380..422, y 605..655).
        let mut locked = silver.clone();
        paint(&mut locked, 380, 605, 422, 655, [235, 205, 120, 255]);
        assert!(detect_card_padlock(&locked, card));

        // Card at the very left of the frame must not index out of bounds.
        let edge_card = LogicalRect::new(2.0, 500.0, 247.0, 265.0);
        assert!(!detect_card_padlock(&unlocked, edge_card));
    }

    #[test]
    fn localizes_atlas_cn_ascii_servant_names() {
        assert_eq!(
            localize_cn_display_name("svt:1000200", "Meltryllis"),
            "梅尔特莉莉丝"
        );
        assert_eq!(localize_cn_display_name("svt:603700", "迦摩"), "迦摩");
    }

    #[tokio::test]
    async fn mid_scan_watchdog_aborts_fail_closed_on_persistent_modal_without_writing_ledger() {
        let tmp =
            std::env::temp_dir().join(format!("ephemeris-mid-watchdog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // Build a synthetic top-right-X modal popup frame (`ModalWithTopRightClose`)
        let mut modal = RgbaFrame::solid(1920, 1080, [80, 80, 80, 255], 10);
        let paint_full = |buf: &mut [u8], x0: u32, y0: u32, w: u32, h: u32, rgba: [u8; 4]| {
            for y in y0..(y0 + h).min(1080) {
                for x in x0..(x0 + w).min(1920) {
                    let p = ((y * 1920 + x) * 4) as usize;
                    buf[p..p + 4].copy_from_slice(&rgba);
                }
            }
        };
        paint_full(&mut modal.data, 0, 0, 1920, 104, [34, 34, 31, 255]);
        paint_full(&mut modal.data, 1806, 2, 104, 102, [12, 38, 51, 255]);
        paint_full(&mut modal.data, 1840, 24, 36, 56, [246, 246, 242, 255]);
        paint_full(&mut modal.data, 1852, 42, 12, 20, [12, 38, 51, 255]);

        // Page 0: normal card grid; Page 1 & recheck: persistent popup modal
        let frames = vec![make_card_grid_frame(0), modal.clone(), modal];
        let driver =
            MockReplayDriver::from_frames("mock://watchdog", "Mock Watchdog", frames, true)
                .unwrap();
        let ledger = LedgerStore::open_in_memory(&tmp).unwrap();
        let acc = AccountProfileId::new("acc-wd");
        let params = InventoryScanParams {
            account_profile_id: acc.clone(),
            game_id: "game-fgo-cn".to_owned(),
            device_uri: "mock://watchdog".to_owned(),
            container_id: "inventory".to_owned(),
            asset_category: "servant".to_owned(),
            max_pages: 5,
            single_page: false,
            skip_materials: true,
            auto_navigate: false,
            apply_in_game_filter: false,
            auto_detect_capacity: false,
            fallback_capacity_limit: 1000,
            overflow_allowance: 100,
            safety_margin_pages: 20,
            pack_path: None,
            output_json_path: None,
            output_csv_path: None,
            overlay_output_path: None,
        };

        let res = scan_inventory_with_driver(
            &driver,
            "mock_replay".to_owned(),
            None,
            &params,
            &ledger,
            None,
            false,
            |_, _| {},
            |_| {},
        )
        .await;
        assert!(res.is_err(), "persistent mid-scan modal must abort scan");
        // Verify ZERO partial snapshot rows were written to SQLite ledger
        let saved = ledger.query_latest_assets(&acc, "inventory", None).unwrap();
        assert!(
            saved.is_empty(),
            "aborted mid-scan must not commit partial snapshot"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
