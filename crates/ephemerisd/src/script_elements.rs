//! Visual element asset workspace, live/local screenshot auto-extraction, manual cropping,
//! single-file shareable script bundling, and guarded `If` / `PriorityLoop` / `UiAction` runtime.

use crate::ai_assistant::{
    consult_script_ai_action, evaluate_ai_boolean_judgment, ScriptAiVerdict,
};
use crate::mm_runner::load_mm_anchor_profile;
use crate::mm_templates::{gem_cost_state, GemCostState};
use crate::pcr_runner::load_pcr_anchor_profile;
use crate::runtime_log::{log_info, log_warn};
use crate::script_runner::save_script_json;
use anyhow::{Context, Result};
use core_engine::{
    validate_script, ConditionMatchMode, ScriptElementAsset, ScriptRect, TaskScript,
    VisualCondition, SCRIPT_SCHEMA_VERSION_V2,
};
use core_hal::{
    decode_png_bytes_to_rgba, encode_rgba_to_png, open_live_driver, open_live_driver_for,
    AppDisplayHint, DeviceDriver, OpenedLiveDriver, RgbaFrame, ViewportCalibrator,
};
use core_ipc::{
    ExtractedElementCandidateDto, ScriptCaptureExtractParams, ScriptCaptureExtractResult,
    ScriptCropElementParams, ScriptDeleteElementParams, ScriptElementAssetDto,
    ScriptExportBundleParams, ScriptExportBundleResult, ScriptForbiddenZoneDto,
    ScriptImportBundleParams, ScriptImportBundleResult, ScriptListElementsParams,
    ScriptListElementsResult, ScriptRecentCaptureDto, ScriptRectDto,
};
use core_ledger::now_epoch_ms;
use core_vision::{
    analyze_region_as_element, compute_warm_gold_ratio, crop_logical_rect_rgba,
    default_search_window_for_rect, detect_diamond_icon_in_rect, detect_red_dot_in_rect,
    extract_ui_elements, find_glyph, is_button_enabled, sample_region_color_stats,
    sanitize_logical_rect, GlyphMatch, GlyphTemplate, UiElementKind,
};
use ephemeris_plugin_sdk::{LogicalPoint, LogicalRect};
use game_mementomori::{
    inspect_mm_frame, point_in_vip_purchase_zone, MmAnchorProfile, MmScreenState,
};
use game_pcr_tw::PcrAnchorProfile;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::sync::watch;

/// Persistent metadata stored alongside `<data_root>/script_assets/elements/<game_id>/<id>.png`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredElementMeta {
    id: String,
    name: String,
    game_id: String,
    kind: String,
    rect: ScriptRectDto,
    search_rect: ScriptRectDto,
    min_score: f32,
    relative_png_path: String,
    glyph_valid: bool,
    is_gold_active: bool,
    has_red_dot: bool,
    has_diamond_icon: bool,
    in_forbidden_zone: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forbidden_zone_id: Option<String>,
    updated_at_ms: i64,
}

pub fn normalize_game_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mm" | "mementomori" | "game-mementomori" => "game-mementomori",
        "pcr" | "pcr-tw" | "princessconnect" | "game-pcr-tw" => "game-pcr-tw",
        _ => "game-fgo-cn",
    }
}

fn is_safe_slug(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn sanitize_slug_or_default(raw: Option<&str>, kind: &str, rect: LogicalRect) -> String {
    if let Some(s) = raw {
        let cleaned: String = s
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .take(56)
            .collect();
        let trimmed = cleaned.trim_matches('_');
        if !trimmed.is_empty() && is_safe_slug(trimmed) {
            return trimmed.to_owned();
        }
    }
    let cx = (rect.x + rect.width * 0.5).round() as i32;
    let cy = (rect.y + rect.height * 0.5).round() as i32;
    let ts = (now_epoch_ms().unsigned_abs() % 100_000) as u32;
    let prefix = match kind {
        "title_header" => "hdr",
        "badge_indicator" => "badge",
        "price_guard" => "price",
        _ => "btn",
    };
    format!("{prefix}_{cx}_{cy}_{ts}")
}

pub fn to_logical_rect(r: ScriptRectDto) -> LogicalRect {
    LogicalRect::new(r.x, r.y, r.width, r.height)
}

pub fn script_rect_to_logical(r: ScriptRect) -> LogicalRect {
    LogicalRect::new(r.x, r.y, r.width, r.height)
}

pub fn from_logical_rect(r: LogicalRect) -> ScriptRectDto {
    ScriptRectDto {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    }
}

pub fn to_engine_rect(r: ScriptRectDto) -> ScriptRect {
    ScriptRect::new(r.x, r.y, r.width, r.height)
}

/// Opens the live device driver bound to the appropriate virtual display on MuMu 12.
pub async fn open_driver_for_game(device_uri: &str, game_id: &str) -> Result<OpenedLiveDriver> {
    match normalize_game_id(game_id) {
        "game-mementomori" => {
            Ok(open_live_driver_for(device_uri, &AppDisplayHint::MEMENTO_MORI).await?)
        }
        "game-pcr-tw" => Ok(open_live_driver_for(device_uri, &AppDisplayHint::PCR_TW).await?),
        _ => Ok(open_live_driver(device_uri).await?),
    }
}

/// Captures one frame from `driver` and normalizes it to canonical `1920x1080` RGBA8.
pub async fn capture_normalized_1080p(driver: &dyn DeviceDriver) -> Result<RgbaFrame> {
    let raw = driver.capture_rgba_frame().await?;
    normalize_rgba_to_1080p(raw)
}

pub fn normalize_rgba_to_1080p(frame: RgbaFrame) -> Result<RgbaFrame> {
    if frame.width == 1920 && frame.height == 1080 {
        return Ok(frame);
    }
    let cal = ViewportCalibrator::calibrate_frame(&frame)?;
    Ok(ViewportCalibrator::normalize_frame_to_1080p(
        &frame,
        &cal.transform,
    )?)
}

/// Returns the hard-blocked constitutional forbidden zones for `game_id` in `1920x1080` space.
pub fn forbidden_zones_for_game(data_root: &Path, game_id: &str) -> Vec<ScriptForbiddenZoneDto> {
    match normalize_game_id(game_id) {
        "game-mementomori" => {
            let profile = load_mm_anchor_profile(data_root)
                .unwrap_or_else(|_| MmAnchorProfile::default_global_zh_tw());
            profile
                .forbidden_zones
                .into_iter()
                .map(|z| ScriptForbiddenZoneDto {
                    id: z.id,
                    label: z.label,
                    rect: from_logical_rect(z.rect),
                })
                .collect()
        }
        "game-pcr-tw" => {
            let profile = load_pcr_anchor_profile(data_root)
                .unwrap_or_else(|_| PcrAnchorProfile::default_tw_sonet());
            profile
                .forbidden_zones
                .into_iter()
                .map(|z| ScriptForbiddenZoneDto {
                    id: z.id,
                    label: z.label,
                    rect: from_logical_rect(z.rect),
                })
                .collect()
        }
        _ => vec![
            ScriptForbiddenZoneDto {
                id: "fgo_card_detail_lock_toggle".into(),
                label: "FEAT-SAFE-01 卡牌详情左上锁头区（严禁自定义脚本触发解锁）".into(),
                rect: ScriptRectDto {
                    x: 36.0,
                    y: 128.0,
                    width: 224.0,
                    height: 140.0,
                },
            },
            ScriptForbiddenZoneDto {
                id: "fgo_saint_quartz_topup".into(),
                label: "顶部圣晶石购买充值入口禁区".into(),
                rect: ScriptRectDto {
                    x: 1540.0,
                    y: 12.0,
                    width: 250.0,
                    height: 76.0,
                },
            },
        ],
    }
}

pub fn find_forbidden_zone_for_point(
    zones: &[ScriptForbiddenZoneDto],
    pt: LogicalPoint,
) -> Option<&ScriptForbiddenZoneDto> {
    zones.iter().find(|z| to_logical_rect(z.rect).contains(pt))
}

pub fn find_forbidden_zone_for_rect(
    zones: &[ScriptForbiddenZoneDto],
    rect: LogicalRect,
) -> Option<&ScriptForbiddenZoneDto> {
    let center = LogicalPoint::new(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
    if let Some(z) = find_forbidden_zone_for_point(zones, center) {
        return Some(z);
    }
    zones.iter().find(|z| {
        let zr = to_logical_rect(z.rect);
        let x0 = rect.x.max(zr.x);
        let y0 = rect.y.max(zr.y);
        let x1 = (rect.x + rect.width).min(zr.x + zr.width);
        let y1 = (rect.y + rect.height).min(zr.y + zr.height);
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        let inter = (x1 - x0) * (y1 - y0);
        let area = (rect.width * rect.height).max(1.0);
        (inter / area) >= 0.35
    })
}

fn script_assets_root(data_root: &Path) -> PathBuf {
    data_root.join("script_assets")
}

fn prune_old_candidate_dirs(candidates_root: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(candidates_root) else {
        return;
    };
    let mut dirs: Vec<(i64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() {
                return None;
            }
            let ts = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            Some((ts, p))
        })
        .collect();
    if dirs.len() <= keep {
        return;
    }
    dirs.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old) in dirs.into_iter().skip(keep) {
        let _ = std::fs::remove_dir_all(old);
    }
}

