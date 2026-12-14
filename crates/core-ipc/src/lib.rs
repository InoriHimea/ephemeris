//! Ephemeris local IPC control plane and OS shared memory RGBA texture ring (`core-ipc`).

pub mod protocol;
pub mod shm_ring;
pub mod transport;

pub use protocol::{
    error_codes, read_frame, write_frame, AdbActionResult, AdbConnectParams, AdbDisconnectParams,
    AdbPairParams, AdbTcpipParams, AiAnalyzeScreenParams, AiAnalyzeScreenResult,
    AiBoxAdvisorParams, AiBoxAdvisorResult, AiConfigDto, AiPointHint, AssetsSyncParams,
    AssetsSyncResult, AuditLogItemDto, DaemonPingResult, DaemonShutdownParams, DeviceCaptureParams,
    DeviceCaptureResult, DeviceScrollTopParams, DeviceScrollTopResult, FrameReadyEvent,
    InspectedCellSummary, InventoryExportParams, InventoryExportResult, InventoryScanParams,
    InventoryScanResult, InventoryScannedItem, IpcError, LedgerAuditLogsParams, LedgerGalleryItem,
    LedgerGalleryParams, LedgerGalleryResult, LedgerUpdateRetentionParams, LogsExportParams,
    LogsExportResult, LogsRecentParams, LogsRecentResult, ManagedProcessInfo, PanicStopAllParams,
    PanicStopAllResult, PanicStopEvent, PluginTaskSpec, PreviewSubscribeParams,
    PreviewSubscribeResult, ProcessListResult, ProcessStopAllParams, ProcessStopAllResult,
    RpcErrorObject, RpcNotification, RpcRequest, RpcResponse, RpcWireMessage, RuntimeLogEntry,
    SessionIdParams, SessionStartParams, SessionState, SessionSummary, VisionInspectParams,
    VisionInspectResult, JSONRPC_VERSION, MAX_IPC_FRAME_BYTES, PROTOCOL_VERSION,
};
pub use shm_ring::{
    compute_ring_bytes, format_shm_name, SharedMemoryHeader, ShmRingInfo, ShmRingReader,
    ShmRingWriter, SHM_HEADER_SIZE, SHM_MAGIC, SHM_SLOT_COUNT,
};
pub use transport::{
    read_rpc_request, write_rpc_notification, write_rpc_response, IpcClient, IpcEndpoint,
    IpcListener, IpcStream,
};
