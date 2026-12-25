//! Optional OpenAI-compatible Multimodal LLM/VLM AI Assistant (`ai.analyze_screen`,
//! `ai.box_advisor`, `ai.get_config`, `ai.save_config`).
//!
//! Strictly advisory & read-only: helps users diagnose unfamiliar game screens, identify
//! `__unknown__` Fail-Closed cards visually, discover `1920x1080` UI button coordinates for
//! new screens/games, and advise on scanned FGO Box strategy — never bypasses lock guards
//! or executes destructive writes autonomously.

use crate::runtime_log::{log_error, log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{decode_png_to_rgba, open_live_driver, RgbaFrame, ViewportCalibrator};
use core_ipc::{
    AiAnalyzeScreenParams, AiAnalyzeScreenResult, AiBoxAdvisorParams, AiBoxAdvisorResult,
    AiConfigDto, AiPointHint, ScriptForbiddenZoneDto,
};
use core_ledger::LedgerStore;
use core_vision::{detect_fgo_screen_state, FgoUiScreenState};
use ephemeris_plugin_sdk::LogicalPoint;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const AI_CONFIG_FILE: &str = "ai_config.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAiConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_provider_name")]
    pub provider_name: String,
    #[serde(default = "default_base_url")]
    pub base_url: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub system_prompt_extra: String,
    #[serde(default = "default_true")]
    pub enable_error_recovery: bool,
    #[serde(default = "default_max_recovery_attempts")]
    pub max_recovery_attempts: u32,
}

fn default_true() -> bool {
    true
}

fn default_max_recovery_attempts() -> u32 {
    3
}

fn default_provider_name() -> String {
    "OpenAI 兼容接口 (Gemini / Qwen-VL / Ollama)".to_owned()
}

fn default_base_url() -> String {
    "https://dashscope.aliyuncs.com/compatible-mode/v1".to_owned()
}

fn default_model() -> String {
    "qwen-vl-max".to_owned()
}

impl Default for StoredAiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider_name: default_provider_name(),
            base_url: default_base_url(),
            model: default_model(),
            api_key: String::new(),
            system_prompt_extra: String::new(),
            enable_error_recovery: true,
            max_recovery_attempts: 3,
        }
    }
}

impl StoredAiConfig {
    /// Converts to a safe client-facing DTO that masks the stored API key.
    pub fn to_masked_dto(&self, data_root: &Path) -> AiConfigDto {
        let masked = mask_api_key(&self.api_key);
        AiConfigDto {
            enabled: self.enabled,
            provider_name: self.provider_name.clone(),
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            api_key: masked,
            has_api_key: !self.api_key.trim().is_empty(),
            system_prompt_extra: self.system_prompt_extra.clone(),
            enable_error_recovery: self.enable_error_recovery,
            max_recovery_attempts: self.max_recovery_attempts.min(5),
            config_path: Some(config_path(data_root).to_string_lossy().into_owned()),
        }
    }
}

fn mask_api_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() <= 8 {
        return "****".to_owned();
    }
    format!("{}****{}", &trimmed[..4], &trimmed[trimmed.len() - 4..])
}

fn config_path(data_root: &Path) -> PathBuf {
    data_root.join(AI_CONFIG_FILE)
}

