//! Length-prefixed JSON-RPC 2.0 protocol definitions and DTOs (`T1-09`, `ipc-and-plugin-abi.md`).

use ephemeris_plugin_sdk::{AccountProfileId, RoiOverlayBox, SessionId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Wire protocol version.
pub const PROTOCOL_VERSION: u32 = 1;
/// Maximum allowed JSON-RPC frame payload length (`16 MiB` per `ipc-and-plugin-abi.md` §1.1).
pub const MAX_IPC_FRAME_BYTES: usize = 16 * 1024 * 1024;
/// JSON-RPC 2.0 version tag.
pub const JSONRPC_VERSION: &str = "2.0";

/// Standard and Ephemeris-specific JSON-RPC error codes.
pub mod error_codes {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;
    pub const DEVICE_BUSY: i32 = -32001;
    pub const SESSION_NOT_FOUND: i32 = -32002;
    pub const ACTIVE_WRITE_SESSION: i32 = -32003;
}

/// Errors emitted by the IPC framing or transport layer.
#[derive(Debug, Error)]
pub enum IpcError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("frame size {0} exceeds maximum allowed {MAX_IPC_FRAME_BYTES} bytes")]
    FrameTooLarge(usize),
    #[error("remote rpc error ({code}): {message}")]
    RemoteRpc {
        code: i32,
        message: String,
        data: Option<Value>,
    },
    #[error("connection closed unexpectedly")]
    ConnectionClosed,
    #[error("protocol violation: {0}")]
    Protocol(String),
    #[error("shared memory error: {0}")]
    SharedMemory(String),
}

/// JSON-RPC 2.0 request envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcRequest {
    pub jsonrpc: String,
    pub id: Value,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl RpcRequest {
    pub fn new(id: impl Into<Value>, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id: id.into(),
            method: method.into(),
            params,
        }
    }
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcErrorObject {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// JSON-RPC 2.0 response envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcErrorObject>,
}

impl RpcResponse {
    pub fn ok(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Value, code: i32, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            id,
            result: None,
            error: Some(RpcErrorObject {
                code,
                message: message.into(),
                data,
            }),
        }
    }
}

/// JSON-RPC 2.0 server-pushed notification (no `id`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl RpcNotification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_owned(),
            method: method.into(),
            params,
        }
    }
}

/// Inbound/outbound JSON-RPC wire message classification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RpcWireMessage {
    Response(RpcResponse),
    Request(RpcRequest),
    Notification(RpcNotification),
}

/// Writes a 4-byte little-endian length-prefixed JSON payload to an async writer.
pub async fn write_frame<W, T>(writer: &mut W, payload: &T) -> Result<(), IpcError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = serde_json::to_vec(payload)?;
    if bytes.len() > MAX_IPC_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(bytes.len()));
    }
    let len_le = (bytes.len() as u32).to_le_bytes();
    writer.write_all(&len_le).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads a 4-byte little-endian length-prefixed JSON payload from an async reader.