/// Captures a live frame for `params.game_id` (or loads `params.source_image_path`), normalizes
/// it to `1920x1080`, saves the screenshot, and auto-detects & crops candidate UI elements.
pub async fn capture_and_extract_elements(
    data_root: &Path,
    params: &ScriptCaptureExtractParams,
) -> Result<ScriptCaptureExtractResult> {
    let game_id = normalize_game_id(&params.game_id).to_owned();
    let assets_root = script_assets_root(data_root);
    let captures_dir = assets_root.join("captures").join(&game_id);
    std::fs::create_dir_all(&captures_dir)?;

    let ts = now_epoch_ms().unsigned_abs();
    let capture_id = format!("cap_{ts}");

    let (norm_frame, image_path, transport) = if let Some(src) = params
        .source_image_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let src_path = PathBuf::from(src);
        let raw_bytes = std::fs::read(&src_path)
            .with_context(|| format!("读取本地截图失败: {}", src_path.display()))?;
        let decoded = decode_png_bytes_to_rgba(&raw_bytes, 0)
            .with_context(|| format!("解码 PNG 截图失败: {}", src_path.display()))?;
        let already_in_captures =
            src_path.starts_with(&captures_dir) && decoded.width == 1920 && decoded.height == 1080;
        let norm = normalize_rgba_to_1080p(decoded)?;
        let saved_path = if already_in_captures {
            src_path
        } else {
            let dst = captures_dir.join(format!("{capture_id}.png"));
            encode_rgba_to_png(&norm, &dst)?;
            dst
        };
        (norm, saved_path, "local_png_1080p".to_owned())
    } else {
        let uri = params
            .device_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .context("请先连接模拟器设备或选择加载本地截图")?;
        let opened = open_driver_for_game(uri, &game_id).await?;
        let transport = opened.transport.clone();
        let norm = capture_normalized_1080p(opened.driver.as_ref()).await?;
        let dst = captures_dir.join(format!("{capture_id}.png"));
        encode_rgba_to_png(&norm, &dst)?;
        (norm, dst, transport)
    };

    let candidates_root = assets_root.join("candidates");
    let cand_dir = candidates_root.join(&capture_id);
    std::fs::create_dir_all(&cand_dir)?;
    prune_old_candidate_dirs(&candidates_root, 8);

    let forbidden_zones = forbidden_zones_for_game(data_root, &game_id);
    let extracted = extract_ui_elements(&norm_frame.data, norm_frame.width, norm_frame.height);

    let mut candidates = Vec::with_capacity(extracted.len());
    for item in extracted {
        let Some((crop_rgba, cw, ch)) = crop_logical_rect_rgba(
            &norm_frame.data,
            norm_frame.width,
            norm_frame.height,
            item.rect,
        ) else {
            continue;
        };
        let crop_frame = RgbaFrame {
            width: cw,
            height: ch,
            data: crop_rgba,
            timestamp_ms: 0,
        };
        let crop_path = cand_dir.join(format!("{}.png", item.candidate_id));
        if encode_rgba_to_png(&crop_frame, &crop_path).is_err() {
            continue;
        }
        let hit_zone = find_forbidden_zone_for_rect(&forbidden_zones, item.rect);
        candidates.push(ExtractedElementCandidateDto {
            candidate_id: item.candidate_id,
            kind: item.kind.as_str().to_owned(),
            suggested_usage: item.suggested_usage.as_str().to_owned(),
            suggested_label: item.suggested_label,
            rect: from_logical_rect(item.rect),
            search_rect: from_logical_rect(item.search_rect),
            confidence: item.confidence,
            glyph_valid: item.glyph_valid,
            recommended_min_score: item.recommended_min_score,
            is_gold_active: item.is_gold_active,
            button_enabled: item.button_enabled,
            has_red_dot: item.has_red_dot,
            has_diamond_icon: item.has_diamond_icon,
            crop_png_path: crop_path.to_string_lossy().into_owned(),
            forbidden_zone_id: hit_zone.map(|z| z.id.clone()),
            forbidden_reason: hit_zone.map(|z| z.label.clone()),
        });
    }

    log_info(
        "script",
        format!(
            "已截取并分析 `{game_id}` 画面 ({}x{} · {transport}) -> 自动提取 {} 个候选元素",
            norm_frame.width,
            norm_frame.height,
            candidates.len()
        ),
    );

    Ok(ScriptCaptureExtractResult {
        capture_id,
        game_id,
        image_path: image_path.to_string_lossy().into_owned(),
        transport,
        width: norm_frame.width,
        height: norm_frame.height,
        candidates,
        forbidden_zones,
    })
}