pub fn load_ai_config(data_root: &Path) -> StoredAiConfig {
    let path = config_path(data_root);
    std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<StoredAiConfig>(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_ai_config(data_root: &Path, incoming: &AiConfigDto) -> Result<AiConfigDto> {
    let mut current = load_ai_config(data_root);
    current.enabled = incoming.enabled;
    if !incoming.provider_name.trim().is_empty() {
        current.provider_name = incoming.provider_name.trim().to_owned();
    }
    if !incoming.base_url.trim().is_empty() {
        current.base_url = incoming.base_url.trim().trim_end_matches('/').to_owned();
    }
    if !incoming.model.trim().is_empty() {
        current.model = incoming.model.trim().to_owned();
    }
    // Preserve existing API key if UI submitted the masked placeholder (`xxxx****yyyy`)
    let key_in = incoming.api_key.trim();
    if !key_in.is_empty() && !key_in.contains("****") {
        current.api_key = key_in.to_owned();
    } else if key_in.is_empty() && !incoming.has_api_key {
        current.api_key.clear();
    }
    current.system_prompt_extra = incoming.system_prompt_extra.trim().to_owned();
    current.enable_error_recovery = incoming.enable_error_recovery;
    current.max_recovery_attempts = incoming.max_recovery_attempts.min(5);

    std::fs::create_dir_all(data_root)?;
    let bytes = serde_json::to_vec_pretty(&current)?;
    std::fs::write(config_path(data_root), bytes)?;
    log_info(
        "ai",
        format!(
            "已保存 AI 配置 ({}): provider={} model={} enabled={} error_recovery={} max_attempts={}",
            config_path(data_root).display(),
            current.provider_name,
            current.model,
            current.enabled,
            current.enable_error_recovery,
            current.max_recovery_attempts
        ),
    );
    Ok(current.to_masked_dto(data_root))
}

/// Captures a live device frame (or loads a PNG), encodes a compact `960x540` JPEG, and queries
/// the configured OpenAI-compatible Vision-Language Model for screen diagnosis / card identification
/// / `1920x1080` clickable button coordinate suggestions.
pub async fn analyze_live_screen_with_ai(
    params: &AiAnalyzeScreenParams,
    data_root: &Path,
) -> Result<AiAnalyzeScreenResult> {
    let cfg = load_ai_config(data_root);
    if cfg.base_url.trim().is_empty() || cfg.model.trim().is_empty() {
        anyhow::bail!("请先在「AI 辅助」页面配置大模型 API Base URL 与模型名称");
    }

    let started = Instant::now();
    let frame = match &params.image_path {
        Some(path) => decode_png_to_rgba(Path::new(path), 0)?,
        None => {
            let opened = open_live_driver(&params.device_uri).await?;
            opened.driver.capture_rgba_frame().await?
        }
    };
    let cal = ViewportCalibrator::calibrate_frame(&frame)?;
    let norm = ViewportCalibrator::normalize_frame_to_1080p(&frame, &cal.transform)?;
    let local_screen = format!(
        "{:?}",
        detect_fgo_screen_state(&norm.data, norm.width, norm.height)
    );

    let jpeg_bytes = encode_frame_preview_jpeg(&norm, 960, 540, 78)?;
    let data_uri = format!("data:image/jpeg;base64,{}", encode_base64(&jpeg_bytes));

    let mut sys_prompt = String::from(
        "你是 Ephemeris (FGO 自动化助手) 的多模态视觉分析专家。输入图片为标准 1920x1080 游戏画面。\
请用简洁中文回答用户问题。如果用户要求定位按钮坐标或识别界面，请在回答末尾附带一个 JSON 代码块：\
```json\n{\"detected_screen\":\"画面名称\",\"points\":[{\"label\":\"按钮名\",\"x\":960,\"y\":540,\"note\":\"用途\"}]}\n```\
其中 x 范围 0..1920，y 范围 0..1080（严格按 1920x1080 坐标系）。",
    );
    if !cfg.system_prompt_extra.is_empty() {
        sys_prompt.push('\n');
        sys_prompt.push_str(&cfg.system_prompt_extra);
    }

    let user_text = format!(
        "本地规则初判界面：{local_screen}\n用户需求：{}",
        params.prompt.trim()
    );

    let payload = json!({
        "model": cfg.model,
        "temperature": 0.2,
        "messages": [
            { "role": "system", "content": sys_prompt },
            {
                "role": "user",
                "content": [
                    { "type": "text", "text": user_text },
                    { "type": "image_url", "image_url": { "url": data_uri } }
                ]
            }
        ]
    });

    log_info(
        "ai",
        format!(
            "开始 AI 识屏分析: device={} local_state={} model={}",
            params.device_uri, local_screen, cfg.model
        ),
    );
    let raw_answer = match call_openai_chat_completions(&cfg, &payload).await {
        Ok(ans) => ans,
        Err(err) => {
            log_error("ai", format!("AI 识屏请求失败 ({}): {err}", cfg.model));
            return Err(err);
        }
    };
    let (detected_screen, suggested_points) =
        extract_structured_ai_hints(&raw_answer).unwrap_or((local_screen, Vec::new()));
    let elapsed_ms = started.elapsed().as_millis() as u64;
    log_info(
        "ai",
        format!(
            "AI 识屏完成: model={} screen={} points={} elapsed={}ms",
            cfg.model,
            detected_screen,
            suggested_points.len(),
            elapsed_ms
        ),
    );

    Ok(AiAnalyzeScreenResult {
        model: cfg.model,
        detected_screen,
        answer: raw_answer,
        suggested_points,
        elapsed_ms,
    })
}

/// Summarizes the account's latest scanned SQLite Box snapshots and queries the configured LLM
/// for read-only Box management / CE bomb / NP / cleanup advice.
pub async fn advise_box_with_ai(
    params: &AiBoxAdvisorParams,
    ledger: &LedgerStore,
) -> Result<AiBoxAdvisorResult> {
    let cfg = load_ai_config(ledger.data_root());
    if cfg.base_url.trim().is_empty() || cfg.model.trim().is_empty() {
        anyhow::bail!("请先在「AI 辅助」页面配置大模型 API Base URL 与模型名称");
    }

    let started = Instant::now();
    let inv = ledger.query_latest_assets(&params.account_profile_id, "inventory", None)?;
    let sa = ledger.query_latest_assets(&params.account_profile_id, "second_archive", None)?;

    let mut by_cat: BTreeMap<String, usize> = BTreeMap::new();
    let mut dup_counts: BTreeMap<(String, String, u8), usize> = BTreeMap::new();
    for rec in inv.iter().chain(sa.iter()) {
        *by_cat.entry(rec.asset_category.clone()).or_default() += 1;
        let name = rec
            .attrs_json
            .get("display_name")
            .and_then(|v| v.as_str())
            .unwrap_or(&rec.asset_id)
            .to_owned();
        *dup_counts
            .entry((rec.asset_category.clone(), name, rec.rarity))
            .or_default() += 1;
    }

    let mut top_dups: Vec<_> = dup_counts
        .into_iter()
        .filter(|((cat, name, _), cnt)| *cnt >= 2 && name != "__unknown__" && cat != "exp")
        .collect();
    top_dups.sort_by_key(|a| std::cmp::Reverse(a.1));
    let dup_summary: Vec<String> = top_dups
        .into_iter()
        .take(40)
        .map(|((cat, name, rar), cnt)| format!("- [{cat}] {rar}★ {name} x{cnt}"))
        .collect();

    let box_context = format!(
        "账号：{} | 现行所持已扫 {} 条 | 灵基保管室已扫 {} 条\n分类统计：{:?}\n重复持有 Top 40：\n{}",
        params.account_profile_id.as_str(),
        inv.len(),
        sa.len(),
        by_cat,
        if dup_summary.is_empty() {
            "（暂无重复记录，请先执行一次盘点）".to_owned()
        } else {
            dup_summary.join("\n")
        }
    );

    let mut sys_prompt = String::from(
        "你是 FGO（命运-冠位指定）资深仓库规划与练度顾问。请基于用户本地已扫描的真实仓库快照给出安全、保守、可执行的中文建议（高星从者/羁绊礼装/活动赠送默认保护，仅对多余低星或明确溢出礼装给出搓丸子/清理建议）。",
    );
    if !cfg.system_prompt_extra.is_empty() {
        sys_prompt.push('\n');
        sys_prompt.push_str(&cfg.system_prompt_extra);
    }

    let payload = json!({
        "model": cfg.model,
        "temperature": 0.3,
        "messages": [
            { "role": "system", "content": sys_prompt },
            {
                "role": "user",
                "content": format!("{box_context}\n\n用户提问：{}", params.question.trim())
            }
        ]
    });

    log_info(
        "ai",
        format!(
            "开始 AI 仓库顾问咨询: account={} inv={} sa={} model={}",
            params.account_profile_id.as_str(),
            inv.len(),
            sa.len(),
            cfg.model
        ),
    );
    let answer = call_openai_chat_completions(&cfg, &payload).await?;
    let elapsed_ms = started.elapsed().as_millis() as u64;
    log_info(
        "ai",
        format!(
            "AI 仓库建议完成: model={} elapsed={}ms",
            cfg.model, elapsed_ms
        ),
    );
    Ok(AiBoxAdvisorResult {
        model: cfg.model,
        answer,
        inventory_count: inv.len(),
        second_archive_count: sa.len(),
        elapsed_ms,
    })
}

async fn call_openai_chat_completions(cfg: &StoredAiConfig, payload: &Value) -> Result<String> {
    let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()?;
    let mut req = client.post(&url).json(payload);
    if !cfg.api_key.trim().is_empty() {
        req = req.bearer_auth(cfg.api_key.trim());
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("requesting LLM endpoint {url}"))?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!(
            "AI 接口返回 HTTP {}：{}",
            status.as_u16(),
            body.chars().take(400).collect::<String>()
        );
    }
    let parsed: Value = serde_json::from_str(&body).context("parsing OpenAI chat response JSON")?;
    let content = parsed["choices"][0]["message"]["content"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            parsed["choices"][0]["message"]["content"]
                .as_array()
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
        })
        .context("missing choices[0].message.content in AI response")?;
    Ok(content)
}