pub async fn read_frame<R, T>(reader: &mut R) -> Result<T, IpcError>
where
    R: AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(IpcError::ConnectionClosed);
        }
        Err(err) => return Err(IpcError::Io(err)),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_IPC_FRAME_BYTES {
        return Err(IpcError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    Ok(serde_json::from_slice(&payload)?)
}

// ============================================================================
// Control-Plane RPC DTOs (ipc-and-plugin-abi.md §1.2 & §1.3)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonPingResult {
    pub version: String,
    pub protocol_ver: u32,
    pub pid: u32,
    pub uptime_ms: u64,
    pub dev_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonShutdownParams {
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTaskSpec {
    pub plugin_id: String,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub config_override: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStartParams {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub device_uri: String,
    #[serde(default)]
    pub is_write_session: bool,
    #[serde(default)]
    pub task_chain: Vec<PluginTaskSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionState {
    Running,
    Paused,
    Completed,
    Failed,
    Stopped,
    PanicStopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub session_id: SessionId,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub device_uri: String,
    pub state: SessionState,
    pub is_write_session: bool,
    pub current_step: String,
    pub progress_pct: u8,
    pub preview_subscribers: usize,
    pub started_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionIdParams {
    pub session_id: SessionId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanicStopAllParams {
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanicStopAllResult {
    pub stopped_sessions: Vec<SessionId>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewSubscribeParams {
    pub session_id: SessionId,
    #[serde(default = "default_target_fps")]
    pub target_fps: u32,
    #[serde(default = "default_true")]
    pub with_roi_overlay: bool,
}

fn default_target_fps() -> u32 {
    30
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewSubscribeResult {
    pub shm_name: String,
    pub width: u32,
    pub height: u32,
    pub slot_count: u32,
    pub stride: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetsSyncParams {
    pub game_id: String,
    pub mode: String,
    #[serde(default)]
    pub proxy_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetsSyncResult {
    pub game_id: String,
    pub mode: String,
    pub status: String,
    pub message: String,
}

/// Notification payload for `event.frame_ready`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameReadyEvent {
    pub session_id: SessionId,
    pub slot_index: u32,
    pub frame_seq: u64,
    #[serde(default)]
    pub roi_boxes: Vec<RoiOverlayBox>,
}

/// Notification payload for `event.panic_stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanicStopEvent {
    pub reason: String,
    pub affected_sessions: Vec<SessionId>,
    pub audit_screenshot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbPairParams {
    pub address: String,
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbConnectParams {
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbDisconnectParams {
    #[serde(default)]
    pub address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbTcpipParams {
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default = "default_adb_tcpip_port")]
    pub port: u16,
}

fn default_adb_tcpip_port() -> u16 {
    5555
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbActionResult {
    pub ok: bool,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCaptureParams {
    pub device_uri: String,
    pub output_path: String,
    #[serde(default)]
    pub normalize_1080p: bool,
    /// Optional game display hint (`fgo` / `mm` / `pcr`) for multi-display MuMu 12 virtual-screen binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCaptureResult {
    pub device_uri: String,
    pub transport: String,
    pub width: u32,
    pub height: u32,
    pub layout: String,
    pub capture_ms: u64,
    pub output_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceScrollTopParams {
    pub device_uri: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceScrollTopResult {
    pub device_uri: String,
    pub transport: String,
    pub already_at_top: bool,
    pub actions_performed: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_thumb_y: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionInspectParams {
    #[serde(default)]
    pub device_uri: Option<String>,
    #[serde(default)]
    pub image_path: Option<String>,
    #[serde(default)]
    pub pack_path: Option<String>,
    #[serde(default)]
    pub overlay_output_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InspectedCellSummary {
    pub cell_index: usize,
    pub row: usize,
    pub col: usize,
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_category: Option<String>,
    #[serde(default)]
    pub rarity: u8,
    #[serde(default)]
    pub hard_protected: bool,
    #[serde(default)]
    pub bounds_x: f32,
    #[serde(default)]
    pub bounds_y: f32,
    #[serde(default)]
    pub bounds_width: f32,
    #[serde(default)]
    pub bounds_height: f32,
    pub confidence: f32,
    pub margin: f32,
    pub is_unknown: bool,
    pub is_locked: bool,
    pub is_mlb: bool,
    pub is_selected: bool,
    pub is_dimmed: bool,
    pub gold_star_detected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisionInspectResult {
    pub source: String,
    pub transport: String,
    pub width: u32,
    pub height: u32,
    pub layout: String,
    pub capture_ms: u64,
    pub vision_ms: u64,
    pub cols: usize,
    pub rows: usize,
    pub dropped_partial_rows: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_loaded: Option<String>,
    pub matched_count: usize,
    pub unknown_count: usize,
    pub locked_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_current_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_capacity_limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_output_path: Option<String>,
    pub cells: Vec<InspectedCellSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryScanParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub device_uri: String,
    #[serde(default = "default_container_inventory")]
    pub container_id: String,
    #[serde(default = "default_category_servant")]
    pub asset_category: String,
    /// Optional explicit max-pages override (`0` = automatically computed from live recognized
    /// warehouse capacity `current / limit` or configured `fallback_capacity_limit`).
    #[serde(default)]
    pub max_pages: u32,
    /// When `true`, captures only the currently visible page without swiping.
    #[serde(default = "default_true")]
    pub single_page: bool,
    /// When `true` and scanning `servant`, filters out EXP/Fou cards and stops automatically
    /// once scrolling enters the bottom material-only region (3 consecutive pages with 0 servants).
    #[serde(default = "default_true")]
    pub skip_materials: bool,
    /// When `true`, automatically navigates between `灵基一览` / `灵基保管室`, switches `灵基保管室→所持`
    /// view mode, and taps the target `从者` / `概念礼装` / `指令纹章` tab before scanning.
    #[serde(default = "default_true")]
    pub auto_navigate: bool,
    /// When `true` and scanning `servant`, automatically opens FGO's in-game `筛选` dialog,
    /// scrolls to `种类`, sets `从者=ON / 经验值=OFF / 芙芙=OFF`, and confirms before scanning.
    #[serde(default)]
    pub apply_in_game_filter: bool,
    /// When `true`, reads FGO's active tab `current / capacity_limit` counter live on page 0 to
    /// dynamically set the scan safety ceiling (adapts automatically to anniversary & Mana Prism expansions).
    #[serde(default = "default_true")]
    pub auto_detect_capacity: bool,
    /// Configurable fallback warehouse capacity when the live header counter cannot be read.
    #[serde(default = "default_fallback_capacity_limit")]
    pub fallback_capacity_limit: u32,
    /// Configurable overflow card allowance above nominal warehouse capacity (e.g. `+100`).
    #[serde(default = "default_overflow_allowance")]
    pub overflow_allowance: u32,
    /// Configurable extra safety-margin pages added above `ceil(count / cols)`.
    #[serde(default = "default_safety_margin_pages")]
    pub safety_margin_pages: u32,
    #[serde(default)]
    pub pack_path: Option<String>,
    #[serde(default)]
    pub output_json_path: Option<String>,
    #[serde(default)]
    pub output_csv_path: Option<String>,
    #[serde(default)]
    pub overlay_output_path: Option<String>,
}

fn default_fgo_game_id() -> String {
    "game-fgo-cn".to_owned()
}

fn default_container_inventory() -> String {
    "inventory".to_owned()
}

fn default_category_servant() -> String {
    "servant".to_owned()
}

fn default_fallback_capacity_limit() -> u32 {
    1000
}

fn default_overflow_allowance() -> u32 {
    100
}

fn default_safety_margin_pages() -> u32 {
    20
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryScannedItem {
    pub grid_order_index: u32,
    pub asset_id: String,
    pub display_name: String,
    pub asset_category: String,
    pub rarity: u8,
    pub is_locked: bool,
    pub is_mlb: bool,
    pub hard_protected: bool,
    pub confidence: f32,
    pub margin: f32,
    pub is_unknown: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryScanResult {
    pub snapshot_id: String,
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub device_uri: String,
    pub transport: String,
    pub container_id: String,
    pub asset_category: String,
    pub pages_scanned: u32,
    #[serde(default)]
    pub effective_max_pages: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_current_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_capacity_limit: Option<u32>,
    pub reached_end: bool,
    pub total_items: usize,
    pub matched_count: usize,
    pub unknown_count: usize,
    pub locked_count: usize,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack_loaded: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_json_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_csv_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_output_path: Option<String>,
    pub items: Vec<InventoryScannedItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryExportParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default)]
    pub output_json_path: Option<String>,
    #[serde(default)]
    pub output_csv_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryExportResult {
    pub account_profile_id: AccountProfileId,
    pub total_records: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_json_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_csv_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerGalleryParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default)]
    pub owned_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerGalleryItem {
    pub asset_id: String,
    pub display_name: String,
    pub category: String,
    pub rarity: u8,
    #[serde(default)]
    pub collection_no: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obtain_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_reason: Option<String>,
    #[serde(default)]
    pub burn_rare_prism: u32,
    #[serde(default)]
    pub burn_mana_prism: u32,
    pub inventory_count: u32,
    pub second_archive_count: u32,
    pub has_locked_anchor: bool,
    pub locked_count: u32,
    pub locked_mlb_count: u32,
    pub hard_protected: bool,
    #[serde(default)]
    pub clairvoyance_events: Vec<String>,
    pub whitelisted_for_high_star_burn: bool,
    pub keep_maxed_n: u32,
    pub keep_extra_m: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerGalleryResult {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub pack_version: Option<String>,
    pub total_catalog: usize,
    #[serde(default)]
    pub offline_icon_count: usize,
    pub owned_unique: usize,
    pub total_inventory_scanned: usize,
    pub total_second_archive_scanned: usize,
    pub items: Vec<LedgerGalleryItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerUpdateRetentionParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub asset_id: String,
    #[serde(default)]
    pub whitelisted_for_high_star_burn: Option<bool>,
    #[serde(default)]
    pub keep_maxed_n: Option<u32>,
    #[serde(default)]
    pub keep_extra_m: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerAuditLogsParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_audit_limit")]
    pub limit: usize,
}

fn default_audit_limit() -> usize {
    100
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLogItemDto {
    pub audit_id: i64,
    pub account_profile_id: AccountProfileId,
    pub session_id: SessionId,
    pub plugin_id: String,
    pub event_type: String,
    pub summary_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedProcessInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uptime_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    pub detail: String,
    pub can_start: bool,
    pub can_stop: bool,
    pub can_restart: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessListResult {
    pub daemon_pid: u32,
    pub active_sessions: usize,
    pub active_write_sessions: usize,
    pub connected_ipc_clients: usize,
    pub processes: Vec<ManagedProcessInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiConfigDto {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub provider_name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub has_api_key: bool,
    #[serde(default)]
    pub system_prompt_extra: String,
    /// When `true` (and `enabled == true`), invokes the VLM as a strictly bounded error-recovery
    /// advisor when deterministic navigation/filter steps fail, subject to hard coordinate &
    /// non-destructive guardrails.
    #[serde(default = "default_true")]
    pub enable_error_recovery: bool,
    /// Maximum AI error-recovery advisor consultations allowed per scan session (`0..=5`).
    #[serde(default = "default_ai_recovery_max_attempts")]
    pub max_recovery_attempts: u32,
    /// Resolved persistent config file path (e.g. `C:\Users\<user>\.ephemeris\ai_config.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
}

fn default_ai_recovery_max_attempts() -> u32 {
    3
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiAnalyzeScreenParams {
    pub device_uri: String,
    pub prompt: String,
    #[serde(default)]
    pub image_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiPointHint {
    pub label: String,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AiAnalyzeScreenResult {
    pub model: String,
    pub detected_screen: String,
    pub answer: String,
    #[serde(default)]
    pub suggested_points: Vec<AiPointHint>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiBoxAdvisorParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub question: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiBoxAdvisorResult {
    pub model: String,
    pub answer: String,
    pub inventory_count: usize,
    pub second_archive_count: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessStopAllParams {
    #[serde(default = "default_true")]
    pub stop_daemon: bool,
    #[serde(default)]
    pub stop_adb: bool,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessStopAllResult {
    pub stopped_sessions: usize,
    pub adb_stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adb_message: Option<String>,
    pub daemon_shutting_down: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeLogEntry {
    pub id: u64,
    pub timestamp_ms: i64,
    pub level: String,
    pub category: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsRecentParams {
    #[serde(default)]
    pub since_id: Option<u64>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub keyword: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsRecentResult {
    pub entries: Vec<RuntimeLogEntry>,
    pub total_buffered: usize,
    pub log_dir: String,
    pub current_log_file: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsExportParams {
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogsExportResult {
    pub output_path: String,
    pub entry_count: usize,
}

// ============================================================================
// FEAT-FGO-15: Read-only Dual-Warehouse Duplicate Statistics & Export
// ============================================================================

fn default_keep_five() -> u32 {
    5
}
fn default_keep_one() -> u32 {
    1
}
fn default_max_locks_per_run() -> u32 {
    30
}
fn default_auto_lock_max_pages() -> u32 {
    60
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerDuplicateStatsParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default = "default_keep_five")]
    pub servant_keep_target: u32,
    #[serde(default = "default_keep_five")]
    pub ce_keep_target: u32,
    #[serde(default = "default_keep_one")]
    pub cc_keep_target: u32,
    #[serde(default)]
    pub categories: Vec<String>,
    #[serde(default)]
    pub output_json_path: Option<String>,
    #[serde(default)]
    pub output_csv_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateStatItemDto {
    pub asset_id: String,
    pub display_name: String,
    pub asset_category: String,
    pub rarity: u8,
    pub inventory_count: u32,
    pub second_archive_count: u32,
    pub total_count: u32,
    pub locked_count: u32,
    pub unlocked_count: u32,
    pub inventory_unlocked_count: u32,
    pub second_archive_unlocked_count: u32,
    pub locked_mlb_count: u32,
    pub retention_target: u32,
    pub lock_candidates: u32,
    pub sell_candidates: u32,
    pub anomaly_below_target_unprotected: bool,
    pub anomaly_all_unlocked: bool,
    pub hard_protected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_reason: Option<String>,
    pub reconciled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerDuplicateStatsResult {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub servant_keep_target: u32,
    pub ce_keep_target: u32,
    pub cc_keep_target: u32,
    pub total_unique_assets: usize,
    pub total_cards_counted: u32,
    pub total_locked: u32,
    pub total_unlocked: u32,
    pub total_lock_candidates: u32,
    pub total_sell_candidates: u32,
    pub anomaly_below_target_count: usize,
    pub anomaly_all_unlocked_count: usize,
    pub unknown_skipped_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_json_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_csv_path: Option<String>,
    pub items: Vec<DuplicateStatItemDto>,
}

// ============================================================================
// FEAT-FGO-16: Fail-Closed Auto-Lock (Lock-Only, Never Unlock, Dry-Run Default)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryAutoLockParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub device_uri: String,
    #[serde(default = "default_container_inventory")]
    pub container_id: String,
    #[serde(default = "default_category_servant")]
    pub asset_category: String,
    #[serde(default = "default_keep_five")]
    pub servant_keep_target: u32,
    #[serde(default = "default_keep_five")]
    pub ce_keep_target: u32,
    /// Defaults to `true` (safe dry-run preview without injecting any lock tap).
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Hard upper bound on lock taps per run (clamped to `1..=100`).
    #[serde(default = "default_max_locks_per_run")]
    pub max_locks_per_run: u32,
    #[serde(default = "default_auto_lock_max_pages")]
    pub max_pages: u32,
    #[serde(default = "default_true")]
    pub auto_navigate: bool,
    /// Optional explicit allowlist of `asset_id`s to lock; empty = all `lock_candidates > 0`.
    #[serde(default)]
    pub asset_ids_filter: Vec<String>,
    #[serde(default)]
    pub pack_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AutoLockSlotActionDto {
    pub page: u32,
    pub row: usize,
    pub col: usize,
    pub asset_id: String,
    pub display_name: String,
    pub confidence: f32,
    pub margin: f32,
    pub lock_score: f32,
    pub bounds_x: f32,
    pub bounds_y: f32,
    pub bounds_width: f32,
    pub bounds_height: f32,
    pub executed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryAutoLockResult {
    pub account_profile_id: AccountProfileId,
    pub device_uri: String,
    pub container_id: String,
    pub asset_category: String,
    pub dry_run: bool,
    pub pages_scanned: u32,
    pub planned_lock_count: usize,
    pub executed_lock_count: usize,
    pub skipped_locked_count: usize,
    pub skipped_low_confidence_count: usize,
    pub skipped_no_card_frame_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_screenshot_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_screenshot_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_log_id: Option<i64>,
    pub elapsed_ms: u64,
    pub actions: Vec<AutoLockSlotActionDto>,
}

// ============================================================================
// Lock audit: cross-check the ledger's lock flags against the in-game `灵基变还` page
// ============================================================================

fn default_lock_audit_max_steps() -> u32 {
    80
}

/// Read-only lock audit against the in-game `灵基变还` (sell) page.
///
/// The device must already show that page on the tab being audited. The audit only drags the list
/// (never taps a card, `决定`, `统一锁定` or `统一标记`) and writes nothing to the ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventoryLockAuditParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub device_uri: String,
    /// Ledger container to compare against (`灵基一览` = `inventory`).
    #[serde(default = "default_container_inventory")]
    pub container_id: String,
    /// `servant`, `craft_essence` or `command_code`; the audited sell-page tab must match.
    pub asset_category: String,
    /// Hard cap on drag steps (clamped to `1..=200`).
    #[serde(default = "default_lock_audit_max_steps")]
    pub max_steps: u32,
    #[serde(default)]
    pub pack_path: Option<String>,
}

/// Per-`asset_id` comparison row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockAuditItemDto {
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Cards of this asset that the sell page lists as sellable (no padlock).
    pub shop_unlocked: u32,
    /// Cards of this asset the ledger snapshot records as unlocked.
    pub ledger_unlocked: u32,
    /// `ledger_unlocked - shop_unlocked`; negative means the ledger wrongly marked cards as locked.
    pub delta: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InventoryLockAuditResult {
    pub account_profile_id: AccountProfileId,
    pub device_uri: String,
    pub container_id: String,
    pub asset_category: String,
    /// Ledger snapshot the sell page was compared against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_captured_at_ms: Option<i64>,
    pub steps: u32,
    /// Cards seen on the sell page without a padlock (sellable).
    pub shop_unlocked_total: u32,
    /// Unlocked enhancement materials (`exp:*` / `fou:*`) skipped on the `servant` sell tab so the
    /// comparison matches the ledger's servant-only snapshot.
    #[serde(default)]
    pub shop_skipped_materials: u32,
    /// Sellable cards whose artwork could not be identified (excluded from `items`).
    pub shop_unknown_count: u32,
    /// Cards seen with a padlock before the audit stopped.
    pub shop_locked_seen: u32,
    pub ledger_unlocked_total: u32,
    pub ledger_locked_total: u32,
    /// Whole unlocked block was reached: a full padlocked row was seen after it.
    pub reached_locked_block: bool,
    /// Every unlocked card precedes every locked one (the property the audit relies on).
    pub order_consistent: bool,
    /// The step cap ended the run before the locked block (or list end) was reached.
    pub truncated: bool,
    /// Rows where the two sides disagree, sorted by `delta` then `asset_id`.
    pub items: Vec<LockAuditItemDto>,
    /// `true` when nothing disagrees and the run is conclusive.
    pub matches: bool,
    pub elapsed_ms: u64,
}

// ============================================================================
// FEAT-CORE-07: Declarative Automation Task Scripts & Editor RPCs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSummaryDto {
    pub id: String,
    pub name: String,
    pub version: String,
    pub game_id: String,
    pub description: String,
    pub step_count: usize,
    pub builtin: bool,
    pub updated_at_ms: i64,
    pub file_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptListResult {
    pub scripts_dir: String,
    pub scripts: Vec<ScriptSummaryDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptIdParams {
    pub script_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptSaveParams {
    pub script_json: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptValidateParams {
    pub script_json: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptValidationIssueDto {
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_index: Option<usize>,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptValidateResult {
    pub valid: bool,
    pub schema_version: String,
    pub step_count: usize,
    pub requires_write_confirmation: bool,
    pub issues: Vec<ScriptValidationIssueDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptRunParams {
    #[serde(default)]
    pub script_id: Option<String>,
    #[serde(default)]
    pub script_json: Option<serde_json::Value>,
    pub account_profile_id: AccountProfileId,
    #[serde(default)]
    pub device_uri: Option<String>,
    /// When `true`, validates and previews every step without mutating game state or ledger writes.
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptStepOutcomeDto {
    pub step_index: usize,
    pub step_kind: String,
    pub label: String,
    pub status: String,
    pub detail: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRunResult {
    pub script_id: String,
    pub script_name: String,
    pub dry_run: bool,
    pub succeeded: bool,
    pub elapsed_ms: u64,
    pub steps: Vec<ScriptStepOutcomeDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScriptRectDto {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptForbiddenZoneDto {
    pub id: String,
    pub label: String,
    pub rect: ScriptRectDto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractedElementCandidateDto {
    pub candidate_id: String,
    pub kind: String,
    pub suggested_usage: String,
    pub suggested_label: String,
    pub rect: ScriptRectDto,
    pub search_rect: ScriptRectDto,
    pub confidence: f32,
    pub glyph_valid: bool,
    pub recommended_min_score: f32,
    pub is_gold_active: bool,
    pub button_enabled: bool,
    pub has_red_dot: bool,
    pub has_diamond_icon: bool,
    pub crop_png_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbidden_zone_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbidden_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptCaptureExtractParams {
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_image_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptCaptureExtractResult {
    pub capture_id: String,
    pub game_id: String,
    pub image_path: String,
    pub transport: String,
    pub width: u32,
    pub height: u32,
    pub candidates: Vec<ExtractedElementCandidateDto>,
    pub forbidden_zones: Vec<ScriptForbiddenZoneDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptCropElementParams {
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub image_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_id: Option<String>,
    pub name: String,
    pub kind: String,
    pub rect: ScriptRectDto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_score: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptElementAssetDto {
    pub id: String,
    pub name: String,
    pub game_id: String,
    pub kind: String,
    pub rect: ScriptRectDto,
    pub search_rect: ScriptRectDto,
    pub min_score: f32,
    pub png_path: String,
    pub relative_png_path: String,
    pub glyph_valid: bool,
    pub is_gold_active: bool,
    pub has_red_dot: bool,
    pub has_diamond_icon: bool,
    pub in_forbidden_zone: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forbidden_zone_id: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScriptListElementsParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRecentCaptureDto {
    pub file_name: String,
    pub game_id: String,
    pub image_path: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptListElementsResult {
    pub elements_dir: String,
    pub captures_dir: String,
    pub elements: Vec<ScriptElementAssetDto>,
    pub recent_captures: Vec<ScriptRecentCaptureDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDeleteElementParams {
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    pub element_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptExportBundleParams {
    pub script_json: serde_json::Value,
    pub output_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptExportBundleResult {
    pub output_path: String,
    pub embedded_element_count: usize,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptImportBundleParams {
    pub input_path: String,
    #[serde(default = "default_true")]
    pub save_script: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScriptImportBundleResult {
    pub script_json: serde_json::Value,
    pub imported_element_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_summary: Option<ScriptSummaryDto>,
}

// ============================================================================
// FEAT-CORE-03: Multi-Account Profiles Management (`account.*`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProfileDto {
    pub account_profile_id: AccountProfileId,
    pub display_name: String,
    pub game_id: String,
    pub device_driver: String,
    pub device_uri: String,
    #[serde(default)]
    pub plugin_configs_json: serde_json::Value,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountUpsertParams {
    pub account_profile_id: AccountProfileId,
    pub display_name: String,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default = "default_device_driver")]
    pub device_driver: String,
    #[serde(default)]
    pub device_uri: String,
    #[serde(default)]
    pub plugin_configs_json: Option<serde_json::Value>,
}

fn default_device_driver() -> String {
    "mumu12".to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountDeleteParams {
    pub account_profile_id: AccountProfileId,
}

// ============================================================================
// FEAT-CORE-05: Toast & Webhook Notification Center (`notify.*`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyConfigDto {
    #[serde(default = "default_true")]
    pub enable_toast: bool,
    #[serde(default)]
    pub enable_webhook: bool,
    #[serde(default = "default_notify_provider")]
    pub webhook_provider: String,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub telegram_bot_token: String,
    #[serde(default)]
    pub telegram_chat_id: String,
    #[serde(default = "default_true")]
    pub notify_on_panic_stop: bool,
    #[serde(default = "default_true")]
    pub notify_on_high_tier_pending: bool,
    #[serde(default = "default_true")]
    pub notify_on_cron_completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
}

fn default_notify_provider() -> String {
    "bark".to_owned()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyTestParams {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyTestResult {
    pub toast_sent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_status: Option<String>,
}

// ============================================================================
// FEAT-UI-04 / FEAT-PLUG-01: Plugin Config Persistence (`plugin.*`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginGetConfigParams {
    pub account_profile_id: AccountProfileId,
    pub plugin_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSaveConfigParams {
    pub account_profile_id: AccountProfileId,
    pub plugin_id: String,
    pub config_json: serde_json::Value,
}

// ============================================================================
// FEAT-CORE-04: Cron Delete & Immediate Trigger (`cron.*`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronScheduleIdParams {
    pub schedule_id: String,
    #[serde(default)]
    pub device_uri: Option<String>,
}

// ============================================================================
// FEAT-FGO-04..14: Two-Tier FGO Maintenance Planner (`fgo.plan_maintenance`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FgoPlanMaintenanceParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default = "default_true")]
    pub include_enhancer: bool,
    #[serde(default = "default_true")]
    pub include_seller: bool,
    /// When `true` (default), persists generated Tier-2 high-star actions to `pending_high_tier_actions`.
    #[serde(default = "default_true")]
    pub enqueue_high_tier: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedLowTierStepDto {
    pub plugin_id: String,
    pub step_id: String,
    pub description: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FgoPlanMaintenanceResult {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub dual_container_fresh: bool,
    pub missing_or_stale_containers: Vec<String>,
    pub low_tier_steps: Vec<PlannedLowTierStepDto>,
    pub proposed_high_tier_count: usize,
    pub newly_enqueued_high_tier_count: usize,
    pub seller_blocked_by_freshness_gate: bool,
}

// ============================================================================
// FEAT-V2-03: MementoMori (Global / zh-TW / MuMu 12) Daily Harvest Trial Run (`mm.*`)
// ============================================================================

fn default_mm_account_id() -> AccountProfileId {
    AccountProfileId::new("acc-main")
}
fn default_mm_one() -> u32 {
    1
}
fn default_mm_three() -> u32 {
    3
}
fn default_mm_five() -> u32 {
    5
}
fn default_mm_delay_ms() -> u64 {
    950
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MmInspectParams {
    #[serde(default)]
    pub device_uri: Option<String>,
    #[serde(default)]
    pub image_path: Option<String>,
    #[serde(default)]
    pub output_overlay_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmAnchorProbeDto {
    pub key: String,
    pub label_zh_tw: String,
    pub group: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub red_dot_present: bool,
    pub red_dot_ratio: f32,
    pub button_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmInspectResult {
    pub source: String,
    pub transport: String,
    pub physical_width: u32,
    pub physical_height: u32,
    pub screen_state: String,
    pub screen_label_zh_tw: String,
    pub bottom_nav_visible: bool,
    pub modal_backdrop_dark: bool,
    pub anchors_calibrated: bool,
    pub active_red_dot_keys: Vec<String>,
    pub anchor_probes: Vec<MmAnchorProbeDto>,
    pub overlays: Vec<RoiOverlayBox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_output_path: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmAnchorProfileResult {
    pub config_path: String,
    pub profile_json: serde_json::Value,
    pub calibrated: bool,
    pub server_region: String,
    pub locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub world_id: Option<u32>,
    pub anchor_count: usize,
    pub forbidden_zone_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmAnchorProfileSaveParams {
    /// Full `MmAnchorProfile` JSON object to validate & persist.
    pub profile_json: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmAnchorSetParams {
    pub key: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub mark_calibrated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmDailyHarvestParams {
    #[serde(default = "default_mm_account_id")]
    pub account_profile_id: AccountProfileId,
    pub device_uri: String,
    /// Task IDs (e.g. `auto_battle_claim`, `free_fast_battle`, ...); empty = all 9 Tier-1 tasks.
    #[serde(default)]
    pub tasks: Vec<String>,
    /// Default `true`: trial-run preview only, zero clicks sent.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// When `true`, skips tasks whose entry anchor has no detected red dot.
    #[serde(default)]
    pub only_when_red_dot_present: bool,
    /// Explicit override to allow live taps even when `mm_anchors.json` is still marked uncalibrated.
    #[serde(default)]
    pub allow_uncalibrated_live: bool,
    #[serde(default = "default_mm_one")]
    pub max_fast_battle_runs: u32,
    #[serde(default = "default_mm_three")]
    pub max_tower_sweeps: u32,
    #[serde(default = "default_mm_five")]
    pub max_arena_battles: u32,
    #[serde(default = "default_mm_delay_ms")]
    pub step_delay_ms: u64,
}

/// Something in a stage that the user has to look at, with the frame that shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmStageNoticeDto {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmStageOutcomeDto {
    pub task_id: String,
    pub title_zh_tw: String,
    pub status: String,
    pub planned_taps: usize,
    pub executed_taps: usize,
    pub skipped_disabled_taps: usize,
    pub blocked_diamond_guard_taps: usize,
    pub red_dot_seen: Option<bool>,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<MmStageNoticeDto>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MmDailyHarvestResult {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub device_uri: String,
    pub server_region: String,
    pub locale: String,
    pub dry_run: bool,
    pub anchors_calibrated: bool,
    pub initial_screen_state: String,
    pub initial_screen_label_zh_tw: String,
    pub total_stages: usize,
    pub completed_stages: usize,
    pub skipped_stages: usize,
    pub total_planned_taps: usize,
    pub total_executed_taps: usize,
    pub diamond_guard_blocks: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_overlay_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_screenshot_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_log_id: Option<i64>,
    pub elapsed_ms: u64,
    pub stages: Vec<MmStageOutcomeDto>,
}

// ============================================================================
// Princess Connect! Re:Dive TW (`game-pcr-tw` / `pcr-daily-routine`)
// ============================================================================

fn default_pcr_account_id() -> AccountProfileId {
    AccountProfileId::new("acc-main")
}
fn default_pcr_delay_ms() -> u64 {
    950
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcrInspectParams {
    #[serde(default)]
    pub device_uri: Option<String>,
    #[serde(default)]
    pub image_path: Option<String>,
    #[serde(default)]
    pub output_overlay_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrAnchorProbeDto {
    pub key: String,
    pub label_zh_tw: String,
    pub group: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub red_dot_present: bool,
    pub red_dot_ratio: f32,
    pub button_enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrInspectResult {
    pub source: String,
    pub transport: String,
    pub physical_width: u32,
    pub physical_height: u32,
    pub screen_state: String,
    pub screen_label_zh_tw: String,
    pub bottom_nav_visible: bool,
    pub modal_backdrop_dark: bool,
    pub anchors_calibrated: bool,
    pub active_red_dot_keys: Vec<String>,
    pub anchor_probes: Vec<PcrAnchorProbeDto>,
    pub overlays: Vec<RoiOverlayBox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_output_path: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrAnchorProfileResult {
    pub config_path: String,
    pub profile_json: serde_json::Value,
    pub calibrated: bool,
    pub server_region: String,
    pub locale: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    pub anchor_count: usize,
    pub forbidden_zone_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrAnchorProfileSaveParams {
    /// Full `PcrAnchorProfile` JSON object to validate & persist.
    pub profile_json: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrAnchorSetParams {
    pub key: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub mark_calibrated: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrDailyHarvestParams {
    #[serde(default = "default_pcr_account_id")]
    pub account_profile_id: AccountProfileId,
    pub device_uri: String,
    /// Task IDs (e.g. `guildhouse_collect`, `grotto_sweep`, ...); empty = all 8 Tier-1 tasks.
    #[serde(default)]
    pub tasks: Vec<String>,
    /// Default `true`: trial-run preview only, zero clicks sent.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// When `true`, skips tasks whose entry anchor has no detected red dot.
    #[serde(default)]
    pub only_when_red_dot_present: bool,
    /// Explicit override to allow live taps even when `pcr_tw_anchors.json` is uncalibrated.
    #[serde(default)]
    pub allow_uncalibrated_live: bool,
    #[serde(default = "default_pcr_delay_ms")]
    pub step_delay_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrStageOutcomeDto {
    pub task_id: String,
    pub title_zh_tw: String,
    pub status: String,
    pub planned_taps: usize,
    pub executed_taps: usize,
    pub skipped_disabled_taps: usize,
    pub blocked_jewel_guard_taps: usize,
    pub red_dot_seen: Option<bool>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PcrDailyHarvestResult {
    pub account_profile_id: AccountProfileId,
    pub game_id: String,
    pub device_uri: String,
    pub server_region: String,
    pub locale: String,
    pub dry_run: bool,
    pub anchors_calibrated: bool,
    pub initial_screen_state: String,
    pub initial_screen_label_zh_tw: String,
    pub total_stages: usize,
    pub completed_stages: usize,
    pub skipped_stages: usize,
    pub total_planned_taps: usize,
    pub total_executed_taps: usize,
    pub jewel_guard_blocks: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_overlay_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_screenshot_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit_log_id: Option<i64>,
    pub elapsed_ms: u64,
    pub stages: Vec<PcrStageOutcomeDto>,
}

// ============================================================================
// Android / MuMu 12 Device Environment Toolkit (`toolkit.*`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitDeviceParams {
    pub device_uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitAppStatusDto {
    pub id: String,
    pub name: String,
    pub package_name: String,
    pub category: String,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitHostProxyCandidateDto {
    pub host_port: String,
    pub port: u16,
    pub source_label: String,
    pub listening: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitEnvStatusResult {
    pub device_uri: String,
    pub adb_serial: String,
    #[serde(default)]
    pub emulator_kind: String,
    #[serde(default)]
    pub emulator_label: String,
    pub android_version: String,
    pub cpu_abi: String,
    pub display_size: String,
    pub system_locale: String,
    pub current_http_proxy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_host_lan_ip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_gateway_ip: Option<String>,
    #[serde(default)]
    pub detected_host_proxies: Vec<ToolkitHostProxyCandidateDto>,
    #[serde(default)]
    pub active_adb_reverse_rules: Vec<String>,
    #[serde(default)]
    pub root_available: bool,
    #[serde(default)]
    pub root_tproxy_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_tproxy_detail: Option<String>,
    pub gms_ready: bool,
    pub play_store_installed: bool,
    pub mementomori_installed: bool,
    pub fgo_cn_installed: bool,
    pub apps: Vec<ToolkitAppStatusDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitPresetDto {
    pub id: String,
    pub name: String,
    pub category: String,
    pub package_name: String,
    pub description: String,
    /// `download_install` (APK/XAPK download + install) or `device_action` (launch/open Play/store).
    pub action_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub official_page_url: Option<String>,
    pub requires_proxy_hint: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitInstallPackageParams {
    pub device_uri: String,
    /// Local `.apk` / `.xapk` / `.apks` / `.apkm` path OR `https://` direct download URL.
    pub source: String,
    /// Optional HTTP / SOCKS5 proxy URL (e.g. `http://127.0.0.1:7890`) used when `source` is a URL.
    #[serde(default)]
    pub proxy_url: Option<String>,
    /// Optional package name to launch automatically after installation succeeds.
    #[serde(default)]
    pub auto_launch_package: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitInstallPresetParams {
    pub device_uri: String,
    pub preset_id: String,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default = "default_true")]
    pub auto_launch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitInstallResult {
    pub ok: bool,
    pub device_uri: String,
    pub adb_serial: String,
    pub source_resolved: String,
    pub package_format: String,
    pub apk_count: usize,
    pub obb_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub launched: bool,
    pub message: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitProxyParams {
    pub device_uri: String,
    /// `host:port` (e.g. `127.0.0.1:7890`, `192.168.1.10:7890`, `10.0.2.2:7890`), bare port (`7890`),
    /// or `None` / empty to clear proxy (unless `mode == Some("adb_reverse")` with auto-detect).
    #[serde(default)]
    pub proxy_host_port: Option<String>,
    /// Proxy strategy: `"adb_reverse"` (universal across MuMu/LDPlayer/BlueStacks/Nox/USB without Allow LAN),
    /// `"gateway_lan"` (direct emulator gateway or host LAN IP), or `"clear"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Optional explicit host proxy TCP port (e.g. `7890`, `7897`, `10809`); auto-detected if omitted in `adb_reverse`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_port: Option<u16>,
    /// When `true`, applies or clears the proxy across every currently online ADB device/emulator.
    #[serde(default)]
    pub apply_to_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitProxyTestResult {
    pub ok: bool,
    pub device_uri: String,
    pub adb_serial: String,
    pub emulator_kind: String,
    pub emulator_label: String,
    pub current_http_proxy: String,
    pub active_adb_reverse_rules: Vec<String>,
    pub host_proxy_reachable: bool,
    pub device_proxy_reachable: bool,
    pub unity_tun_hint: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitActionParams {
    pub device_uri: String,
    /// One of: `launch_mumu_store`, `launch_google_installer`, `open_play_mementomori`,
    /// `launch_mementomori`, `launch_fgo_cn`, `launch_qooapp`, `launch_apkpure`,
    /// `open_locale_settings`, `set_resolution_1080p`, `reset_resolution`.
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitActionResult {
    pub ok: bool,
    pub device_uri: String,
    pub adb_serial: String,
    pub action: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitStageStepDto {
    pub key: String,
    pub label: String,
    /// One of: `pending`, `active`, `done`, `failed`, `skipped`.
    pub state: String,
}

/// Real-time staged progress notification (`event.toolkit_progress`) pushed during toolkit installs/actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolkitProgressEvent {
    pub task_label: String,
    pub device_uri: String,
    pub stage: String,
    pub stage_title: String,
    pub stage_index: u32,
    pub total_stages: u32,
    /// Overall normalized progress in `0.0..=1.0`.
    pub overall_progress: f32,
    /// Optional intra-stage progress in `0.0..=1.0` (e.g. file download percentage).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_progress: Option<f32>,
    /// Concise guidance / status note for the user.
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_downloaded: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    /// One of: `running`, `done`, `failed`.
    pub status: String,
    pub steps: Vec<ToolkitStageStepDto>,
    pub updated_at_ms: i64,
}

/// Non-root / Root in-emulator lightweight VPN proxy app (`SocksDroid` / `SuperProxy`)
/// paired with `adb reverse` so the host stays on regular System Proxy (no host TUN).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitVpnAppProxyParams {
    pub device_uri: String,
    /// Optional `host:port` or bare port; auto-detected from active host proxy if omitted.
    #[serde(default)]
    pub proxy_host_port: Option<String>,
    /// Optional HTTP/SOCKS5 proxy URL used when downloading the lightweight proxy APK.
    #[serde(default)]
    pub download_proxy_url: Option<String>,
    /// Automatically download & install `SocksDroid` if no lightweight proxy app is installed yet.
    #[serde(default = "default_true")]
    pub auto_install: bool,
    /// Proxy scope for SocksDroid: `"mm_and_gms"` (default, proxy only MementoMori + Google/Stores),
    /// `"bypass_cn"` (proxy all apps except FGO CN), or `"all"` (proxy entire emulator).
    #[serde(default)]
    pub scope: Option<String>,
    /// Automatically write SocksDroid Server IP, Port, DNS, Connect on Boot, and Per-app list
    /// (via Root SharedPreferences fast-path if available, or non-root UI automation fallback).
    #[serde(default = "default_true")]
    pub auto_configure: bool,
    /// Automatically toggle the SocksDroid VPN switch ON and confirm the Android VPN dialog.
    #[serde(default = "default_true")]
    pub auto_connect: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitVpnAppProxyResult {
    pub ok: bool,
    pub device_uri: String,
    pub adb_serial: String,
    pub app_package: String,
    pub app_name: String,
    pub installed_now: bool,
    pub reverse_port: u16,
    pub server_address: String,
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub config_method: String,
    #[serde(default)]
    pub vpn_connected: bool,
    #[serde(default)]
    pub scope: String,
    pub message: String,
}

/// Solution 3: Root in-emulator transparent proxy (`adb reverse` + `sing-box` redirect/DNS hijack
/// + atomic `iptables` chain `EPHEMERIS_TPROXY`), zero VPN prompt and zero Windows TUN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitRootTproxyParams {
    pub device_uri: String,
    /// One of: `"enable"`, `"disable"`, or `"status"`.
    pub action: String,
    /// Optional `host:port` or bare port; auto-detected from active host proxy if omitted.
    #[serde(default)]
    pub proxy_host_port: Option<String>,
    /// Upstream host proxy protocol: `"auto"` (default), `"http"`, or `"socks"`.
    #[serde(default)]
    pub proxy_protocol: Option<String>,
    /// Traffic scope: `"mm_and_gms"` (default, only MementoMori + Google/Store UIDs) or `"all"`.
    #[serde(default)]
    pub scope: Option<String>,
    /// Redirect UDP/53 through `sing-box` remote TCP DNS over host proxy to bypass DNS pollution.
    #[serde(default = "default_true")]
    pub hijack_dns: bool,
    /// Optional proxy URL used when downloading `sing-box` Android binary on first run.
    #[serde(default)]
    pub download_proxy_url: Option<String>,
    /// Optional local path to a pre-downloaded `sing-box` binary or `.tar.gz` archive.
    #[serde(default)]
    pub local_singbox_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolkitRootTproxyResult {
    pub ok: bool,
    pub active: bool,
    pub root_available: bool,
    pub device_uri: String,
    pub adb_serial: String,
    pub cpu_abi: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_port: Option<u16>,
    pub proxy_protocol: String,
    pub scope: String,
    pub hijack_dns: bool,
    #[serde(default)]
    pub matched_uids: Vec<String>,
    pub message: String,
}

// ============================================================================
// V2 FGO Extension Plugins (`FEAT-V2-01` / `FEAT-V2-02`) & Portable Backup (`FEAT-V2-04`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoPresentBoxPlanParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    /// Optional explicit config override (falls back to saved `fgo-present-box` plugin config).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_override: Option<Value>,
    /// Optional explicit entries snapshot (if omitted, synthesizes a safe ledger capacity preview).
    #[serde(default)]
    pub sample_entries: Vec<Value>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoPresentBoxPlanResult {
    pub account_profile_id: AccountProfileId,
    pub dry_run: bool,
    pub free_servant_slots: u32,
    pub free_ce_slots: u32,
    pub planned_claim_count: usize,
    pub skipped_count: usize,
    pub stopped_by_capacity_guard: bool,
    pub plan_json: Value,
    pub safety_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoFpGachaPlanParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default)]
    pub current_fp: Option<u64>,
    #[serde(default)]
    pub daily_free_roll_available: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_override: Option<Value>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoFpGachaPlanResult {
    pub account_profile_id: AccountProfileId,
    pub dry_run: bool,
    pub banner_locked_to: String,
    pub planned_ten_rolls: u32,
    pub total_fp_cost: u64,
    pub remaining_fp_after: u64,
    pub planned_cleanup_cycles: u32,
    pub plan_json: Value,
    pub safety_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoLotteryPlanParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default)]
    pub available_currency: Option<u64>,
    #[serde(default)]
    pub current_present_box_entries: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_override: Option<Value>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoLotteryPlanResult {
    pub account_profile_id: AccountProfileId,
    pub dry_run: bool,
    pub start_box: u32,
    pub end_box: u32,
    pub planned_boxes: u32,
    pub total_currency_cost: u64,
    pub remaining_currency: u64,
    pub estimated_mana_prisms: u64,
    pub estimated_friend_points: u64,
    pub present_box_handoffs: u32,
    pub paused_by_present_box_guard: bool,
    pub plan_json: Value,
    pub safety_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoBattleLoopPlanParams {
    pub account_profile_id: AccountProfileId,
    #[serde(default = "default_fgo_game_id")]
    pub game_id: String,
    #[serde(default = "default_current_ap")]
    pub current_ap: u32,
    #[serde(default = "default_current_ap")]
    pub max_ap_pool: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_override: Option<Value>,
    #[serde(default = "default_true")]
    pub dry_run: bool,
}

fn default_current_ap() -> u32 {
    140
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FgoBattleLoopPlanResult {
    pub account_profile_id: AccountProfileId,
    pub dry_run: bool,
    pub script_name: String,
    pub planned_runs: u32,
    pub total_ap_required: u32,
    pub estimated_apples_needed: u32,
    pub wave_count: usize,
    pub total_actions_per_run: usize,
    pub plan_json: Value,
    pub safety_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigExportBundleParams {
    /// Output JSON path (if omitted, saves under `~/.ephemeris/exports/ephemeris-bundle-<ts>.json`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    /// Redact webhook secrets/URLs and API keys by default (`true`).
    #[serde(default = "default_true")]
    pub redact_secrets: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigExportBundleResult {
    pub bundle_path: String,
    pub schema_version: String,
    pub sha256: String,
    pub account_count: usize,
    pub retention_policy_count: usize,
    pub cron_schedule_count: usize,
    pub custom_script_count: usize,
    pub includes_mm_anchors: bool,
    pub secrets_redacted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigImportBundleParams {
    pub bundle_path: String,
    /// When `true` (default), validates integrity & scripts without mutating SQLite or disk files.
    #[serde(default = "default_true")]
    pub dry_run: bool,
    /// Optional SHA-256 verification override (if set, must match bundle file SHA-256).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigImportBundleResult {
    pub ok: bool,
    pub dry_run: bool,
    pub bundle_path: String,
    pub sha256: String,
    pub accounts_imported: usize,
    pub retention_policies_imported: usize,
    pub cron_schedules_imported: usize,
    pub custom_scripts_imported: usize,
    pub mm_anchors_imported: bool,
    pub warnings: Vec<String>,
}
