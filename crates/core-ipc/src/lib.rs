//! Ephemeris local IPC control plane and OS shared memory RGBA texture ring (`core-ipc`).

pub mod protocol;
pub mod shm_ring;
pub mod transport;

pub use protocol::{
    error_codes, read_frame, write_frame, AccountDeleteParams, AccountProfileDto,
    AccountUpsertParams, AdbActionResult, AdbConnectParams, AdbDisconnectParams, AdbPairParams,
    AdbTcpipParams, AiAnalyzeScreenParams, AiAnalyzeScreenResult, AiBoxAdvisorParams,
    AiBoxAdvisorResult, AiConfigDto, AiPointHint, AssetsSyncParams, AssetsSyncResult,
    AuditLogItemDto, AutoLockSlotActionDto, ConfigExportBundleParams, ConfigExportBundleResult,
    ConfigImportBundleParams, ConfigImportBundleResult, CronScheduleIdParams, DaemonPingResult,
    DaemonShutdownParams, DeviceCaptureParams, DeviceCaptureResult, DeviceScrollTopParams,
    DeviceScrollTopResult, DuplicateStatItemDto, ExtractedElementCandidateDto,
    FgoBattleLoopPlanParams, FgoBattleLoopPlanResult, FgoFpGachaPlanParams, FgoFpGachaPlanResult,
    FgoLotteryPlanParams, FgoLotteryPlanResult, FgoPlanMaintenanceParams, FgoPlanMaintenanceResult,
    FgoPresentBoxPlanParams, FgoPresentBoxPlanResult, FrameReadyEvent, InspectedCellSummary,
    InventoryAutoLockParams, InventoryAutoLockResult, InventoryExportParams, InventoryExportResult,
    InventoryLockAuditParams, InventoryLockAuditResult, InventoryScanParams, InventoryScanResult,
    InventoryScannedItem, IpcError, LedgerAuditLogsParams, LedgerDuplicateStatsParams,
    LedgerDuplicateStatsResult, LedgerGalleryItem, LedgerGalleryParams, LedgerGalleryResult,
    LedgerUpdateRetentionParams, LockAuditItemDto, LogsExportParams, LogsExportResult,
    LogsRecentParams, LogsRecentResult, ManagedProcessInfo, MmAnchorProbeDto,
    MmAnchorProfileResult, MmAnchorProfileSaveParams, MmAnchorSetParams, MmDailyHarvestParams,
    MmDailyHarvestResult, MmInspectParams, MmInspectResult, MmStageNoticeDto, MmStageOutcomeDto,
    NotifyConfigDto, NotifyTestParams, NotifyTestResult, PanicStopAllParams, PanicStopAllResult,
    PanicStopEvent, PcrAnchorProbeDto, PcrAnchorProfileResult, PcrAnchorProfileSaveParams,
    PcrAnchorSetParams, PcrDailyHarvestParams, PcrDailyHarvestResult, PcrInspectParams,
    PcrInspectResult, PcrStageOutcomeDto, PlannedLowTierStepDto, PluginGetConfigParams,
    PluginSaveConfigParams, PluginTaskSpec, PreviewSubscribeParams, PreviewSubscribeResult,
    ProcessListResult, ProcessStopAllParams, ProcessStopAllResult, RpcErrorObject, RpcNotification,
    RpcRequest, RpcResponse, RpcWireMessage, RuntimeLogEntry, ScriptCaptureExtractParams,
    ScriptCaptureExtractResult, ScriptCropElementParams, ScriptDeleteElementParams,
    ScriptElementAssetDto, ScriptExportBundleParams, ScriptExportBundleResult,
    ScriptForbiddenZoneDto, ScriptIdParams, ScriptImportBundleParams, ScriptImportBundleResult,
    ScriptListElementsParams, ScriptListElementsResult, ScriptListResult, ScriptRecentCaptureDto,
    ScriptRectDto, ScriptRunParams, ScriptRunResult, ScriptSaveParams, ScriptStepOutcomeDto,
    ScriptSummaryDto, ScriptValidateParams, ScriptValidateResult, ScriptValidationIssueDto,
    SessionIdParams, SessionStartParams, SessionState, SessionSummary, ToolkitActionParams,
    ToolkitActionResult, ToolkitAppStatusDto, ToolkitDeviceParams, ToolkitEnvStatusResult,
    ToolkitHostProxyCandidateDto, ToolkitInstallPackageParams, ToolkitInstallPresetParams,
    ToolkitInstallResult, ToolkitPresetDto, ToolkitProgressEvent, ToolkitProxyParams,
    ToolkitProxyTestResult, ToolkitRootTproxyParams, ToolkitRootTproxyResult, ToolkitStageStepDto,
    ToolkitVpnAppProxyParams, ToolkitVpnAppProxyResult, VisionInspectParams, VisionInspectResult,
    JSONRPC_VERSION, MAX_IPC_FRAME_BYTES, PROTOCOL_VERSION,
};
pub use shm_ring::{
    compute_ring_bytes, format_shm_name, SharedMemoryHeader, ShmRingInfo, ShmRingReader,
    ShmRingWriter, SHM_HEADER_SIZE, SHM_MAGIC, SHM_SLOT_COUNT,
};
pub use transport::{
    read_rpc_request, write_rpc_notification, write_rpc_response, IpcClient, IpcEndpoint,
    IpcListener, IpcStream,
};