/// Crops an auto-detected or manually drawn `1920x1080` region from `params.image_path` and saves
/// it into the persistent `<data_root>/script_assets/elements/<game_id>/` library.
pub fn crop_and_save_element(
    data_root: &Path,
    params: &ScriptCropElementParams,
) -> Result<ScriptElementAssetDto> {
    let game_id = normalize_game_id(&params.game_id).to_owned();
    let img_path = PathBuf::from(params.image_path.trim());
    let raw_bytes = std::fs::read(&img_path)
        .with_context(|| format!("读取源截图失败: {}", img_path.display()))?;
    let decoded = decode_png_bytes_to_rgba(&raw_bytes, 0)
        .with_context(|| format!("解码源截图失败: {}", img_path.display()))?;
    let norm = normalize_rgba_to_1080p(decoded)?;

    let ui_kind = UiElementKind::from_str_lossy(&params.kind);
    let clean_rect = sanitize_logical_rect(to_logical_rect(params.rect), 16.0, 16.0)
        .context("裁剪框坐标无效")?;
    let elem_id =
        sanitize_slug_or_default(params.element_id.as_deref(), ui_kind.as_str(), clean_rect);
    let pad_x = params.pad_x.unwrap_or(36.0).clamp(0.0, 320.0);
    let pad_y = params.pad_y.unwrap_or(28.0).clamp(0.0, 240.0);
    let name = if params.name.trim().is_empty() {
        elem_id.clone()
    } else {
        params.name.trim().to_owned()
    };

    let analyzed = analyze_region_as_element(
        &norm.data,
        norm.width,
        norm.height,
        &elem_id,
        ui_kind,
        Some(name.clone()),
        clean_rect,
        pad_x,
        pad_y,
        1.0,
    )
    .context("无法分析所选区域像素")?;

    let (crop_rgba, cw, ch) =
        crop_logical_rect_rgba(&norm.data, norm.width, norm.height, analyzed.rect)
            .context("裁剪区域超出画面范围")?;
    let crop_frame = RgbaFrame {
        width: cw,
        height: ch,
        data: crop_rgba,
        timestamp_ms: 0,
    };

    let elem_dir = script_assets_root(data_root)
        .join("elements")
        .join(&game_id);
    std::fs::create_dir_all(&elem_dir)?;
    let png_path = elem_dir.join(format!("{elem_id}.png"));
    let meta_path = elem_dir.join(format!("{elem_id}.json"));
    encode_rgba_to_png(&crop_frame, &png_path)?;

    let zones = forbidden_zones_for_game(data_root, &game_id);
    let hit_zone = find_forbidden_zone_for_rect(&zones, analyzed.rect);
    let min_score = params
        .min_score
        .unwrap_or(analyzed.recommended_min_score)
        .clamp(0.45, 0.98);
    let relative_png_path = format!("elements/{game_id}/{elem_id}.png");
    let updated_at_ms = now_epoch_ms();

    let meta = StoredElementMeta {
        id: elem_id.clone(),
        name: name.clone(),
        game_id: game_id.clone(),
        kind: ui_kind.as_str().to_owned(),
        rect: from_logical_rect(analyzed.rect),
        search_rect: from_logical_rect(default_search_window_for_rect(analyzed.rect, pad_x, pad_y)),
        min_score,
        relative_png_path: relative_png_path.clone(),
        glyph_valid: analyzed.glyph_valid,
        is_gold_active: analyzed.is_gold_active,
        has_red_dot: analyzed.has_red_dot,
        has_diamond_icon: analyzed.has_diamond_icon,
        in_forbidden_zone: hit_zone.is_some(),
        forbidden_zone_id: hit_zone.map(|z| z.id.clone()),
        updated_at_ms,
    };
    std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;

    log_info(
        "script",
        format!(
            "已保存裁剪元素 `{elem_id}` ({name} · {}) -> {}",
            meta.kind,
            png_path.display()
        ),
    );

    Ok(meta_to_dto(meta, png_path))
}

fn meta_to_dto(meta: StoredElementMeta, png_path: PathBuf) -> ScriptElementAssetDto {
    ScriptElementAssetDto {
        id: meta.id,
        name: meta.name,
        game_id: meta.game_id,
        kind: meta.kind,
        rect: meta.rect,
        search_rect: meta.search_rect,
        min_score: meta.min_score,
        png_path: png_path.to_string_lossy().into_owned(),
        relative_png_path: meta.relative_png_path,
        glyph_valid: meta.glyph_valid,
        is_gold_active: meta.is_gold_active,
        has_red_dot: meta.has_red_dot,
        has_diamond_icon: meta.has_diamond_icon,
        in_forbidden_zone: meta.in_forbidden_zone,
        forbidden_zone_id: meta.forbidden_zone_id,
        updated_at_ms: meta.updated_at_ms,
    }
}

/// Lists saved cropped element assets and recent `1920x1080` captures.
pub fn list_script_elements(
    data_root: &Path,
    params: &ScriptListElementsParams,
) -> Result<ScriptListElementsResult> {
    let assets_root = script_assets_root(data_root);
    let elements_root = assets_root.join("elements");
    let captures_root = assets_root.join("captures");
    std::fs::create_dir_all(&elements_root)?;
    std::fs::create_dir_all(&captures_root)?;

    let filter_game = params
        .game_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all")
        .map(normalize_game_id);

    let game_dirs: Vec<String> = match filter_game {
        Some(g) => vec![g.to_owned()],
        None => vec![
            "game-fgo-cn".to_owned(),
            "game-mementomori".to_owned(),
            "game-pcr-tw".to_owned(),
        ],
    };

    let mut elements = Vec::new();
    let mut recent_captures = Vec::new();

    for gid in &game_dirs {
        let edir = elements_root.join(gid);
        if edir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&edir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("json") {
                        continue;
                    }
                    let Ok(raw) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    let Ok(meta) = serde_json::from_str::<StoredElementMeta>(&raw) else {
                        continue;
                    };
                    let png_path = edir.join(format!("{}.png", meta.id));
                    if png_path.is_file() {
                        elements.push(meta_to_dto(meta, png_path));
                    }
                }
            }
        }

        let cdir = captures_root.join(gid);
        if cdir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&cdir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("png") {
                        continue;
                    }
                    let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let updated_at_ms = entry
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    recent_captures.push(ScriptRecentCaptureDto {
                        file_name: fname.to_owned(),
                        game_id: gid.clone(),
                        image_path: path.to_string_lossy().into_owned(),
                        updated_at_ms,
                    });
                }
            }
        }
    }

    elements.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    recent_captures.sort_by_key(|a| std::cmp::Reverse(a.updated_at_ms));
    recent_captures.truncate(24);

    Ok(ScriptListElementsResult {
        elements_dir: elements_root.to_string_lossy().into_owned(),
        captures_dir: captures_root.to_string_lossy().into_owned(),
        elements,
        recent_captures,
    })
}

pub fn delete_script_element(data_root: &Path, params: &ScriptDeleteElementParams) -> Result<bool> {
    if !is_safe_slug(&params.element_id) {
        anyhow::bail!("非法的元素 ID `{}`", params.element_id);
    }
    let gid = normalize_game_id(&params.game_id);
    let edir = script_assets_root(data_root).join("elements").join(gid);
    let png = edir.join(format!("{}.png", params.element_id));
    let json = edir.join(format!("{}.json", params.element_id));
    let mut removed = false;
    if png.is_file() {
        std::fs::remove_file(&png)?;
        removed = true;
    }
    if json.is_file() {
        std::fs::remove_file(&json)?;
        removed = true;
    }
    Ok(removed)
}

pub fn dto_to_engine_asset(dto: &ScriptElementAssetDto) -> ScriptElementAsset {
    ScriptElementAsset {
        id: dto.id.clone(),
        name: dto.name.clone(),
        game_id: dto.game_id.clone(),
        kind: dto.kind.clone(),
        rect: to_engine_rect(dto.rect),
        search_rect: to_engine_rect(dto.search_rect),
        min_score: dto.min_score,
        relative_png_path: Some(dto.relative_png_path.clone()),
        inline_png_base64: None,
        in_forbidden_zone: dto.in_forbidden_zone,
        updated_at_ms: dto.updated_at_ms,
    }
}