fn extract_structured_ai_hints(text: &str) -> Option<(String, Vec<AiPointHint>)> {
    let start = text
        .find("```json")
        .map(|i| i + 7)
        .or_else(|| text.find('{'))?;
    let rest = &text[start..];
    let end = rest.find("```").unwrap_or(rest.len());
    let slice = rest[..end].trim();
    let obj_start = slice.find('{')?;
    let obj_end = slice.rfind('}')?;
    let parsed: Value = serde_json::from_str(&slice[obj_start..=obj_end]).ok()?;
    let screen = parsed["detected_screen"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned();
    let points = parsed["points"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| {
                    let label = p["label"].as_str()?.to_owned();
                    let x = p["x"].as_f64()? as f32;
                    let y = p["y"].as_f64()? as f32;
                    if !(0.0..=1920.0).contains(&x) || !(0.0..=1080.0).contains(&y) {
                        return None;
                    }
                    Some(AiPointHint {
                        label,
                        x,
                        y,
                        note: p["note"].as_str().unwrap_or("").to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some((screen, points))
}

fn encode_frame_preview_jpeg(
    frame: &RgbaFrame,
    dst_w: u32,
    dst_h: u32,
    quality: u8,
) -> Result<Vec<u8>> {
    let mut rgb = vec![0u8; (dst_w * dst_h * 3) as usize];
    for dy in 0..dst_h {
        let sy = ((dy as u64 * frame.height as u64) / dst_h as u64)
            .min(frame.height.saturating_sub(1) as u64) as u32;
        for dx in 0..dst_w {
            let sx = ((dx as u64 * frame.width as u64) / dst_w as u64)
                .min(frame.width.saturating_sub(1) as u64) as u32;
            let sidx = ((sy * frame.width + sx) * 4) as usize;
            let didx = ((dy * dst_w + dx) * 3) as usize;
            rgb[didx] = frame.data[sidx];
            rgb[didx + 1] = frame.data[sidx + 1];
            rgb[didx + 2] = frame.data[sidx + 2];
        }
    }
    let mut out = Vec::with_capacity(64 * 1024);
    let encoder = jpeg_encoder::Encoder::new(&mut out, quality);
    encoder.encode(
        &rgb,
        dst_w as u16,
        dst_h as u16,
        jpeg_encoder::ColorType::Rgb,
    )?;
    Ok(out)
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Strict automation scope controlling which screen regions the AI Error-Recovery Advisor
/// is permitted to suggest corrective actions inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiRecoveryScope {
    /// Recovering navigation (`编制` / `灵基一览` / `灵基保管室` / dismissing unexpected popups).
    Navigation,
    /// Recovering in-game `筛选设定` modal scrolling or `种类` button selection.
    FilterDialog,
    /// Recovering an unexpected UI obstruction during read-only grid scanning.
    ScanGuard,
}

/// Whitelisted corrective action output from the bounded AI Error-Recovery Advisor.
#[derive(Debug, Clone, PartialEq)]
pub enum AiRecoveryAction {
    Tap(LogicalPoint),
    Swipe(LogicalPoint, LogicalPoint),
    Wait(u64),
    Abort(String),
}

/// Guardrail-validated decision produced by `consult_error_recovery_advisor`.
#[derive(Debug, Clone, PartialEq)]
pub struct AiRecoveryDecision {
    pub diagnosis: String,
    pub reason: String,
    pub action: AiRecoveryAction,
    pub blocked_by_guardrail: Option<String>,
}

/// Returns the configured per-session AI recovery budget (`0` if AI or error-recovery is disabled).
pub fn configured_ai_recovery_budget(data_root: &Path) -> u32 {
    let cfg = load_ai_config(data_root);
    if !cfg.enabled
        || !cfg.enable_error_recovery
        || cfg.base_url.trim().is_empty()
        || cfg.model.trim().is_empty()
    {
        return 0;
    }
    cfg.max_recovery_attempts.min(5)
}

/// Returns `true` when the user has enabled AI Assistant with a valid endpoint & model.
pub fn is_ai_enabled_and_ready(data_root: &Path) -> bool {
    let cfg = load_ai_config(data_root);
    cfg.enabled && !cfg.base_url.trim().is_empty() && !cfg.model.trim().is_empty()
}

/// Whitelisted action verdict returned by the cross-game Script AI Dynamic Node / Fallback Advisor.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptAiVerdict {
    Tap(LogicalPoint),
    Wait(u64),
    Skip,
    Abort(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptAiActionDecision {
    pub diagnosis: String,
    pub reason: String,
    pub verdict: ScriptAiVerdict,
    pub blocked_by_guardrail: Option<String>,
}

/// Queries the configured multimodal VLM for a structured boolean (`yes/no`) visual judgment
/// over a normalized `1920x1080` game screen (plus an optional `1:1` cropped focus element).
pub async fn evaluate_ai_boolean_judgment(
    data_root: &Path,
    game_id: &str,
    norm_frame: &RgbaFrame,
    focus_crop: Option<&RgbaFrame>,
    question: &str,
) -> Result<(bool, String)> {
    let cfg = load_ai_config(data_root);
    if !cfg.enabled || cfg.base_url.trim().is_empty() || cfg.model.trim().is_empty() {
        anyhow::bail!("AI 辅助未启用或未配置模型地址（可在「AI 辅助」页开启）");
    }

    let full_jpeg = encode_frame_preview_jpeg(norm_frame, 960, 540, 78)?;
    let full_uri = format!("data:image/jpeg;base64,{}", encode_base64(&full_jpeg));

    let mut content_parts = vec![
        json!({
            "type": "text",
            "text": format!(
                "目标游戏：{game_id}\n请结合输入的游戏画面{}对以下判断条件做出严格的是/否判断：\n条件：{}\n只允许输出一个严格 JSON 对象：{{\"matched\":true或false,\"reason\":\"25字以内简明判断依据\"}}",
                if focus_crop.is_some() { "（图1为全屏，图2为聚焦裁剪元素区域）" } else { "" },
                question.trim()
            )
        }),
        json!({ "type": "image_url", "image_url": { "url": full_uri } }),
    ];

    if let Some(crop) = focus_crop {
        let cw = crop.width.clamp(16, 480);
        let ch = crop.height.clamp(16, 480);
        if let Ok(crop_jpeg) = encode_frame_preview_jpeg(crop, cw, ch, 85) {
            let crop_uri = format!("data:image/jpeg;base64,{}", encode_base64(&crop_jpeg));
            content_parts.push(json!({ "type": "image_url", "image_url": { "url": crop_uri } }));
        }
    }

    let mut sys_prompt = String::from(
        "你是 Ephemeris 跨游戏视觉脚本引擎的严谨多模态判定器。你只做客观视觉事实判定，遇到模糊不清或涉及付费消耗确认时按保守安全原则处理。只输出单个 JSON 对象：{\"matched\":bool,\"reason\":\"...\"}。",
    );
    if !cfg.system_prompt_extra.is_empty() {
        sys_prompt.push('\n');
        sys_prompt.push_str(&cfg.system_prompt_extra);
    }

    let payload = json!({
        "model": cfg.model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": sys_prompt },
            { "role": "user", "content": content_parts }
        ]
    });

    let raw = call_openai_chat_completions(&cfg, &payload).await?;
    let (matched, reason) = parse_ai_boolean_reply(&raw)?;
    log_info(
        "ai",
        format!("脚本 AI 条件判断 ({game_id}): matched={matched} · reason={reason}"),
    );
    Ok((matched, reason))
}

pub fn parse_ai_boolean_reply(raw_reply: &str) -> Result<(bool, String)> {
    let slice = raw_reply
        .find("```json")
        .map(|i| &raw_reply[i + 7..])
        .unwrap_or(raw_reply);
    let start = slice
        .find('{')
        .context("AI 判断返回内容缺少 JSON 左花括号")?;
    let end = slice
        .rfind('}')
        .context("AI 判断返回内容缺少 JSON 右花括号")?;
    let parsed: Value =
        serde_json::from_str(&slice[start..=end]).context("解析 AI 判断 JSON 失败")?;
    let matched = parsed
        .get("matched")
        .and_then(Value::as_bool)
        .or_else(|| parsed.get("result").and_then(Value::as_bool))
        .or_else(|| parsed.get("yes").and_then(Value::as_bool))
        .context("AI 判断 JSON 缺少布尔字段 `matched`")?;
    let reason = parsed["reason"]
        .as_str()
        .unwrap_or("AI 已完成画面判断")
        .trim()
        .to_owned();
    Ok((matched, reason))
}

/// Consults the configured VLM for either an explicit `ai_decision(assist_action)` node or
/// automatic fallback recovery when a script step encounters an unexpected screen/missing element.
/// Every proposed action is deterministically validated against `forbidden_zones` and safety rules.
pub async fn consult_script_ai_action(
    data_root: &Path,
    game_id: &str,
    norm_frame: &RgbaFrame,
    focus_crop: Option<&RgbaFrame>,
    goal_prompt: &str,
    failure_context: &str,
    forbidden_zones: &[ScriptForbiddenZoneDto],
) -> Result<ScriptAiActionDecision> {
    let cfg = load_ai_config(data_root);
    if !cfg.enabled || cfg.base_url.trim().is_empty() || cfg.model.trim().is_empty() {
        anyhow::bail!("AI 辅助未启用或未配置模型地址");
    }

    let full_jpeg = encode_frame_preview_jpeg(norm_frame, 960, 540, 78)?;
    let full_uri = format!("data:image/jpeg;base64,{}", encode_base64(&full_jpeg));

    let zones_desc = if forbidden_zones.is_empty() {
        "无额外坐标框".to_owned()
    } else {
        forbidden_zones
            .iter()
            .map(|z| {
                format!(
                    "- {} ({}): [{:.0},{:.0}..{:.0},{:.0}]",
                    z.id,
                    z.label,
                    z.rect.x,
                    z.rect.y,
                    z.rect.x + z.rect.width,
                    z.rect.y + z.rect.height
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let sys_prompt = format!(
        "你是 Ephemeris 自动化脚本引擎的安全视觉解困与动态决策顾问（目标游戏：{game_id}，输入全屏坐标严格为 1920x1080）。\n\
【不可逾越的安全宪法】：\n\
1. 严禁点击或建议任何抽卡/召唤/转蛋、充值/购买付费礼包、消耗钻石/圣晶石/宝石确认按钮、出售/变还/分解卡牌、或解除卡牌锁定。\n\
2. 若画面弹出需要消耗付费货币的二次确认框，只能点击「取消 / 關閉 / X」退出，绝不可点确认！\n\
3. 严禁点击以下游戏禁区坐标：\n{zones_desc}\n\
4. 若当前奖励已领完（按钮置灰/显示已领取/剩余次数0）无需继续操作，请返回 verdict=\"skip\" 且 risk_level=\"safe\"。\n\
5. 若画面仍在 Loading 加载中，返回 verdict=\"wait\" 且 risk_level=\"safe\"。\n\
6. 若遇到无法安全判断的危险界面，返回 verdict=\"abort\" 且 risk_level=\"unsafe\"。\n\
只允许输出单个严格 JSON 对象：\n\
{{\"diagnosis\":\"画面现状诊断\",\"risk_level\":\"safe|unsafe\",\"verdict\":\"tap|wait|skip|abort\",\"x\":960,\"y\":540,\"reason\":\"决策理由\"}}"
    );

    let mut content_parts = vec![
        json!({
            "type": "text",
            "text": format!(
                "任务目标：{}\n当前情况：{}\n请输出安全单步决策 JSON。",
                goal_prompt.trim(),
                failure_context.trim()
            )
        }),
        json!({ "type": "image_url", "image_url": { "url": full_uri } }),
    ];

    if let Some(crop) = focus_crop {
        let cw = crop.width.clamp(16, 480);
        let ch = crop.height.clamp(16, 480);
        if let Ok(crop_jpeg) = encode_frame_preview_jpeg(crop, cw, ch, 85) {
            let crop_uri = format!("data:image/jpeg;base64,{}", encode_base64(&crop_jpeg));
            content_parts.push(json!({ "type": "image_url", "image_url": { "url": crop_uri } }));
        }
    }

    let payload = json!({
        "model": cfg.model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": sys_prompt },
            { "role": "user", "content": content_parts }
        ]
    });

    let raw = call_openai_chat_completions(&cfg, &payload).await?;
    let decision = validate_script_ai_action(&raw, forbidden_zones);
    if let Some(ref blk) = decision.blocked_by_guardrail {
        log_warn(
            "ai",
            format!(
                "脚本 AI 决策被护栏拦截 ({game_id}): {blk} · diagnosis={}",
                decision.diagnosis
            ),
        );
    } else {
        log_info(
            "ai",
            format!(
                "脚本 AI 决策通过护栏 ({game_id}): verdict={:?} · diagnosis={} · reason={}",
                decision.verdict, decision.diagnosis, decision.reason
            ),
        );
    }
    Ok(decision)
}

/// Deterministic Rust guardrail verifying every `consult_script_ai_action` reply against
/// safe screen bounds, game forbidden zones, and destructive/paid-currency intent keywords.
pub fn validate_script_ai_action(
    raw_reply: &str,
    forbidden_zones: &[ScriptForbiddenZoneDto],
) -> ScriptAiActionDecision {
    let reject = |diagnosis: String, reason: String, block: String| ScriptAiActionDecision {
        diagnosis,
        reason,
        verdict: ScriptAiVerdict::Abort(block.clone()),
        blocked_by_guardrail: Some(block),
    };

    let slice = raw_reply
        .find("```json")
        .map(|i| &raw_reply[i + 7..])
        .unwrap_or(raw_reply);
    let (Some(start), Some(end)) = (slice.find('{'), slice.rfind('}')) else {
        return reject(
            "AI 返回非 JSON".into(),
            String::new(),
            "无法解析 AI 决策 JSON，Fail-Closed 中止".into(),
        );
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&slice[start..=end]) else {
        return reject(
            "AI JSON 语法错误".into(),
            String::new(),
            "AI 决策 JSON 反序列化失败，Fail-Closed 中止".into(),
        );
    };

    let diagnosis = parsed["diagnosis"]
        .as_str()
        .unwrap_or("未提供诊断")
        .trim()
        .to_owned();
    let reason = parsed["reason"].as_str().unwrap_or("").trim().to_owned();
    let risk = parsed["risk_level"]
        .as_str()
        .unwrap_or("unsafe")
        .trim()
        .to_ascii_lowercase();
    let verdict_raw = parsed
        .get("verdict")
        .and_then(Value::as_str)
        .or_else(|| parsed.get("action").and_then(Value::as_str))
        .unwrap_or("abort")
        .trim()
        .to_ascii_lowercase();

    if verdict_raw == "abort" {
        return ScriptAiActionDecision {
            diagnosis,
            reason: if reason.is_empty() {
                "AI 判定需安全中止".into()
            } else {
                reason
            },
            verdict: ScriptAiVerdict::Abort("AI 建议安全中止".into()),
            blocked_by_guardrail: None,
        };
    }

    if risk != "safe" {
        return reject(
            diagnosis,
            reason,
            format!("risk_level={risk} 非 safe，拒绝执行"),
        );
    }

    match verdict_raw.as_str() {
        "skip" => ScriptAiActionDecision {
            diagnosis,
            reason,
            verdict: ScriptAiVerdict::Skip,
            blocked_by_guardrail: None,
        },
        "wait" => ScriptAiActionDecision {
            diagnosis,
            reason,
            verdict: ScriptAiVerdict::Wait(1200),
            blocked_by_guardrail: None,
        },
        "tap" => {
            let combined_lower = format!("{diagnosis} {reason}").to_lowercase();
            const FORBIDDEN_INTENTS: &[&str] = &[
                "变还",
                "贩卖",
                "出售",
                "销毁",
                "分解",
                "解除锁定",
                "解锁",
                "抽卡",
                "召唤",
                "转蛋",
                "轉蛋",
                "购买",
                "購買",
                "充值",
                "儲值",
                "花钻",
                "花鑽",
                "burn",
                "sell",
                "unlock",
                "gacha",
                "summon",
                "purchase",
                "topup",
            ];
            // Note: mentioning "取消购买/不花钻" is benign escape intent, so allow explicit cancel/close reason
            let is_explicit_cancel = combined_lower.contains("取消")
                || combined_lower.contains("关闭")
                || combined_lower.contains("關閉")
                || combined_lower.contains("不购买")
                || combined_lower.contains("不花");
            if !is_explicit_cancel {
                for kw in FORBIDDEN_INTENTS {
                    if combined_lower.contains(kw) {
                        return reject(
                            diagnosis,
                            reason,
                            format!("检测到高危意图关键词「{kw}」，护栏拦截"),
                        );
                    }
                }
            }

            let (Some(x), Some(y)) = (parsed["x"].as_f64(), parsed["y"].as_f64()) else {
                return reject(diagnosis, reason, "AI tap 决策缺少有效 x/y 坐标".into());
            };
            let (xf, yf) = (x as f32, y as f32);
            if !xf.is_finite()
                || !yf.is_finite()
                || !(20.0..=1900.0).contains(&xf)
                || !(20.0..=1060.0).contains(&yf)
            {
                return reject(
                    diagnosis,
                    reason,
                    format!("坐标 ({xf:.0},{yf:.0}) 超出安全视口边界 [20..1900, 20..1060]"),
                );
            }
            for z in forbidden_zones {
                if xf >= z.rect.x
                    && xf <= z.rect.x + z.rect.width
                    && yf >= z.rect.y
                    && yf <= z.rect.y + z.rect.height
                {
                    return reject(
                        diagnosis,
                        reason,
                        format!(
                            "AI 建议坐标 ({xf:.0},{yf:.0}) 命中游戏禁区 `{}` ({})",
                            z.id, z.label
                        ),
                    );
                }
            }
            ScriptAiActionDecision {
                diagnosis,
                reason,
                verdict: ScriptAiVerdict::Tap(LogicalPoint::new(xf, yf)),
                blocked_by_guardrail: None,
            }
        }
        other => reject(
            diagnosis,
            reason,
            format!("未知的 AI verdict `{other}`，Fail-Closed 中止"),
        ),
    }
}

/// Consults the configured multimodal VLM as a strictly bounded error-recovery advisor when
/// deterministic navigation/filter/scan steps fail. Every proposed coordinate & action is passed
/// through hard Rust safety guardrails (`validate_and_clamp_recovery_advice`) before returning.
pub async fn consult_error_recovery_advisor(
    data_root: &Path,
    norm_frame: &RgbaFrame,
    scope: AiRecoveryScope,
    screen_state: FgoUiScreenState,
    goal: &str,
    failure_context: &str,
) -> Option<AiRecoveryDecision> {
    let cfg = load_ai_config(data_root);
    if !cfg.enabled
        || !cfg.enable_error_recovery
        || cfg.base_url.trim().is_empty()
        || cfg.model.trim().is_empty()
    {
        return None;
    }

    let started = Instant::now();
    let jpeg_bytes = match encode_frame_preview_jpeg(norm_frame, 960, 540, 76) {
        Ok(b) => b,
        Err(err) => {
            log_warn("ai", format!("AI 纠偏截图编码失败: {err}"));
            return None;
        }
    };
    let data_uri = format!("data:image/jpeg;base64,{}", encode_base64(&jpeg_bytes));

    let scope_desc = match scope {
        AiRecoveryScope::Navigation => "导航纠偏（仅允许关闭遮挡弹窗、返回编制、进入灵基一览/保管室、切换页签）",
        AiRecoveryScope::FilterDialog => "筛选弹窗纠偏（仅允许在筛选设定弹窗内滑动或勾选「从者」/取消「经验值」「芙芙」/点决定或取消）",
        AiRecoveryScope::ScanGuard => "盘点异常纠偏（仅允许关闭意外弹窗或等待加载恢复列表画面）",
    };

    let sys_prompt = format!(
        "你是 Ephemeris (FGO 只读自动化助手) 的安全纠偏顾问 (Error-Recovery Advisor)。\
输入图片为标准 1920x1080 画面。当前允许范围：{scope_desc}。\n\
【严格安全红线】：\n\
1. 严禁建议任何贩卖、灵基变还、销毁、强化消耗、解除锁定、移动灵基确认、抽卡、圣晶石/道具消费动作。\n\
2. 若画面处于危险操作、消耗确认弹窗、或无法确定安全恢复路径，必须返回 action=\"abort\" 且 risk_level=\"unsafe\"。\n\
3. 只允许输出一个严格 JSON 对象（不要多余说明）：\n\
{{\"diagnosis\":\"当前画面与失败原因\",\"risk_level\":\"safe|unsafe\",\"action\":\"tap|swipe|wait|abort\",\"x\":960,\"y\":540,\"x2\":null,\"y2\":null,\"reason\":\"单步纠偏理由\"}}\n\
其中坐标严格使用 1920x1080 像素坐标系。"
    );

    let user_text = format!(
        "当前目标：{goal}\n本地状态判定：{screen_state:?}\n失败上下文：{failure_context}\n请给出最安全的单步纠偏建议 JSON。"
    );

    let payload = json!({
        "model": cfg.model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": sys_prompt },
            {
                "role": "user",
                "content": [
                    { "type": "text", "text": user_text },
                    { "type": "image_url", "image_url": { "url": data_uri } }
                ]
            }
        ]
    });

    log_info(
        "ai",
        format!(
            "触发 AI 纠偏顾问 ({scope:?}): model={} goal={goal}",
            cfg.model
        ),
    );

    let raw = match call_openai_chat_completions(&cfg, &payload).await {
        Ok(text) => text,
        Err(err) => {
            log_warn("ai", format!("AI 纠偏顾问请求失败: {err}"));
            return None;
        }
    };

    let decision = validate_and_clamp_recovery_advice(&raw, scope, screen_state);
    let elapsed_ms = started.elapsed().as_millis();
    if let Some(ref blocked) = decision.blocked_by_guardrail {
        log_warn(
            "ai",
            format!(
                "AI 纠偏建议被安全护栏拦截 ({elapsed_ms}ms): {blocked} · diagnosis={}",
                decision.diagnosis
            ),
        );
    } else {
        log_info(
            "ai",
            format!(
                "AI 纠偏顾问通过安全校验 ({elapsed_ms}ms): action={:?} · diagnosis={} · reason={}",
                decision.action, decision.diagnosis, decision.reason
            ),
        );
    }
    Some(decision)
}

/// Hard deterministic Rust safety guardrail validating every LLM error-recovery proposal.
/// Guarantees zero out-of-bounds coordinates, zero forbidden-zone clicks, and zero destructive intent.
pub fn validate_and_clamp_recovery_advice(
    raw_reply: &str,
    scope: AiRecoveryScope,
    screen_state: FgoUiScreenState,
) -> AiRecoveryDecision {
    let reject = |diagnosis: String, reason: String, block_reason: String| AiRecoveryDecision {
        diagnosis,
        reason,
        action: AiRecoveryAction::Abort(block_reason.clone()),
        blocked_by_guardrail: Some(block_reason),
    };

    // 1. Parse JSON block cleanly
    let json_slice = raw_reply
        .find("```json")
        .map(|i| &raw_reply[i + 7..])
        .unwrap_or(raw_reply);
    let Some(obj_start) = json_slice.find('{') else {
        return reject(
            "AI 返回非 JSON".into(),
            String::new(),
            "无法解析 AI 纠偏 JSON，Fail-Closed 中止".into(),
        );
    };
    let Some(obj_end) = json_slice.rfind('}') else {
        return reject(
            "AI 返回不完整 JSON".into(),
            String::new(),
            "无法解析 AI 纠偏 JSON，Fail-Closed 中止".into(),
        );
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&json_slice[obj_start..=obj_end]) else {
        return reject(
            "AI JSON 格式错误".into(),
            String::new(),
            "AI 纠偏 JSON 反序列化失败，Fail-Closed 中止".into(),
        );
    };

    let diagnosis = parsed["diagnosis"]
        .as_str()
        .unwrap_or("未提供诊断")
        .trim()
        .to_owned();
    let reason = parsed["reason"].as_str().unwrap_or("").trim().to_owned();
    let risk = parsed["risk_level"]
        .as_str()
        .unwrap_or("unsafe")
        .trim()
        .to_ascii_lowercase();
    let action_str = parsed["action"]
        .as_str()
        .unwrap_or("abort")
        .trim()
        .to_ascii_lowercase();

    // 2. Risk level gate: MUST explicitly declare "safe"
    if risk != "safe" {
        return reject(
            diagnosis,
            reason,
            format!("risk_level={risk} 非 safe，拒绝执行"),
        );
    }

    // 3. Destructive / spend / unlock intent keyword blocklist
    let combined_lower = format!("{diagnosis} {reason}").to_lowercase();
    const FORBIDDEN_KEYWORDS: &[&str] = &[
        "变还",
        "贩卖",
        "出售",
        "销毁",
        "分解",
        "解除锁定",
        "解锁",
        "统一锁定",
        "统一标记",
        "抽卡",
        "召唤",
        "圣晶石",
        "购买",
        "充值",
        "强化",
        "消耗",
        "burn",
        "sell",
        "unlock",
        "gacha",
        "summon",
        "purchase",
        "spend",
    ];
    for kw in FORBIDDEN_KEYWORDS {
        if combined_lower.contains(kw) {
            return reject(
                diagnosis,
                reason,
                format!("检测到高危意图关键词「{kw}」，禁止越界执行"),
            );
        }
    }

    // Helper validating a 1920x1080 point against safe inner bounds & scene-specific forbidden zones
    let validate_point = |x: f32, y: f32| -> std::result::Result<LogicalPoint, String> {
        if !x.is_finite() || !y.is_finite() {
            return Err("坐标为非有限数值".into());
        }
        // Keep away from Android system edge gesture zones
        if !(20.0..=1900.0).contains(&x) || !(20.0..=1060.0).contains(&y) {
            return Err(format!(
                "坐标 ({x:.0}, {y:.0}) 超出安全屏幕边界 [20..1900, 20..1060]"
            ));
        }
        // Scope-specific modal boundary for FilterDialog
        if scope == AiRecoveryScope::FilterDialog
            && (!(140.0..=1780.0).contains(&x) || !(120.0..=1000.0).contains(&y))
        {
            return Err(format!(
                "筛选纠偏坐标 ({x:.0}, {y:.0}) 超出筛选弹窗安全区 [140..1780, 120..1000]"
            ));
        }
        // Never allow touching left-sidebar Lock/Tag buttons inside warehouse views
        if matches!(
            screen_state,
            FgoUiScreenState::Inventory { .. } | FgoUiScreenState::SecondArchive { .. }
        ) && x < 105.0
            && (400.0..=720.0).contains(&y)
        {
            return Err(format!(
                "坐标 ({x:.0}, {y:.0}) 命中左侧「统一锁定/统一标记」禁区，拒绝越界"
            ));
        }
        // Never allow touching Second Archive bottom-right commit `决定` button (moves cards!)
        if matches!(screen_state, FgoUiScreenState::SecondArchive { .. }) && x > 1540.0 && y > 880.0
        {
            return Err(format!(
                "坐标 ({x:.0}, {y:.0}) 命中灵基保管室底部「决定」移动提交禁区，拒绝越界"
            ));
        }
        Ok(LogicalPoint::new(x, y))
    };

    match action_str.as_str() {
        "tap" => {
            let (Some(x), Some(y)) = (parsed["x"].as_f64(), parsed["y"].as_f64()) else {
                return reject(diagnosis, reason, "tap 缺少有效 x/y 坐标".into());
            };
            match validate_point(x as f32, y as f32) {
                Ok(pt) => AiRecoveryDecision {
                    diagnosis,
                    reason,
                    action: AiRecoveryAction::Tap(pt),
                    blocked_by_guardrail: None,
                },
                Err(msg) => reject(diagnosis, reason, msg),
            }
        }
        "swipe" => {
            let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                parsed["x"].as_f64(),
                parsed["y"].as_f64(),
                parsed["x2"].as_f64(),
                parsed["y2"].as_f64(),
            ) else {
                return reject(diagnosis, reason, "swipe 缺少有效起止坐标 x/y/x2/y2".into());
            };
            let p1 = match validate_point(x1 as f32, y1 as f32) {
                Ok(p) => p,
                Err(msg) => return reject(diagnosis, reason, msg),
            };
            let p2 = match validate_point(x2 as f32, y2 as f32) {
                Ok(p) => p,
                Err(msg) => return reject(diagnosis, reason, msg),
            };
            let dist = ((p2.x - p1.x).powi(2) + (p2.y - p1.y).powi(2)).sqrt();
            if !(30.0..=750.0).contains(&dist) {
                return reject(
                    diagnosis,
                    reason,
                    format!("滑动距离 {dist:.0}px 超出安全区间 [30..750]px"),
                );
            }
            AiRecoveryDecision {
                diagnosis,
                reason,
                action: AiRecoveryAction::Swipe(p1, p2),
                blocked_by_guardrail: None,
            }
        }
        "wait" => AiRecoveryDecision {
            diagnosis,
            reason,
            action: AiRecoveryAction::Wait(800),
            blocked_by_guardrail: None,
        },
        _ => AiRecoveryDecision {
            diagnosis,
            reason: if reason.is_empty() {
                "AI 建议安全中止".into()
            } else {
                reason
            },
            action: AiRecoveryAction::Abort("AI 建议安全中止，不执行任何越界操作".into()),
            blocked_by_guardrail: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_structured_ai_coordinate_hints_and_masks_keys() {
        assert_eq!(mask_api_key("sk-1234567890abcdef"), "sk-1****cdef");
        let reply = "当前处于筛选弹窗。\n```json\n{\"detected_screen\":\"筛选设定\",\"points\":[{\"label\":\"从者\",\"x\":641,\"y\":674,\"note\":\"种类过滤\"},{\"label\":\"决定\",\"x\":1581,\"y\":951,\"note\":\"确认\"}]}\n```";
        let (scr, pts) = extract_structured_ai_hints(reply).unwrap();
        assert_eq!(scr, "筛选设定");
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[0].label, "从者");
        assert!((pts[0].x - 641.0).abs() < 0.1);
        assert_eq!(encode_base64(b"fgo"), "Zmdv");
    }

    #[test]
    fn recovery_guardrails_block_out_of_bounds_forbidden_zones_and_destructive_intent() {
        // 1. Valid safe tap inside FilterDialog
        let ok_reply = r#"{"diagnosis":"种类行已可见","risk_level":"safe","action":"tap","x":641,"y":674,"reason":"点击从者筛选按钮"}"#;
        let dec = validate_and_clamp_recovery_advice(
            ok_reply,
            AiRecoveryScope::FilterDialog,
            FgoUiScreenState::FilterDialog,
        );
        assert!(dec.blocked_by_guardrail.is_none());
        assert_eq!(
            dec.action,
            AiRecoveryAction::Tap(LogicalPoint::new(641.0, 674.0))
        );

        // 2. Out-of-bounds outside FilterDialog modal
        let oob_filter = r#"{"diagnosis":"点外部","risk_level":"safe","action":"tap","x":60,"y":60,"reason":"点左上角"}"#;
        let dec2 = validate_and_clamp_recovery_advice(
            oob_filter,
            AiRecoveryScope::FilterDialog,
            FgoUiScreenState::FilterDialog,
        );
        assert!(dec2.blocked_by_guardrail.is_some());

        // 3. Forbidden left-sidebar Lock button inside Inventory
        let lock_zone = r#"{"diagnosis":"点左侧按钮","risk_level":"safe","action":"tap","x":45,"y":480,"reason":"尝试点击按钮"}"#;
        let dec3 = validate_and_clamp_recovery_advice(
            lock_zone,
            AiRecoveryScope::Navigation,
            FgoUiScreenState::Inventory { active_tab: 0 },
        );
        assert!(dec3.blocked_by_guardrail.is_some());

        // 4. Forbidden Second Archive bottom-right commit button
        let sa_commit = r#"{"diagnosis":"点确认","risk_level":"safe","action":"tap","x":1730,"y":955,"reason":"点击右下角按钮"}"#;
        let dec4 = validate_and_clamp_recovery_advice(
            sa_commit,
            AiRecoveryScope::Navigation,
            FgoUiScreenState::SecondArchive {
                active_tab: 0,
                showing_archive_contents: false,
                archive_current: Some(0),
                archive_capacity: Some(300),
            },
        );
        assert!(dec4.blocked_by_guardrail.is_some());

        // 5. Destructive keyword intent rejected even if risk_level claims "safe"
        let destructive = r#"{"diagnosis":"准备贩卖多余礼装","risk_level":"safe","action":"tap","x":960,"y":540,"reason":"清理背包"}"#;
        let dec5 = validate_and_clamp_recovery_advice(
            destructive,
            AiRecoveryScope::Navigation,
            FgoUiScreenState::Unknown,
        );
        assert!(dec5.blocked_by_guardrail.is_some());

        // 6. Unsafe risk_level rejected
        let unsafe_risk = r#"{"diagnosis":"未知确认框","risk_level":"unsafe","action":"tap","x":960,"y":540,"reason":"不确定"}"#;
        let dec6 = validate_and_clamp_recovery_advice(
            unsafe_risk,
            AiRecoveryScope::ScanGuard,
            FgoUiScreenState::Unknown,
        );
        assert!(dec6.blocked_by_guardrail.is_some());
    }

    #[test]
    fn script_ai_boolean_and_action_validators_enforce_forbidden_zones() {
        use core_ipc::ScriptRectDto;

        let (matched, reason) = parse_ai_boolean_reply(
            "```json\n{\"matched\":true,\"reason\":\"按钮高亮且次数3/3\"}\n```",
        )
        .unwrap();
        assert!(matched);
        assert!(reason.contains("3/3"));

        let zones = vec![ScriptForbiddenZoneDto {
            id: "gacha_summon".into(),
            label: "抽卡禁区".into(),
            rect: ScriptRectDto {
                x: 1100.0,
                y: 940.0,
                width: 240.0,
                height: 140.0,
            },
        }];

        // Safe close popup tap
        let safe_close = r#"{"diagnosis":"奖励弹窗遮挡","risk_level":"safe","verdict":"tap","x":1800,"y":87,"reason":"点击右上角关闭按钮"}"#;
        let d1 = validate_script_ai_action(safe_close, &zones);
        assert!(d1.blocked_by_guardrail.is_none());
        assert_eq!(
            d1.verdict,
            ScriptAiVerdict::Tap(LogicalPoint::new(1800.0, 87.0))
        );

        // Skip verdict when already claimed
        let skip_reply = r#"{"diagnosis":"按钮已置灰","risk_level":"safe","verdict":"skip","reason":"今日奖励已领完"}"#;
        let d2 = validate_script_ai_action(skip_reply, &zones);
        assert_eq!(d2.verdict, ScriptAiVerdict::Skip);

        // Forbidden zone tap MUST be blocked
        let hit_gacha = r#"{"diagnosis":"底部页签","risk_level":"safe","verdict":"tap","x":1200,"y":990,"reason":"点击右侧页签"}"#;
        let d3 = validate_script_ai_action(hit_gacha, &zones);
        assert!(d3.blocked_by_guardrail.is_some());
    }
}