fn load_stored_element_dto(
    data_root: &Path,
    game_id: &str,
    element_id: &str,
) -> Option<ScriptElementAssetDto> {
    if !is_safe_slug(element_id) {
        return None;
    }
    let gid = normalize_game_id(game_id);
    let edir = script_assets_root(data_root).join("elements").join(gid);
    let meta_path = edir.join(format!("{element_id}.json"));
    let png_path = edir.join(format!("{element_id}.png"));
    let raw = std::fs::read_to_string(&meta_path).ok()?;
    let meta: StoredElementMeta = serde_json::from_str(&raw).ok()?;
    png_path.is_file().then(|| meta_to_dto(meta, png_path))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn decode_base64(input: &str) -> Result<Vec<u8>> {
    let filtered: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if filtered.is_empty() {
        return Ok(Vec::new());
    }
    if !filtered.len().is_multiple_of(4) {
        anyhow::bail!("Base64 长度不是 4 的倍数");
    }
    let val = |c: u8| -> Result<u32> {
        match c {
            b'A'..=b'Z' => Ok(u32::from(c - b'A')),
            b'a'..=b'z' => Ok(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Ok(u32::from(c - b'0') + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => anyhow::bail!("非法的 Base64 字符"),
        }
    };
    let mut out = Vec::with_capacity((filtered.len() / 4) * 3);
    for chunk in filtered.as_chunks::<4>().0 {
        let v0 = val(chunk[0])?;
        let v1 = val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if pad2 && !pad3 {
            anyhow::bail!("非法的 Base64 填充");
        }
        let v2 = if pad2 { 0 } else { val(chunk[2])? };
        let v3 = if pad3 { 0 } else { val(chunk[3])? };
        let triple = (v0 << 18) | (v1 << 12) | (v2 << 6) | v3;
        out.push(((triple >> 16) & 0xFF) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if !pad3 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Exports a `TaskScript` into a single-file shareable JSON bundle with all referenced cropped
/// element PNGs embedded inline as Base64.
pub fn export_script_bundle(
    data_root: &Path,
    params: &ScriptExportBundleParams,
) -> Result<ScriptExportBundleResult> {
    let mut script: TaskScript =
        serde_json::from_value(params.script_json.clone()).context("解析待导出脚本 JSON 失败")?;
    let ref_ids = script.referenced_element_ids();
    if !ref_ids.is_empty() || !script.elements.is_empty() {
        script.schema_version = SCRIPT_SCHEMA_VERSION_V2.to_owned();
    }

    let mut embedded_count = 0usize;
    for eid in &ref_ids {
        if !script.elements.iter().any(|e| e.id == *eid) {
            if let Some(dto) = load_stored_element_dto(data_root, &script.game_id, eid) {
                script.elements.push(dto_to_engine_asset(&dto));
            }
        }
    }

    let assets_root = script_assets_root(data_root);
    for elem in &mut script.elements {
        if elem.inline_png_base64.is_some() {
            embedded_count += 1;
            continue;
        }
        let png_candidate = elem
            .relative_png_path
            .as_deref()
            .filter(|r| !r.contains(".."))
            .map(|r| assets_root.join(r))
            .filter(|p| p.is_file())
            .or_else(|| {
                let gid = normalize_game_id(&elem.game_id);
                let p = assets_root
                    .join("elements")
                    .join(gid)
                    .join(format!("{}.png", elem.id));
                p.is_file().then_some(p)
            });
        if let Some(png_path) = png_candidate {
            let bytes = std::fs::read(&png_path)?;
            elem.inline_png_base64 = Some(encode_base64(&bytes));
            embedded_count += 1;
        }
    }

    let report = validate_script(&script);
    if !report.valid {
        let errs: Vec<String> = report
            .issues
            .iter()
            .map(|i| format!("[{}] {}", i.code, i.message))
            .collect();
        anyhow::bail!("导出前脚本安全校验未通过：{}", errs.join("；"));
    }

    let out_path = PathBuf::from(params.output_path.trim());
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let pretty = serde_json::to_string_pretty(&script)?;
    std::fs::write(&out_path, &pretty)?;

    Ok(ScriptExportBundleResult {
        output_path: out_path.to_string_lossy().into_owned(),
        embedded_element_count: embedded_count,
        bytes_written: pretty.len() as u64,
    })
}

/// Imports a single-file shareable `.ephscript.json` (or plain script JSON), materializes any
/// embedded Base64 element PNGs into `<data_root>/script_assets/elements/`, validates safety
/// guardrails, and optionally saves the script.
pub fn import_script_bundle(
    data_root: &Path,
    params: &ScriptImportBundleParams,
) -> Result<ScriptImportBundleResult> {
    let in_path = PathBuf::from(params.input_path.trim());
    let raw = std::fs::read_to_string(&in_path)
        .with_context(|| format!("读取脚本包失败: {}", in_path.display()))?;
    let mut script: TaskScript =
        serde_json::from_str(&raw).with_context(|| "解析脚本包 JSON 失败")?;

    let pre_report = validate_script(&script);
    if !pre_report.valid {
        let errs: Vec<String> = pre_report
            .issues
            .iter()
            .map(|i| format!("[{}] {}", i.code, i.message))
            .collect();
        anyhow::bail!("导入脚本包安全校验未通过：{}", errs.join("；"));
    }

    let assets_root = script_assets_root(data_root);
    let mut imported_element_count = 0usize;

    for elem in &mut script.elements {
        let gid = normalize_game_id(&elem.game_id).to_owned();
        elem.game_id = gid.clone();
        let zones = forbidden_zones_for_game(data_root, &gid);
        let hit_zone = find_forbidden_zone_for_rect(&zones, script_rect_to_logical(elem.rect));
        elem.in_forbidden_zone = hit_zone.is_some();

        if let Some(b64) = elem.inline_png_base64.take() {
            let png_bytes = decode_base64(&b64)
                .with_context(|| format!("解码元素 `{}` Base64 PNG 失败", elem.id))?;
            let frame = decode_png_bytes_to_rgba(&png_bytes, 0)
                .with_context(|| format!("元素 `{}` 不是有效的 PNG 图像", elem.id))?;
            if frame.width < 8 || frame.height < 8 || frame.width > 640 || frame.height > 640 {
                anyhow::bail!(
                    "元素 `{}` 尺寸 {}x{} 超出安全范围 (8..=640)",
                    elem.id,
                    frame.width,
                    frame.height
                );
            }
            let edir = assets_root.join("elements").join(&gid);
            std::fs::create_dir_all(&edir)?;
            let png_path = edir.join(format!("{}.png", elem.id));
            let meta_path = edir.join(format!("{}.json", elem.id));
            encode_rgba_to_png(&frame, &png_path)?;

            let glyph_valid =
                GlyphTemplate::from_rgba(&frame.data, frame.width, frame.height).is_some();
            let rel = format!("elements/{gid}/{}.png", elem.id);
            elem.relative_png_path = Some(rel.clone());
            let updated_at_ms = now_epoch_ms();
            elem.updated_at_ms = updated_at_ms;

            let meta = StoredElementMeta {
                id: elem.id.clone(),
                name: elem.name.clone(),
                game_id: gid,
                kind: elem.kind.clone(),
                rect: ScriptRectDto {
                    x: elem.rect.x,
                    y: elem.rect.y,
                    width: elem.rect.width,
                    height: elem.rect.height,
                },
                search_rect: ScriptRectDto {
                    x: elem.search_rect.x,
                    y: elem.search_rect.y,
                    width: elem.search_rect.width,
                    height: elem.search_rect.height,
                },
                min_score: elem.min_score,
                relative_png_path: rel,
                glyph_valid,
                is_gold_active: false,
                has_red_dot: false,
                has_diamond_icon: false,
                in_forbidden_zone: elem.in_forbidden_zone,
                forbidden_zone_id: hit_zone.map(|z| z.id.clone()),
                updated_at_ms,
            };
            std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)?;
            imported_element_count += 1;
        }
    }

    // Re-validate after recomputing `in_forbidden_zone` against local game anchor profiles!
    let post_report = validate_script(&script);
    if !post_report.valid {
        let errs: Vec<String> = post_report
            .issues
            .iter()
            .map(|i| format!("[{}] {}", i.code, i.message))
            .collect();
        anyhow::bail!("导入后禁区复核未通过：{}", errs.join("；"));
    }

    let script_val = serde_json::to_value(&script)?;
    let saved_summary = if params.save_script {
        Some(save_script_json(data_root, &script_val)?)
    } else {
        None
    };

    Ok(ScriptImportBundleResult {
        script_json: script_val,
        imported_element_count,
        saved_summary,
    })
}

// ============================================================================
// Runtime Evaluation of `VisualCondition`, `UiAction`, `IfCondition`, `PriorityLoop`
// ============================================================================

pub struct ResolvedRuntimeElement {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub rect: LogicalRect,
    pub search_rect: LogicalRect,
    pub min_score: f32,
    pub template: Option<GlyphTemplate>,
}

pub fn resolve_runtime_element(
    data_root: &Path,
    script: &TaskScript,
    element_id: &str,
) -> Result<ResolvedRuntimeElement> {
    let gid = normalize_game_id(&script.game_id);
    let inline_meta = script.elements.iter().find(|e| e.id == element_id);
    let stored_dto = load_stored_element_dto(data_root, gid, element_id);

    let (name, kind, rect, search_rect, min_score, png_bytes) = if let Some(dto) = stored_dto {
        let bytes = std::fs::read(&dto.png_path)
            .with_context(|| format!("读取元素 PNG 失败: {}", dto.png_path))?;
        (
            dto.name,
            dto.kind,
            to_logical_rect(dto.rect),
            to_logical_rect(dto.search_rect),
            dto.min_score,
            Some(bytes),
        )
    } else if let Some(asset) = inline_meta {
        let bytes = if let Some(b64) = &asset.inline_png_base64 {
            Some(decode_base64(b64)?)
        } else if let Some(rel) = &asset.relative_png_path {
            let p = script_assets_root(data_root).join(rel);
            p.is_file().then(|| std::fs::read(p).ok()).flatten()
        } else {
            None
        };
        (
            asset.name.clone(),
            asset.kind.clone(),
            script_rect_to_logical(asset.rect),
            script_rect_to_logical(asset.search_rect),
            asset.min_score,
            bytes,
        )
    } else {
        anyhow::bail!("找不到裁剪元素 `{element_id}`（请先在右侧画布裁剪保存或导入分享包）");
    };

    let template = png_bytes
        .as_deref()
        .and_then(|b| decode_png_bytes_to_rgba(b, 0).ok())
        .and_then(|f| GlyphTemplate::from_rgba(&f.data, f.width, f.height));

    Ok(ResolvedRuntimeElement {
        id: element_id.to_owned(),
        name,
        kind,
        rect,
        search_rect,
        min_score,
        template,
    })
}

/// Crops an optional `element_id`'s reference bounding box from `frame` as a focused `RgbaFrame` for VLM prompts.
pub fn crop_focus_element_frame(
    data_root: &Path,
    script: &TaskScript,
    frame: &RgbaFrame,
    element_id: Option<&str>,
) -> Option<RgbaFrame> {
    let eid = element_id?.trim();
    if eid.is_empty() {
        return None;
    }
    let elem = resolve_runtime_element(data_root, script, eid).ok()?;
    let (data, width, height) =
        crop_logical_rect_rgba(&frame.data, frame.width, frame.height, elem.rect)?;
    Some(RgbaFrame {
        width,
        height,
        data,
        timestamp_ms: frame.timestamp_ms,
    })
}

/// Checks pixel-level zero-paid-currency guard around a proposed tap point `(x, y)`.
pub fn verify_point_zero_paid_currency(
    script_game_id: &str,
    frame: &RgbaFrame,
    pt: LogicalPoint,
    allow_cancel_escape: bool,
) -> Result<()> {
    let probe_rect = LogicalRect::new(
        (pt.x - 64.0).clamp(0.0, 1920.0),
        (pt.y - 34.0).clamp(0.0, 1080.0),
        128.0,
        68.0,
    );
    let has_diamond =
        detect_diamond_icon_in_rect(&frame.data, frame.width, frame.height, probe_rect)
            .diamond_detected;
    let is_top_right_close = pt.x >= 1720.0 && pt.y <= 145.0;
    let mm_paid_dialog = normalize_game_id(script_game_id) == "game-mementomori"
        && !(allow_cancel_escape || is_top_right_close)
        && gem_cost_state(frame) == GemCostState::Paid;
    if normalize_game_id(script_game_id) == "game-mementomori" {
        if let Some(vip_zone) = point_in_vip_purchase_zone(pt) {
            let diag = inspect_mm_frame(
                &frame.data,
                frame.width,
                frame.height,
                &MmAnchorProfile::default_global_zh_tw(),
            );
            if diag.screen_state == MmScreenState::VipPrivileges {
                anyhow::bail!(
                    "VIP 场景付费禁区拦截：坐标 ({:.0},{:.0}) 落入 `{}` ({})",
                    pt.x,
                    pt.y,
                    vip_zone.id,
                    vip_zone.label
                );
            }
        }
    }
    if has_diamond || mm_paid_dialog {
        anyhow::bail!(
            "零付费货币像素护栏拦截：坐标 ({:.0},{:.0}) 检测到钻石消耗 (局部钻石={}, 付费确认框={})",
            pt.x,
            pt.y,
            has_diamond,
            mm_paid_dialog
        );
    }
    Ok(())
}

/// Evaluates a group of `VisualCondition`s on a normalized `1920x1080` `RgbaFrame`.
pub async fn evaluate_condition_group(
    data_root: &Path,
    script: &TaskScript,
    frame: &RgbaFrame,
    match_mode: ConditionMatchMode,
    conditions: &[VisualCondition],
    explicit_ai_budget: &AtomicU32,
) -> Result<(bool, String)> {
    let mut notes = Vec::with_capacity(conditions.len());
    let mut results = Vec::with_capacity(conditions.len());

    for cond in conditions {
        let (matched, note) =
            evaluate_single_condition(data_root, script, frame, cond, explicit_ai_budget).await?;
        notes.push(note);
        results.push(matched);
    }

    let overall = match match_mode {
        ConditionMatchMode::All => results.iter().all(|b| *b),
        ConditionMatchMode::Any => results.iter().any(|b| *b),
    };
    Ok((overall, notes.join(" · ")))
}

async fn evaluate_single_condition(
    data_root: &Path,
    script: &TaskScript,
    frame: &RgbaFrame,
    cond: &VisualCondition,
    explicit_ai_budget: &AtomicU32,
) -> Result<(bool, String)> {
    match cond {
        VisualCondition::ElementPresent {
            element_id,
            min_score,
            search_rect,
            require_active_gold,
            require_enabled,
            negate,
        } => {
            let elem = resolve_runtime_element(data_root, script, element_id)?;
            let tpl = elem
                .template
                .as_ref()
                .with_context(|| format!("元素 `{element_id}` 缺乏足够的字形纹理，无法用于模板匹配（可改用颜色/红点条件）"))?;
            let search = search_rect
                .map(script_rect_to_logical)
                .unwrap_or(elem.search_rect);
            let threshold = min_score.unwrap_or(elem.min_score).clamp(0.40, 0.99);
            let hit: Option<GlyphMatch> = find_glyph(
                &frame.data,
                frame.width,
                frame.height,
                tpl,
                search,
                threshold,
            );
            let (mut ok, detail) = if let Some(m) = hit {
                let matched_rect = LogicalRect::new(
                    (m.center.x - elem.rect.width * 0.5).clamp(0.0, 1920.0),
                    (m.center.y - elem.rect.height * 0.5).clamp(0.0, 1080.0),
                    elem.rect.width,
                    elem.rect.height,
                );
                let gold_ok = if *require_active_gold {
                    compute_warm_gold_ratio(&frame.data, frame.width, frame.height, matched_rect).0
                } else {
                    true
                };
                let enabled_ok = if *require_enabled {
                    is_button_enabled(&frame.data, frame.width, frame.height, matched_rect).enabled
                } else {
                    true
                };
                (
                    gold_ok && enabled_ok,
                    format!(
                        "{element_id}=命中({:.0},{:.0},score={:.2}{}{})",
                        m.center.x,
                        m.center.y,
                        m.score,
                        if *require_active_gold {
                            if gold_ok {
                                ",金色✓"
                            } else {
                                ",置灰✗"
                            }
                        } else {
                            ""
                        },
                        if *require_enabled {
                            if enabled_ok {
                                ",激活✓"
                            } else {
                                ",未激活✗"
                            }
                        } else {
                            ""
                        }
                    ),
                )
            } else {
                (false, format!("{element_id}=未出现(<{threshold:.2})"))
            };
            if *negate {
                ok = !ok;
            }
            Ok((
                ok,
                if *negate {
                    format!("NOT({detail})->{ok}")
                } else {
                    detail
                },
            ))
        }
        VisualCondition::RedDotPresent {
            element_id,
            rect,
            negate,
        } => {
            let target_rect =
                resolve_condition_rect(data_root, script, element_id.as_deref(), *rect)?;
            let probe = detect_red_dot_in_rect(&frame.data, frame.width, frame.height, target_rect);
            let ok = if *negate {
                !probe.present
            } else {
                probe.present
            };
            Ok((
                ok,
                format!(
                    "红点({}px,ratio={:.3})->{}",
                    probe.red_pixel_count, probe.red_ratio, ok
                ),
            ))
        }
        VisualCondition::NoPaidDiamond { element_id, rect } => {
            let check_rect = if element_id.is_some() || rect.is_some() {
                Some(resolve_condition_rect(
                    data_root,
                    script,
                    element_id.as_deref(),
                    *rect,
                )?)
            } else {
                None
            };
            let rect_diamond = check_rect.is_some_and(|r| {
                detect_diamond_icon_in_rect(&frame.data, frame.width, frame.height, r)
                    .diamond_detected
            });
            let dialog_paid = normalize_game_id(&script.game_id) == "game-mementomori"
                && gem_cost_state(frame) == GemCostState::Paid;
            let safe = !rect_diamond && !dialog_paid;
            Ok((
                safe,
                format!(
                    "零花钻校验={} (局部钻石={}, 付费弹窗={})",
                    safe, rect_diamond, dialog_paid
                ),
            ))
        }
        VisualCondition::RegionActive {
            element_id,
            rect,
            mode,
            negate,
        } => {
            let target_rect =
                resolve_condition_rect(data_root, script, element_id.as_deref(), *rect)?;
            let mut active = match mode.as_str() {
                "gold" => {
                    compute_warm_gold_ratio(&frame.data, frame.width, frame.height, target_rect).0
                }
                "enabled" => {
                    is_button_enabled(&frame.data, frame.width, frame.height, target_rect).enabled
                }
                "bright" => {
                    sample_region_color_stats(&frame.data, frame.width, frame.height, target_rect)
                        .mean_luma
                        >= 165.0
                }
                "dark" => {
                    sample_region_color_stats(&frame.data, frame.width, frame.height, target_rect)
                        .mean_luma
                        <= 75.0
                }
                _ => false,
            };
            if *negate {
                active = !active;
            }
            Ok((active, format!("区域[{mode}]={active}")))
        }
        VisualCondition::AiJudge {
            prompt,
            element_id,
            negate,
        } => {
            if !try_consume_atomic_budget(explicit_ai_budget) {
                anyhow::bail!("单次脚本运行的 AI 动态判断调用次数已达安全上限");
            }
            let focus = crop_focus_element_frame(data_root, script, frame, element_id.as_deref());
            let (mut matched, reason) = evaluate_ai_boolean_judgment(
                data_root,
                &script.game_id,
                frame,
                focus.as_ref(),
                prompt,
            )
            .await?;
            if *negate {
                matched = !matched;
            }
            Ok((matched, format!("AI判断={matched}({reason})")))
        }
    }
}

/// Atomically decrements `budget` by 1 when `budget > 0`, returning `true` if a token was consumed.
pub(crate) fn try_consume_atomic_budget(budget: &AtomicU32) -> bool {
    let mut cur = budget.load(Ordering::SeqCst);
    while cur > 0 {
        match budget.compare_exchange(cur, cur - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(actual) => cur = actual,
        }
    }
    false
}

fn resolve_condition_rect(
    data_root: &Path,
    script: &TaskScript,
    element_id: Option<&str>,
    rect: Option<ScriptRect>,
) -> Result<LogicalRect> {
    if let Some(r) = rect {
        return Ok(script_rect_to_logical(r));
    }
    if let Some(eid) = element_id.filter(|s| !s.trim().is_empty()) {
        let elem = resolve_runtime_element(data_root, script, eid)?;
        return Ok(elem.rect);
    }
    anyhow::bail!("条件未指定 element_id 或 rect")
}

#[allow(clippy::too_many_arguments)]
pub async fn execute_ui_action_on_driver(
    driver: &dyn DeviceDriver,
    data_root: &Path,
    script: &TaskScript,
    dry_run: bool,
    action: &str,
    element_id: Option<&str>,
    search_rect: Option<ScriptRect>,
    min_score: Option<f32>,
    wait_appear_ms: u64,
    post_delay_ms: u64,
    optional: bool,
    require_enabled: bool,
    require_active_gold: bool,
    ai_fallback_on_fail: bool,
    ai_recovery_budget: &AtomicU32,
    cancel_rx: Option<&watch::Receiver<bool>>,
) -> Result<String> {
    let is_cancelled = || cancel_rx.is_some_and(|rx| *rx.borrow());
    let zones = forbidden_zones_for_game(data_root, &script.game_id);

    if action == "tap_outside_dismiss" {
        let safe_pt = LogicalPoint::new(220.0, 260.0);
        if let Some(z) = find_forbidden_zone_for_point(&zones, safe_pt) {
            anyhow::bail!("外侧空白点击落入禁区 `{}` ({})", z.id, z.label);
        }
        if dry_run {
            return Ok("[Dry-Run] 计划点击弹窗外侧安全空白 (220,260)".into());
        }
        driver.tap(safe_pt, Duration::from_millis(75)).await?;
        sleep_cancelable(post_delay_ms, cancel_rx).await;
        return Ok("已点击弹窗外侧安全空白 (220,260)".into());
    }

    let eid = element_id
        .filter(|s| !s.trim().is_empty())
        .context("ui_action 缺少 element_id")?;
    let elem = resolve_runtime_element(data_root, script, eid)?;
    let search = search_rect
        .map(script_rect_to_logical)
        .unwrap_or(elem.search_rect);
    let threshold = min_score.unwrap_or(elem.min_score).clamp(0.40, 0.99);

    let poll_interval_ms = if cfg!(test) { 20 } else { 350 };
    let deadline = Instant::now() + Duration::from_millis(if dry_run { 0 } else { wait_appear_ms });

    let mut matched_target: Option<(LogicalPoint, LogicalRect, f32, RgbaFrame)> = None;
    loop {
        if is_cancelled() {
            anyhow::bail!("收到全局急停信号，已中止动作");
        }
        let frame = capture_normalized_1080p(driver).await?;

        let candidate = if action == "tap_element_center" {
            let center = LogicalPoint::new(
                elem.rect.x + elem.rect.width * 0.5,
                elem.rect.y + elem.rect.height * 0.5,
            );
            Some((center, elem.rect, 1.0))
        } else {
            let tpl = elem.template.as_ref().with_context(|| {
                format!("元素 `{eid}` 无可用字形模板，请重新框选带文字/图标边框的按钮区域")
            })?;
            find_glyph(
                &frame.data,
                frame.width,
                frame.height,
                tpl,
                search,
                threshold,
            )
            .map(|m| {
                let r = LogicalRect::new(
                    (m.center.x - elem.rect.width * 0.5).clamp(0.0, 1920.0),
                    (m.center.y - elem.rect.height * 0.5).clamp(0.0, 1080.0),
                    elem.rect.width,
                    elem.rect.height,
                );
                (m.center, r, m.score)
            })
        };

        if let Some((pt, hit_rect, score)) = candidate {
            let gold_ok = !require_active_gold
                || compute_warm_gold_ratio(&frame.data, frame.width, frame.height, hit_rect).0;
            let enabled_ok = !require_enabled
                || is_button_enabled(&frame.data, frame.width, frame.height, hit_rect).enabled;
            if gold_ok && enabled_ok {
                matched_target = Some((pt, hit_rect, score, frame));
                break;
            }
        }

        if Instant::now() >= deadline {
            break;
        }
        sleep_cancelable(poll_interval_ms, cancel_rx).await;
    }

    let Some((target_pt, target_rect, score, frame)) = matched_target else {
        // Automatic AI Error-Recovery Fallback when configured (`ai_config.json`: enabled + enable_error_recovery)
        if ai_fallback_on_fail && try_consume_atomic_budget(ai_recovery_budget) {
            if let Ok(latest_frame) = capture_normalized_1080p(driver).await {
                let goal = format!(
                    "尝试定位并点击元素 `{}` ({}，类型={})",
                    elem.name, elem.id, elem.kind
                );
                let ctx_msg = format!(
                    "本地字形模板匹配未找到 `{}`（或按钮置灰未激活）。请判断：若被意外奖励/公告弹窗遮挡请点击关闭按钮；若今日已领取/已完成无需操作请返回 skip；若存在付费风险请返回 abort。",
                    elem.name
                );
                match consult_script_ai_action(
                    data_root,
                    &script.game_id,
                    &latest_frame,
                    None,
                    &goal,
                    &ctx_msg,
                    &zones,
                )
                .await
                {
                    Ok(decision) => match decision.verdict {
                        ScriptAiVerdict::Skip => {
                            return Ok(format!(
                                "元素 `{}` 未出现 -> AI 辅助判断安全跳过：{} ({})",
                                elem.name, decision.diagnosis, decision.reason
                            ));
                        }
                        ScriptAiVerdict::Wait(ms) => {
                            if !dry_run {
                                sleep_cancelable(ms, cancel_rx).await;
                            }
                            return Ok(format!(
                                "元素 `{}` 未出现 -> AI 判断画面加载中建议等待 {}ms：{}",
                                elem.name, ms, decision.diagnosis
                            ));
                        }
                        ScriptAiVerdict::Tap(ai_pt) => {
                            let allow_cancel = decision.reason.contains("取消")
                                || decision.reason.contains("关闭")
                                || decision.reason.contains("關閉");
                            verify_point_zero_paid_currency(
                                &script.game_id,
                                &latest_frame,
                                ai_pt,
                                allow_cancel,
                            )?;
                            if dry_run {
                                return Ok(format!(
                                    "[Dry-Run AI 兜底建议] 未见 `{}`，AI 诊断：{} -> 建议点击 ({:.0},{:.0}) ({})",
                                    elem.name, decision.diagnosis, ai_pt.x, ai_pt.y, decision.reason
                                ));
                            }
                            driver.tap(ai_pt, Duration::from_millis(75)).await?;
                            sleep_cancelable(post_delay_ms.max(650), cancel_rx).await;
                            // Retry matching the original element once after AI cleared the obstruction!
                            if let Some(tpl) = elem.template.as_ref() {
                                if let Ok(after_frame) = capture_normalized_1080p(driver).await {
                                    if let Some(m) = find_glyph(
                                        &after_frame.data,
                                        after_frame.width,
                                        after_frame.height,
                                        tpl,
                                        search,
                                        threshold,
                                    ) {
                                        if find_forbidden_zone_for_point(&zones, m.center).is_none()
                                            && verify_point_zero_paid_currency(
                                                &script.game_id,
                                                &after_frame,
                                                m.center,
                                                false,
                                            )
                                            .is_ok()
                                        {
                                            driver.tap(m.center, Duration::from_millis(75)).await?;
                                            sleep_cancelable(post_delay_ms, cancel_rx).await;
                                            return Ok(format!(
                                                "AI 辅助解困点击 ({:.0},{:.0} · {}) 后成功命中 `{}` @ ({:.0},{:.0})",
                                                ai_pt.x,
                                                ai_pt.y,
                                                decision.reason,
                                                elem.name,
                                                m.center.x,
                                                m.center.y
                                            ));
                                        }
                                    }
                                }
                            }
                            return Ok(format!(
                                "AI 辅助执行单步解困点击 ({:.0},{:.0})：{} ({})",
                                ai_pt.x, ai_pt.y, decision.diagnosis, decision.reason
                            ));
                        }
                        ScriptAiVerdict::Abort(msg) => {
                            anyhow::bail!("AI 辅助判断安全中止：{} ({msg})", decision.diagnosis);
                        }
                    },
                    Err(err) => {
                        log_warn("ai", format!("AI 辅助兜底请求未成功，回退常规处理: {err}"));
                    }
                }
            }
        }

        if optional {
            return Ok(format!(
                "元素 `{}` ({}) 未出现或未激活，按可选步骤安全跳过",
                elem.name, elem.id
            ));
        }
        anyhow::bail!(
            "元素 `{}` ({}) 在 {}ms 内未匹配成功 (阈值 {:.2}，Fail-Closed 中止)",
            elem.name,
            elem.id,
            wait_appear_ms,
            threshold
        );
    };

    // Guardrail 1: Forbidden zone check on actual matched tap point (including scene-scoped VIP purchase zones)
    if let Some(zone) = find_forbidden_zone_for_point(&zones, target_pt) {
        log_warn(
            "script",
            format!(
                "安全拦截：元素 `{}` 匹配点 ({:.0},{:.0}) 落入禁区 `{}` ({})",
                elem.id, target_pt.x, target_pt.y, zone.id, zone.label
            ),
        );
        anyhow::bail!(
            "安全护栏拦截：目标点 ({:.0},{:.0}) 位于禁区 `{}` ({})",
            target_pt.x,
            target_pt.y,
            zone.id,
            zone.label
        );
    }
    if normalize_game_id(&script.game_id) == "game-mementomori" {
        if let Some(vip_zone) = point_in_vip_purchase_zone(target_pt) {
            let diag = inspect_mm_frame(
                &frame.data,
                frame.width,
                frame.height,
                &MmAnchorProfile::default_global_zh_tw(),
            );
            if diag.screen_state == MmScreenState::VipPrivileges {
                anyhow::bail!(
                    "安全护栏拦截：当前处于 VIP 特权页，目标点 ({:.0},{:.0}) 位于场景购买禁区 `{}` ({})",
                    target_pt.x,
                    target_pt.y,
                    vip_zone.id,
                    vip_zone.label
                );
            }
        }
    }

    // Guardrail 2: Zero-paid-currency check on target button rect (and MM gem cost dialog)
    let button_has_diamond =
        detect_diamond_icon_in_rect(&frame.data, frame.width, frame.height, target_rect)
            .diamond_detected;
    let is_escape_btn = elem.id.contains("cancel")
        || elem.id.contains("close")
        || elem.name.contains("取消")
        || elem.name.contains("关闭")
        || elem.name.contains("關閉")
        || (target_pt.x >= 1720.0 && target_pt.y <= 145.0);
    let mm_paid_dialog = normalize_game_id(&script.game_id) == "game-mementomori"
        && !is_escape_btn
        && gem_cost_state(&frame) == GemCostState::Paid;

    if button_has_diamond || mm_paid_dialog {
        log_warn(
            "script",
            format!(
                "零花钻护栏拦截：拒绝点击 `{}` (按钮钻石图标={}, 付费确认弹窗={})",
                elem.id, button_has_diamond, mm_paid_dialog
            ),
        );
        anyhow::bail!(
            "零付费货币护栏拦截：目标 `{}` 检测到钻石消耗（button_diamond={}, paid_dialog={}）",
            elem.name,
            button_has_diamond,
            mm_paid_dialog
        );
    }

    if action == "wait_element" {
        return Ok(format!(
            "元素 `{}` 已出现于 ({:.0},{:.0}) [score={:.2}]",
            elem.name, target_pt.x, target_pt.y, score
        ));
    }

    if dry_run {
        return Ok(format!(
            "[Dry-Run 实画面核验通过] 元素 `{}` 命中 ({:.0},{:.0}) [score={:.2} · 禁区与零花钻护栏通过，零触控]",
            elem.name, target_pt.x, target_pt.y, score
        ));
    }

    driver.tap(target_pt, Duration::from_millis(75)).await?;
    sleep_cancelable(post_delay_ms, cancel_rx).await;
    Ok(format!(
        "已点击元素 `{}` @ ({:.0},{:.0}) [score={:.2}]",
        elem.name, target_pt.x, target_pt.y, score
    ))
}

pub async fn sleep_cancelable(ms: u64, cancel_rx: Option<&watch::Receiver<bool>>) {
    if ms == 0 {
        return;
    }
    let step = 100u64;
    let mut rem = ms;
    while rem > 0 {
        if cancel_rx.is_some_and(|rx| *rx.borrow()) {
            break;
        }
        let chunk = rem.min(step);
        tokio::time::sleep(Duration::from_millis(chunk)).await;
        rem -= chunk;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_engine::{PriorityRule, ScriptStep};

    #[test]
    fn base64_roundtrip_handles_arbitrary_lengths() {
        for len in [0usize, 1, 2, 3, 4, 17, 63, 64, 129] {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            let enc = encode_base64(&data);
            let dec = decode_base64(&enc).expect("decode base64");
            assert_eq!(dec, data);
        }
    }

    #[tokio::test]
    async fn capture_extract_crop_and_bundle_roundtrip_works_offline() {
        let tmp = std::env::temp_dir().join(format!("eph_script_elem_test_{}", now_epoch_ms()));
        std::fs::create_dir_all(&tmp).unwrap();

        // Synthesize a 1920x1080 PNG screenshot with a gold button + glyphs + red dot
        let (w, h) = (1920usize, 1080usize);
        let mut rgba = vec![36u8; w * h * 4];
        for y in 880..956 {
            for x in 1500..1740 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[220, 174, 66, 255]);
            }
        }
        for gx in (1530..1710).step_by(18) {
            for y in 896..940 {
                for x in gx..(gx + 4) {
                    let i = (y * w + x) * 4;
                    rgba[i..i + 4].copy_from_slice(&[40, 28, 12, 255]);
                }
            }
        }
        let src_png = tmp.join("source_screen.png");
        encode_rgba_to_png(
            &RgbaFrame {
                width: w as u32,
                height: h as u32,
                data: rgba,
                timestamp_ms: 0,
            },
            &src_png,
        )
        .unwrap();

        // 1. Auto-extract elements from local screenshot
        let extracted = capture_and_extract_elements(
            &tmp,
            &ScriptCaptureExtractParams {
                game_id: "game-mementomori".into(),
                device_uri: None,
                source_image_path: Some(src_png.to_string_lossy().into_owned()),
            },
        )
        .await
        .expect("extract");
        assert!(!extracted.candidates.is_empty());

        // 2. Crop and save the gold button into element library
        let saved_elem = crop_and_save_element(
            &tmp,
            &ScriptCropElementParams {
                game_id: "game-mementomori".into(),
                image_path: extracted.image_path.clone(),
                element_id: Some("mm_test_claim_btn".into()),
                name: "测试金色领取按钮".into(),
                kind: "button".into(),
                rect: ScriptRectDto {
                    x: 1500.0,
                    y: 880.0,
                    width: 240.0,
                    height: 76.0,
                },
                pad_x: Some(36.0),
                pad_y: Some(28.0),
                min_score: Some(0.62),
            },
        )
        .expect("crop save");
        assert!(saved_elem.glyph_valid);
        assert!(saved_elem.is_gold_active);
        assert!(!saved_elem.in_forbidden_zone);

        // 3. Export single-file bundle with embedded Base64 PNG, then import into a clean data root
        let script = TaskScript {
            schema_version: SCRIPT_SCHEMA_VERSION_V2.into(),
            id: "mm-bundle-test".into(),
            name: "单文件打包测试".into(),
            version: "1.0.0".into(),
            game_id: "game-mementomori".into(),
            description: "导出内嵌小图并跨目录导入".into(),
            builtin: false,
            elements: vec![],
            steps: vec![ScriptStep::PriorityLoop {
                label: "测试循环".into(),
                enabled: true,
                max_rounds: 3,
                round_settle_ms: 300,
                rules: vec![PriorityRule {
                    label: "金色领取存在".into(),
                    match_mode: ConditionMatchMode::All,
                    conditions: vec![VisualCondition::ElementPresent {
                        element_id: "mm_test_claim_btn".into(),
                        min_score: Some(0.62),
                        search_rect: None,
                        require_active_gold: true,
                        require_enabled: false,
                        negate: false,
                    }],
                    steps: vec![ScriptStep::UiAction {
                        label: "点击领取".into(),
                        enabled: true,
                        dry_run: true,
                        action: "tap_element".into(),
                        element_id: Some("mm_test_claim_btn".into()),
                        search_rect: None,
                        min_score: None,
                        wait_appear_ms: 500,
                        post_delay_ms: 300,
                        optional: true,
                        require_enabled: false,
                        require_active_gold: true,
                        protect_paid_currency: true,
                        ai_fallback_on_fail: true,
                    }],
                    break_after: true,
                }],
                ai_fallback_when_stuck: true,
            }],
        };

        let bundle_path = tmp.join("exported.ephscript.json");
        let exp = export_script_bundle(
            &tmp,
            &ScriptExportBundleParams {
                script_json: serde_json::to_value(&script).unwrap(),
                output_path: bundle_path.to_string_lossy().into_owned(),
            },
        )
        .expect("export bundle");
        assert_eq!(exp.embedded_element_count, 1);

        let clean_dst = tmp.join("clean_import_root");
        std::fs::create_dir_all(&clean_dst).unwrap();
        let imp = import_script_bundle(
            &clean_dst,
            &ScriptImportBundleParams {
                input_path: bundle_path.to_string_lossy().into_owned(),
                save_script: true,
            },
        )
        .expect("import bundle");
        assert_eq!(imp.imported_element_count, 1);
        assert!(imp.saved_summary.is_some());

        let listed = list_script_elements(&clean_dst, &ScriptListElementsParams::default())
            .expect("list elements");
        assert_eq!(listed.elements.len(), 1);
        assert_eq!(listed.elements[0].id, "mm_test_claim_btn");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
