//! `ephemerisd` JSON-RPC 2.0 server, device discovery, and global event broadcast (`T1-11`).

use crate::ai_assistant::{
    advise_box_with_ai, analyze_live_screen_with_ai, load_ai_config, save_ai_config,
};
use crate::auto_lock::run_live_auto_lock;
use crate::backup::{export_config_bundle, import_config_bundle};
use crate::cron::CronSpec;
use crate::fgo_planner::run_fgo_maintenance_planner;
use crate::fgo_v2::{
    run_fgo_battle_loop_planner, run_fgo_fp_gacha_planner, run_fgo_lottery_planner,
    run_fgo_present_box_planner,
};
use crate::live_harvest::{spawn_mirror, HarvestRegistry};
use crate::live_runner::{
    auto_discover_default_ephpack, build_ledger_gallery, capture_device_to_png,
    compute_and_export_duplicate_stats, ensure_account_profile, export_inventory_from_ledger,
    inspect_frame_or_device, scan_live_inventory, scroll_device_to_top,
    seed_offline_catalog_from_default_pack, LoadedFeaturePack,
};
use crate::lock_audit::run_live_lock_audit;
use crate::mm_runner::{
    get_mm_anchor_profile_dto, inspect_mm_device_or_image, reset_mm_anchor_profile,
    run_live_mm_daily_harvest, run_live_mm_daily_harvest_mirrored, save_mm_anchor_profile_dto,
    set_single_mm_anchor,
};
use crate::notify::{
    dispatch_notification, load_notify_config, notify_config_path, save_notify_config,
    NotificationMessage, NotifyConfig, NotifySeverity,
};
use crate::pcr_runner::{
    get_pcr_anchor_profile_dto, inspect_pcr_device_or_image, reset_pcr_anchor_profile,
    run_live_pcr_daily_harvest, save_pcr_anchor_profile_dto, set_single_pcr_anchor,
};
use crate::runtime_log::{log_error, log_info, log_warn, RuntimeLogHub};
use crate::script_elements::{
    capture_and_extract_elements, crop_and_save_element, delete_script_element,
    export_script_bundle, import_script_bundle, list_script_elements,
};
use crate::script_runner::{
    delete_script, list_scripts, load_script, run_task_script, save_script_json,
    validate_script_json,
};
use crate::session::{SessionError, SessionManager};
use crate::toolkit::{
    inspect_device_env, install_package_with_progress, install_preset_with_progress,
    list_toolkit_presets, manage_root_tproxy_with_progress, run_device_action, set_device_proxy,
    setup_vpn_app_proxy_with_progress, test_device_proxy,
};
use core_hal::{
    adb_connect_wireless, adb_disconnect_wireless, adb_enable_tcpip, adb_kill_server,
    adb_list_mdns_services, adb_mdns_check, adb_pair_wireless, adb_resolved_binary_path,
    adb_server_is_running, adb_start_server, AndroidDirectEnumerator, CompositeEnumerator,
    LdPlayer9Enumerator, MuMu12Enumerator,
};
use core_ipc::{
    error_codes, read_frame, write_frame, AccountDeleteParams, AccountProfileDto,
    AccountUpsertParams, AdbActionResult, AdbConnectParams, AdbDisconnectParams, AdbPairParams,
    AdbTcpipParams, AiAnalyzeScreenParams, AiBoxAdvisorParams, AiConfigDto, AssetsSyncParams,
    AssetsSyncResult, AuditLogItemDto, ConfigExportBundleParams, ConfigImportBundleParams,
    CronScheduleIdParams, DaemonPingResult, DaemonShutdownParams, DeviceCaptureParams,
    DeviceScrollTopParams, FgoBattleLoopPlanParams, FgoFpGachaPlanParams, FgoLotteryPlanParams,
    FgoPlanMaintenanceParams, FgoPresentBoxPlanParams, InventoryAutoLockParams,
    InventoryExportParams, InventoryLockAuditParams, InventoryScanParams, IpcEndpoint, IpcListener,
    IpcStream, LedgerAuditLogsParams, LedgerDuplicateStatsParams, LedgerGalleryParams,
    LedgerUpdateRetentionParams, LogsExportParams, LogsRecentParams, ManagedProcessInfo,
    MmAnchorProfileSaveParams, MmAnchorSetParams, MmDailyHarvestParams, MmInspectParams,
    NotifyConfigDto, NotifyTestParams, NotifyTestResult, PanicStopAllParams, PanicStopAllResult,
    PanicStopEvent, PcrAnchorProfileSaveParams, PcrAnchorSetParams, PcrDailyHarvestParams,
    PcrInspectParams, PluginGetConfigParams, PluginSaveConfigParams, PreviewSubscribeParams,
    ProcessListResult, ProcessStopAllParams, ProcessStopAllResult, RpcNotification, RpcRequest,
    RpcResponse, ScriptIdParams, ScriptRunParams, ScriptSaveParams, ScriptValidateParams,
    SessionIdParams, SessionStartParams, SessionState, SessionSummary, ToolkitActionParams,
    ToolkitDeviceParams, ToolkitInstallPackageParams, ToolkitInstallPresetParams,
    ToolkitProxyParams, ToolkitRootTproxyParams, ToolkitVpnAppProxyParams, VisionInspectParams,
    PROTOCOL_VERSION,
};
use core_ledger::{
    now_epoch_ms, AccountProfile, ActionPolicy, AuditEventType, CronSchedule, LedgerStore,
    OperationKind, PendingActionStatus, PolicyScope, RetentionPolicy,
};
use core_plugin_host::{load_epkg_file, LoadedEpkg, PluginTrustPolicy};
use ephemeris_plugin_sdk::{AccountProfileId, ActionId, SessionId};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{broadcast, watch, Mutex};

/// Runtime configuration for `EphemerisDaemon`.
#[derive(Debug, Clone)]
pub struct DaemonConfig {
    pub endpoint: IpcEndpoint,
    pub dev_mode: bool,
    pub preview_width: u32,
    pub preview_height: u32,
    pub data_dir: Option<PathBuf>,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            endpoint: IpcEndpoint::default_user_endpoint(),
            dev_mode: false,
            preview_width: 1920,
            preview_height: 1080,
            data_dir: None,
        }
    }
}

struct SharedState {
    started_at: Instant,
    dev_mode: bool,
    sessions: Mutex<SessionManager>,
    ledger: LedgerStore,
    installed_plugins: Mutex<HashMap<String, LoadedEpkg>>,
    enumerator: CompositeEnumerator,
    events_tx: broadcast::Sender<RpcNotification>,
    harvests: Arc<HarvestRegistry>,
    logs: Arc<RuntimeLogHub>,
    shutdown_tx: watch::Sender<bool>,
    active_ipc_clients: AtomicUsize,
}

/// Headless Ephemeris daemon process server.
pub struct EphemerisDaemon {
    config: DaemonConfig,
    state: Arc<SharedState>,
    shutdown_rx: watch::Receiver<bool>,
}

impl EphemerisDaemon {
    pub fn new(config: DaemonConfig) -> Self {
        let mut enumerator = CompositeEnumerator::new();
        enumerator.register(MuMu12Enumerator);
        enumerator.register(LdPlayer9Enumerator::default());
        enumerator.register(AndroidDirectEnumerator::default());

        let ledger = match &config.data_dir {
            Some(dir) => LedgerStore::open(dir.join("ephemeris.db"), dir)
                .unwrap_or_else(|_| LedgerStore::open_in_memory(dir).expect("in-memory ledger")),
            None => LedgerStore::open_in_memory(std::env::temp_dir()).expect("in-memory ledger"),
        };

        let (events_tx, _) = broadcast::channel(512);
        let logs = RuntimeLogHub::init(ledger.data_root(), events_tx.clone());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        logs.record(
            "INFO",
            "daemon",
            format!(
                "ephemerisd v{} 启动 (PID {} · 数据目录 {} · dev_mode={})",
                env!("CARGO_PKG_VERSION"),
                std::process::id(),
                ledger.data_root().display(),
                config.dev_mode
            ),
        );

        // Pre-seed full offline catalog into SQLite & extract bundled 128x128 offline portraits once
        if let Some((ver, cat_cnt, thumb_cnt)) = seed_offline_catalog_from_default_pack(&ledger) {
            tracing::info!(
                pack_version = %ver,
                catalog_count = cat_cnt,
                offline_thumbs = thumb_cnt,
                "pre-seeded full offline catalog and portrait cache"
            );
            logs.record(
                "INFO",
                "daemon",
                format!(
                    "已预载全量离线图鉴与头像：特征包 {ver} · 图鉴 {cat_cnt} 条 · 离线头像 {thumb_cnt} 张"
                ),
            );
        }

        let state = Arc::new(SharedState {
            started_at: Instant::now(),
            dev_mode: config.dev_mode,
            sessions: Mutex::new(SessionManager::new(
                config.preview_width,
                config.preview_height,
            )),
            ledger,
            installed_plugins: Mutex::new(HashMap::new()),
            enumerator,
            events_tx,
            harvests: Arc::default(),
            logs,
            shutdown_tx,
            active_ipc_clients: AtomicUsize::new(0),
        });

        Self {
            config,
            state,
            shutdown_rx,
        }
    }

    /// Returns a handle allowing tests or OS signal handlers to trigger shutdown.
    pub fn shutdown_trigger(&self) -> watch::Sender<bool> {
        self.state.shutdown_tx.clone()
    }

    /// Binds the IPC endpoint and serves clients until `daemon.shutdown` or external signal.
    pub async fn run(mut self) -> anyhow::Result<()> {
        let mut listener = IpcListener::bind(&self.config.endpoint)?;
        tracing::info!(
            endpoint = %self.config.endpoint.display_string(),
            dev_mode = self.config.dev_mode,
            "ephemerisd listening"
        );

        // Background Cron scheduler loop (`FEAT-CORE-04`): ticks every 30s and fires due schedules.
        let cron_state = Arc::clone(&self.state);
        let mut cron_shutdown = self.shutdown_rx.clone();
        let cron_handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(30));
            // Skip immediate tick at startup so daemon binds & settles cleanly first
            ticker.tick().await;
            loop {
                tokio::select! {
                    changed = cron_shutdown.changed() => {
                        if changed.is_err() || *cron_shutdown.borrow() {
                            break;
                        }
                    }
                    _ = ticker.tick() => {
                        run_due_cron_schedules(&cron_state).await;
                    }
                }
            }
        });

        loop {
            tokio::select! {
                changed = self.shutdown_rx.changed() => {
                    if changed.is_err() || *self.shutdown_rx.borrow() {
                        tracing::info!("ephemerisd shutting down cleanly");
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok(stream) => {
                            let state = Arc::clone(&self.state);
                            let shutdown_rx = self.shutdown_rx.clone();
                            tokio::spawn(async move {
                                if let Err(err) = handle_client(stream, state, shutdown_rx).await {
                                    tracing::debug!(error = %err, "IPC client disconnected");
                                }
                            });
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "IPC accept error");
                        }
                    }
                }
            }
        }

        cron_handle.abort();
        Ok(())
    }
}

async fn handle_client(
    stream: IpcStream,
    state: Arc<SharedState>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    struct ClientCountGuard(Arc<SharedState>);
    impl Drop for ClientCountGuard {
        fn drop(&mut self) {
            self.0.active_ipc_clients.fetch_sub(1, Ordering::Relaxed);
        }
    }
    state.active_ipc_clients.fetch_add(1, Ordering::Relaxed);
    let _client_guard = ClientCountGuard(Arc::clone(&state));

    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut events_rx = state.events_tx.subscribe();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<serde_json::Value>(64);

    // Dedicated writer task: serializes both RPC responses and pushed notifications
    // without ever cancelling `read_frame` mid-stream.
    let writer_handle = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if write_frame(&mut writer, &msg).await.is_err() {
                break;
            }
        }
    });

    // Forward daemon broadcast notifications to this client's outbound queue.
    let out_tx_events = out_tx.clone();
    let mut shutdown_rx_events = shutdown_rx.clone();
    let forward_handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown_rx_events.changed() => {
                    if changed.is_err() || *shutdown_rx_events.borrow() {
                        break;
                    }
                }
                event = events_rx.recv() => {
                    match event {
                        Ok(notif) => {
                            if let Ok(val) = serde_json::to_value(&notif) {
                                if out_tx_events.send(val).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::debug!(skipped, "client lagged behind broadcast notifications");
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    // Dedicated reader loop: never cancelled by outbound notifications.
    loop {
        let req = tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            res = read_frame::<_, RpcRequest>(&mut reader) => res,
        };

        match req {
            Ok(request) => {
                // A harvest runs for many minutes. Serve it off the read loop so that panic stop,
                // previews and heartbeats on this connection are not queued behind it.
                if matches!(
                    request.method.as_str(),
                    "mm.daily_harvest" | "pcr.daily_harvest" | "script.run"
                ) {
                    let state = Arc::clone(&state);
                    let out_tx = out_tx.clone();
                    tokio::spawn(async move {
                        let response = dispatch_rpc(&state, request).await;
                        if let Ok(val) = serde_json::to_value(&response) {
                            // The client may have disconnected; the run itself is finished.
                            let _ = out_tx.send(val).await;
                        }
                    });
                    continue;
                }
                let is_shutdown_method = request.method == "daemon.shutdown";
                let is_stop_all_method = request.method == "process.stop_all";
                let response = dispatch_rpc(&state, request).await;
                let ok_shutdown = response.error.is_none()
                    && (is_shutdown_method
                        || (is_stop_all_method
                            && response
                                .result
                                .as_ref()
                                .and_then(|r| r.get("daemon_shutting_down"))
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false)));
                if let Ok(val) = serde_json::to_value(&response) {
                    if out_tx.send(val).await.is_err() {
                        break;
                    }
                }
                if ok_shutdown {
                    // Signal shutdown only after enqueueing the response frame.
                    let _ = state.shutdown_tx.send(true);
                    break;
                }
            }
            Err(core_ipc::IpcError::ConnectionClosed) => break,
            Err(err) => {
                forward_handle.abort();
                drop(out_tx);
                let _ = writer_handle.await;
                return Err(err.into());
            }
        }
    }

    forward_handle.abort();
    drop(out_tx);
    let _ = writer_handle.await;
    Ok(())
}

async fn dispatch_rpc(state: &Arc<SharedState>, req: RpcRequest) -> RpcResponse {
    let id = req.id.clone();
    match req.method.as_str() {
        "daemon.ping" => {
            let result = DaemonPingResult {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                protocol_ver: PROTOCOL_VERSION,
                pid: std::process::id(),
                uptime_ms: state.started_at.elapsed().as_millis() as u64,
                dev_mode: state.dev_mode,
            };
            RpcResponse::ok(id, serde_json::to_value(result).unwrap_or(Value::Null))
        }
        "daemon.shutdown" => {
            let params: DaemonShutdownParams =
                serde_json::from_value(req.params).unwrap_or(DaemonShutdownParams { force: false });
            let has_write = state.sessions.lock().await.has_active_write_session();
            if has_write && !params.force {
                return RpcResponse::err(
                    id,
                    error_codes::ACTIVE_WRITE_SESSION,
                    "cannot shutdown while an active write session is running; pass force=true to override",
                    None,
                );
            }
            state.harvests.cancel_all();
            let stopped = state
                .sessions
                .lock()
                .await
                .panic_stop_all("daemon_shutdown");
            for sid in &stopped {
                let _ = state.ledger.revoke_session_tokens(sid);
            }
            RpcResponse::ok(
                id,
                json!({ "shutting_down": true, "stopped_sessions": stopped.len() }),
            )
        }
        "process.list" => {
            let sessions_snapshot = state.sessions.lock().await.list_sessions();
            let active_sessions = sessions_snapshot
                .iter()
                .filter(|s| matches!(s.state, SessionState::Running | SessionState::Paused))
                .count();
            let active_write_sessions = sessions_snapshot
                .iter()
                .filter(|s| {
                    matches!(s.state, SessionState::Running | SessionState::Paused)
                        && s.is_write_session
                })
                .count();
            let connected_ipc_clients = state.active_ipc_clients.load(Ordering::Relaxed);
            let daemon_exe = std::env::current_exe()
                .ok()
                .map(|p| p.to_string_lossy().into_owned());
            let adb_running = adb_server_is_running().await;
            let adb_bin = adb_resolved_binary_path(None);

            let processes = vec![
                ManagedProcessInfo {
                    id: "ephemerisd".to_owned(),
                    name: "ephemerisd 后台守护进程".to_owned(),
                    kind: "daemon".to_owned(),
                    pid: Some(std::process::id()),
                    status: "RUNNING".to_owned(),
                    uptime_ms: Some(state.started_at.elapsed().as_millis() as u64),
                    executable_path: daemon_exe,
                    detail: format!(
                        "v{} · {} 个活跃会话 · {} 个 IPC 连接 · 数据目录 {}",
                        env!("CARGO_PKG_VERSION"),
                        active_sessions,
                        connected_ipc_clients,
                        state.ledger.data_root().display()
                    ),
                    can_start: false,
                    can_stop: true,
                    can_restart: true,
                },
                ManagedProcessInfo {
                    id: "adb-server".to_owned(),
                    name: "Android 调试桥服务 (adb)".to_owned(),
                    kind: "adb_server".to_owned(),
                    pid: None,
                    status: if adb_running { "RUNNING" } else { "STOPPED" }.to_owned(),
                    uptime_ms: None,
                    executable_path: adb_bin.clone(),
                    detail: if adb_running {
                        format!(
                            "监听 127.0.0.1:5037 · {}",
                            adb_bin.as_deref().unwrap_or("adb")
                        )
                    } else {
                        "未启动（仅在连接手机或 ADB 模拟器时按需启用）".to_owned()
                    },
                    can_start: !adb_running,
                    can_stop: adb_running,
                    can_restart: true,
                },
            ];

            let res = ProcessListResult {
                daemon_pid: std::process::id(),
                active_sessions,
                active_write_sessions,
                connected_ipc_clients,
                processes,
            };
            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
        }
        "process.adb_start" => match adb_start_server(None).await {
            Ok(message) => RpcResponse::ok(
                id,
                serde_json::to_value(AdbActionResult {
                    ok: true,
                    message,
                    suggested_address: None,
                })
                .unwrap_or(Value::Null),
            ),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "process.adb_kill" => match adb_kill_server(None).await {
            Ok(message) => RpcResponse::ok(
                id,
                serde_json::to_value(AdbActionResult {
                    ok: true,
                    message,
                    suggested_address: None,
                })
                .unwrap_or(Value::Null),
            ),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "process.adb_restart" => {
            let _ = adb_kill_server(None).await;
            match adb_start_server(None).await {
                Ok(message) => RpcResponse::ok(
                    id,
                    serde_json::to_value(AdbActionResult {
                        ok: true,
                        message,
                        suggested_address: None,
                    })
                    .unwrap_or(Value::Null),
                ),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            }
        }
        "process.stop_all" => {
            let params: ProcessStopAllParams =
                serde_json::from_value(req.params).unwrap_or(ProcessStopAllParams {
                    stop_daemon: true,
                    stop_adb: false,
                    force: false,
                    reason: None,
                });
            let has_write = state.sessions.lock().await.has_active_write_session();
            if has_write && !params.force {
                return RpcResponse::err(
                    id,
                    error_codes::ACTIVE_WRITE_SESSION,
                    "cannot stop processes while an active write session is running; pass force=true to override",
                    None,
                );
            }
            let reason = params
                .reason
                .as_deref()
                .unwrap_or("process_stop_all")
                .to_owned();
            state.harvests.cancel_all();
            let stopped = state.sessions.lock().await.panic_stop_all(&reason);
            for sid in &stopped {
                let _ = state.ledger.revoke_session_tokens(sid);
            }

            let (adb_stopped, adb_message) = if params.stop_adb {
                match adb_kill_server(None).await {
                    Ok(msg) => (true, Some(msg)),
                    Err(err) => (false, Some(err.to_string())),
                }
            } else {
                (false, None)
            };

            let res = ProcessStopAllResult {
                stopped_sessions: stopped.len(),
                adb_stopped,
                adb_message,
                daemon_shutting_down: params.stop_daemon,
            };
            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
        }
        "device.discover" => {
            let devices = state.enumerator.discover_all().await;
            RpcResponse::ok(id, serde_json::to_value(devices).unwrap_or(json!([])))
        }
        "device.adb_pair" => match serde_json::from_value::<AdbPairParams>(req.params) {
            Ok(params) => match adb_pair_wireless(None, &params.address, &params.code).await {
                Ok(message) => {
                    let res = AdbActionResult {
                        ok: true,
                        message,
                        suggested_address: None,
                    };
                    RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "device.adb_connect" => match serde_json::from_value::<AdbConnectParams>(req.params) {
            Ok(params) => match adb_connect_wireless(None, &params.address).await {
                Ok(message) => {
                    let res = AdbActionResult {
                        ok: true,
                        message,
                        suggested_address: Some(params.address),
                    };
                    RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "device.adb_disconnect" => {
            let params: AdbDisconnectParams =
                serde_json::from_value(req.params).unwrap_or(AdbDisconnectParams { address: None });
            match adb_disconnect_wireless(None, params.address.as_deref()).await {
                Ok(message) => {
                    let res = AdbActionResult {
                        ok: true,
                        message,
                        suggested_address: None,
                    };
                    RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            }
        }
        "device.adb_tcpip" => {
            let params: AdbTcpipParams =
                serde_json::from_value(req.params).unwrap_or(AdbTcpipParams {
                    serial: None,
                    port: 5555,
                });
            match adb_enable_tcpip(None, params.serial.as_deref(), params.port).await {
                Ok(tcpip) => {
                    let res = AdbActionResult {
                        ok: true,
                        message: tcpip.message,
                        suggested_address: tcpip.suggested_address,
                    };
                    RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            }
        }
        "device.adb_mdns" => match adb_list_mdns_services(None).await {
            Ok(services) => {
                RpcResponse::ok(id, serde_json::to_value(services).unwrap_or(json!([])))
            }
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "device.adb_mdns_check" => match adb_mdns_check(None).await {
            Ok(message) => {
                let res = AdbActionResult {
                    ok: true,
                    message,
                    suggested_address: None,
                };
                RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
            }
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "device.capture" => match serde_json::from_value::<DeviceCaptureParams>(req.params) {
            Ok(params) => match capture_device_to_png(&params).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "device.scroll_to_top" => {
            match serde_json::from_value::<DeviceScrollTopParams>(req.params) {
                Ok(params) => match scroll_device_to_top(&params).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "vision.inspect" => match serde_json::from_value::<VisionInspectParams>(req.params) {
            Ok(params) => {
                // Prevent periodic background `vision.inspect` from opening a competing
                // `nemu_connect` IPC handle while an active scan session owns the same device.
                if let Some(ref uri) = params.device_uri {
                    let device_busy = {
                        let mgr = state.sessions.lock().await;
                        mgr.list_sessions()
                            .into_iter()
                            .any(|s| s.device_uri == *uri && s.state == SessionState::Running)
                    };
                    if device_busy {
                        return RpcResponse::err(
                            id,
                            error_codes::DEVICE_BUSY,
                            format!("device {uri} is busy with an active scan session"),
                            None,
                        );
                    }
                }
                match inspect_frame_or_device(&params).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "inventory.scan" => match serde_json::from_value::<InventoryScanParams>(req.params) {
            Ok(params) => {
                let events_tx = state.events_tx.clone();
                match scan_live_inventory(
                    &params,
                    &state.ledger,
                    None,
                    |_, _| {},
                    move |preview| {
                        let _ = events_tx.send(RpcNotification::new(
                            "event.preview_updated",
                            serde_json::to_value(&preview).unwrap_or(Value::Null),
                        ));
                    },
                )
                .await
                {
                    Ok(res) => {
                        let _ = state.ledger.record_audit_log(
                            &params.account_profile_id,
                            &SessionId::new(format!("scan-{}", res.snapshot_id)),
                            "fgo-inventory-scanner",
                            AuditEventType::ScanCompleted,
                            &format!(
                            "盘点完成 [{}:{}] 共 {} 页 / {} 条资产（命中 {}，锁定 {}，未知 {}）",
                            res.container_id,
                            res.asset_category,
                            res.pages_scanned,
                            res.total_items,
                            res.matched_count,
                            res.locked_count,
                            res.unknown_count
                        ),
                            &json!({
                                "device_uri": params.device_uri,
                                "single_page": params.single_page,
                                "max_pages": params.max_pages,
                            }),
                            &json!({
                                "snapshot_id": res.snapshot_id,
                                "pages_scanned": res.pages_scanned,
                                "total_items": res.total_items,
                                "matched_count": res.matched_count,
                                "locked_count": res.locked_count,
                                "unknown_count": res.unknown_count,
                            }),
                            res.overlay_output_path.as_deref(),
                            now_epoch_ms(),
                        );
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "inventory.export" => match serde_json::from_value::<InventoryExportParams>(req.params) {
            Ok(mut params) => {
                if params.output_json_path.is_none() && params.output_csv_path.is_none() {
                    let exports_dir = state.ledger.data_root().join("exports");
                    let ts = now_epoch_ms();
                    params.output_json_path = Some(
                        exports_dir
                            .join(format!("{}_{ts}.json", params.account_profile_id.as_str()))
                            .to_string_lossy()
                            .into_owned(),
                    );
                    params.output_csv_path = Some(
                        exports_dir
                            .join(format!("{}_{ts}.csv", params.account_profile_id.as_str()))
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
                match export_inventory_from_ledger(&params, &state.ledger) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "ledger.gallery" => match serde_json::from_value::<LedgerGalleryParams>(req.params) {
            Ok(params) => {
                let fallback_pack = auto_discover_default_ephpack()
                    .as_deref()
                    .and_then(|p| LoadedFeaturePack::load_cached(p).ok());
                match build_ledger_gallery(&params, &state.ledger, fallback_pack.as_deref()) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "ledger.update_retention" => {
            match serde_json::from_value::<LedgerUpdateRetentionParams>(req.params) {
                Ok(params) => {
                    if let Err(e) = ensure_account_profile(
                        &state.ledger,
                        &params.account_profile_id,
                        &params.game_id,
                        "mumu12://0",
                    ) {
                        return RpcResponse::err(
                            id,
                            error_codes::INTERNAL_ERROR,
                            e.to_string(),
                            None,
                        );
                    }
                    let existing = state
                        .ledger
                        .resolve_retention_policy(
                            &params.account_profile_id,
                            "craft_essence",
                            &params.asset_id,
                        )
                        .ok()
                        .flatten();
                    let action_policy = match params.whitelisted_for_high_star_burn {
                        Some(true) => ActionPolicy::AllowBurnOverflow,
                        Some(false) => ActionPolicy::ProtectAlways,
                        None => existing
                            .as_ref()
                            .map(|p| p.action_policy)
                            .unwrap_or(ActionPolicy::ProtectAlways),
                    };
                    let keep_maxed_copies = params
                        .keep_maxed_n
                        .or_else(|| existing.as_ref().map(|p| p.keep_maxed_copies))
                        .unwrap_or(2);
                    let keep_extra_copies = params
                        .keep_extra_m
                        .or_else(|| existing.as_ref().map(|p| p.keep_extra_copies))
                        .unwrap_or(0);
                    let policy = RetentionPolicy {
                        policy_id: format!(
                            "ov-{}-{}",
                            params.account_profile_id.as_str(),
                            params.asset_id
                        ),
                        account_profile_id: params.account_profile_id.clone(),
                        game_id: params.game_id,
                        scope: PolicyScope::AssetOverride,
                        target_key: params.asset_id,
                        action_policy,
                        keep_maxed_copies,
                        keep_extra_copies,
                        require_confirm: true,
                        updated_at: now_epoch_ms(),
                    };
                    match state.ledger.upsert_retention_policy(&policy) {
                        Ok(()) => {
                            RpcResponse::ok(id, serde_json::to_value(policy).unwrap_or(Value::Null))
                        }
                        Err(e) => {
                            RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None)
                        }
                    }
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "ledger.list_audit_logs" => {
            let params: LedgerAuditLogsParams =
                serde_json::from_value(req.params).unwrap_or_else(|_| LedgerAuditLogsParams {
                    account_profile_id: AccountProfileId::new("acc-main"),
                    limit: 100,
                });
            match state
                .ledger
                .list_audit_logs(&params.account_profile_id, params.limit.clamp(1, 500))
            {
                Ok(logs) => {
                    let root = state.ledger.data_root();
                    let dtos: Vec<AuditLogItemDto> = logs
                        .into_iter()
                        .map(|entry| {
                            let abs_shot = entry.screenshot_relpath.map(|rel| {
                                let p = PathBuf::from(&rel);
                                if p.is_absolute() {
                                    rel
                                } else {
                                    root.join(rel).to_string_lossy().into_owned()
                                }
                            });
                            AuditLogItemDto {
                                audit_id: entry.audit_id,
                                account_profile_id: entry.account_profile_id,
                                session_id: entry.session_id,
                                plugin_id: entry.plugin_id,
                                event_type: entry.event_type.as_str().to_owned(),
                                summary_text: entry.summary_text,
                                screenshot_path: abs_shot,
                                created_at: entry.created_at,
                            }
                        })
                        .collect();
                    RpcResponse::ok(id, serde_json::to_value(dtos).unwrap_or(json!([])))
                }
                Err(e) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None),
            }
        }
        "session.start" => match serde_json::from_value::<SessionStartParams>(req.params) {
            Ok(params) => {
                let start_res = {
                    let mut mgr = state.sessions.lock().await;
                    match mgr.start_session(params.clone()) {
                        Ok(summary) => {
                            let cancel_rx = mgr.subscribe_cancel(&summary.session_id);
                            Ok((summary, cancel_rx))
                        }
                        Err(e) => Err(e),
                    }
                };
                match start_res {
                    Ok((summary, cancel_rx)) => {
                        let val = serde_json::to_value(&summary).unwrap_or(Value::Null);
                        let _ = state.events_tx.send(RpcNotification::new(
                            "event.session_state_changed",
                            val.clone(),
                        ));
                        if let Some(rx) = cancel_rx {
                            tokio::spawn(run_live_session_worker(
                                Arc::clone(state),
                                summary,
                                params,
                                rx,
                            ));
                        }
                        RpcResponse::ok(id, val)
                    }
                    Err(SessionError::DeviceBusy(uri)) => RpcResponse::err(
                        id,
                        error_codes::DEVICE_BUSY,
                        format!("device {uri} is already owned by another active session"),
                        None,
                    ),
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "session.pause" => {
            handle_session_transition(state, id, req.params, |mgr, sid| mgr.pause_session(sid))
                .await
        }
        "session.resume" => {
            handle_session_transition(state, id, req.params, |mgr, sid| mgr.resume_session(sid))
                .await
        }
        "session.stop" => {
            handle_session_transition(state, id, req.params, |mgr, sid| mgr.stop_session(sid)).await
        }
        "session.panic_stop_all" => {
            let params: PanicStopAllParams =
                serde_json::from_value(req.params).unwrap_or(PanicStopAllParams {
                    reason: "manual_panic_stop".into(),
                });
            let harvests = state.harvests.cancel_all();
            let stopped = state.sessions.lock().await.panic_stop_all(&params.reason);
            log_warn(
                "daemon",
                format!(
                    "触发全局急停 ({})，已中止 {} 个并发会话、{} 个收菜任务",
                    params.reason,
                    stopped.len(),
                    harvests
                ),
            );
            for sid in &stopped {
                let _ = state.ledger.revoke_session_tokens(sid);
            }
            let panic_msg = NotificationMessage {
                title: "全局急停已触发".into(),
                body: format!(
                    "原因：{}（已中止 {} 个并发会话）",
                    params.reason,
                    stopped.len()
                ),
                severity: NotifySeverity::PanicStop,
            };
            let panic_data_root = state.ledger.data_root().to_path_buf();
            tokio::spawn(async move {
                let _ = dispatch_notification(&panic_data_root, &panic_msg, false).await;
            });
            let event = PanicStopEvent {
                reason: params.reason.clone(),
                affected_sessions: stopped.clone(),
                audit_screenshot: None,
            };
            let _ = state.events_tx.send(RpcNotification::new(
                "event.panic_stop",
                serde_json::to_value(&event).unwrap_or(Value::Null),
            ));
            let res = PanicStopAllResult {
                stopped_sessions: stopped,
                reason: params.reason,
            };
            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
        }
        "session.list" => {
            let list = state.sessions.lock().await.list_sessions();
            RpcResponse::ok(id, serde_json::to_value(list).unwrap_or(json!([])))
        }
        "preview.subscribe" => match serde_json::from_value::<PreviewSubscribeParams>(req.params) {
            Ok(params) => {
                let mut mgr = state.sessions.lock().await;
                match mgr.preview_subscribe(&params.session_id) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(SessionError::NotFound(s)) => RpcResponse::err(
                        id,
                        error_codes::SESSION_NOT_FOUND,
                        format!("session {s} not found"),
                        None,
                    ),
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "preview.unsubscribe" => match serde_json::from_value::<SessionIdParams>(req.params) {
            Ok(params) => {
                let mut mgr = state.sessions.lock().await;
                match mgr.preview_unsubscribe(&params.session_id) {
                    Ok(remaining) => {
                        RpcResponse::ok(id, json!({ "remaining_subscribers": remaining }))
                    }
                    Err(SessionError::NotFound(s)) => RpcResponse::err(
                        id,
                        error_codes::SESSION_NOT_FOUND,
                        format!("session {s} not found"),
                        None,
                    ),
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "preview.unsubscribe_all" => {
            let detached = state.sessions.lock().await.preview_unsubscribe_all();
            RpcResponse::ok(id, json!({ "detached_sessions": detached }))
        }
        "ledger.list_pending_actions" => {
            let acc_id = req
                .params
                .get("account_profile_id")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            match state.ledger.list_pending_actions(
                &AccountProfileId::new(acc_id),
                Some(PendingActionStatus::PendingUserReview),
            ) {
                Ok(list) => RpcResponse::ok(id, serde_json::to_value(list).unwrap_or(json!([]))),
                Err(e) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None),
            }
        }
        "ledger.approve_action" => {
            let Some(action_id) = req.params.get("action_id").and_then(|v| v.as_str()) else {
                return RpcResponse::err(
                    id,
                    error_codes::INVALID_PARAMS,
                    "missing action_id",
                    None,
                );
            };
            let session_id = req
                .params
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("manual-ui-session");
            match state.ledger.approve_pending_action(
                &ActionId::new(action_id),
                &SessionId::new(session_id),
                OperationKind::Burn,
                now_epoch_ms(),
            ) {
                Ok((action, token)) => {
                    RpcResponse::ok(id, json!({ "action": action, "quota_token": token }))
                }
                Err(e) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None),
            }
        }
        "ledger.reject_action" => {
            let Some(action_id) = req.params.get("action_id").and_then(|v| v.as_str()) else {
                return RpcResponse::err(
                    id,
                    error_codes::INVALID_PARAMS,
                    "missing action_id",
                    None,
                );
            };
            match state
                .ledger
                .reject_pending_action(&ActionId::new(action_id), now_epoch_ms())
            {
                Ok(()) => RpcResponse::ok(id, json!({ "rejected": true })),
                Err(e) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None),
            }
        }
        "plugin.list" => {
            let plugins = state.installed_plugins.lock().await;
            let list: Vec<Value> = plugins
                .values()
                .map(|p| {
                    json!({
                        "manifest": p.manifest,
                        "config_schema": p.config_schema,
                        "is_unsigned_dev": p.is_unsigned_dev,
                        "content_digest_hex": p.content_digest_hex,
                    })
                })
                .collect();
            RpcResponse::ok(id, json!(list))
        }
        "plugin.install" => {
            let Some(epkg_path) = req.params.get("epkg_path").and_then(|v| v.as_str()) else {
                return RpcResponse::err(
                    id,
                    error_codes::INVALID_PARAMS,
                    "missing epkg_path",
                    None,
                );
            };
            let policy = if state.dev_mode {
                PluginTrustPolicy::developer_mode(vec![])
            } else {
                PluginTrustPolicy::strict(vec![])
            };
            match load_epkg_file(std::path::Path::new(epkg_path), &policy) {
                Ok(loaded) => {
                    let pid = loaded.manifest.plugin_id.clone();
                    let unsigned = loaded.is_unsigned_dev;
                    state
                        .installed_plugins
                        .lock()
                        .await
                        .insert(pid.clone(), loaded);
                    RpcResponse::ok(id, json!({ "plugin_id": pid, "is_unsigned_dev": unsigned }))
                }
                Err(e) => RpcResponse::err(id, error_codes::INVALID_PARAMS, e.to_string(), None),
            }
        }
        "cron.upsert" => match serde_json::from_value::<CronSchedule>(req.params) {
            Ok(mut sched) => {
                if let Err(e) = CronSpec::parse(&sched.cron_expr) {
                    return RpcResponse::err(id, error_codes::INVALID_PARAMS, e, None);
                }
                if let Err(e) = ensure_account_profile(
                    &state.ledger,
                    &sched.account_profile_id,
                    "game-fgo-cn",
                    "mumu12://0",
                ) {
                    return RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None);
                }
                if let Ok(spec) = CronSpec::parse(&sched.cron_expr) {
                    if let Ok(next) = spec.next_run_epoch_ms(chrono::Utc::now(), &sched.timezone) {
                        sched.next_run_at = next;
                    }
                }
                match state.ledger.upsert_cron_schedule(&sched) {
                    Ok(()) => {
                        RpcResponse::ok(id, serde_json::to_value(sched).unwrap_or(Value::Null))
                    }
                    Err(e) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None)
                    }
                }
            }
            Err(e) => RpcResponse::err(id, error_codes::INVALID_PARAMS, e.to_string(), None),
        },
        "cron.list" => match state.ledger.list_enabled_cron_schedules() {
            Ok(list) => RpcResponse::ok(id, serde_json::to_value(list).unwrap_or(json!([]))),
            Err(e) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None),
        },
        "cron.list_all" => match state.ledger.list_all_cron_schedules() {
            Ok(list) => RpcResponse::ok(id, serde_json::to_value(list).unwrap_or(json!([]))),
            Err(e) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, e.to_string(), None),
        },
        "assets.sync" => match serde_json::from_value::<AssetsSyncParams>(req.params) {
            Ok(params) => {
                let res = AssetsSyncResult {
                    game_id: params.game_id,
                    mode: params.mode,
                    status: "queued".into(),
                    message:
                        "Dual-channel asset updater ready (CDN + SHA-256 / local builder fallback)"
                            .into(),
                };
                RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "ai.get_config" => {
            let root = state.ledger.data_root();
            let cfg = load_ai_config(root).to_masked_dto(root);
            RpcResponse::ok(id, serde_json::to_value(cfg).unwrap_or(Value::Null))
        }
        "ai.save_config" => match serde_json::from_value::<AiConfigDto>(req.params) {
            Ok(incoming) => match save_ai_config(state.ledger.data_root(), &incoming) {
                Ok(saved) => {
                    RpcResponse::ok(id, serde_json::to_value(saved).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "ai.analyze_screen" => match serde_json::from_value::<AiAnalyzeScreenParams>(req.params) {
            Ok(params) => {
                // Guard against concurrent nemu_connect IPC contention while scanning.
                if params.image_path.is_none() {
                    let device_busy = {
                        let mgr = state.sessions.lock().await;
                        mgr.list_sessions().into_iter().any(|s| {
                            s.device_uri == params.device_uri && s.state == SessionState::Running
                        })
                    };
                    if device_busy {
                        return RpcResponse::err(
                            id,
                            error_codes::DEVICE_BUSY,
                            format!(
                                "device {} is busy with an active scan session",
                                params.device_uri
                            ),
                            None,
                        );
                    }
                }
                match analyze_live_screen_with_ai(&params, state.ledger.data_root()).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "ai.box_advisor" => match serde_json::from_value::<AiBoxAdvisorParams>(req.params) {
            Ok(params) => match advise_box_with_ai(&params, &state.ledger).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    log_error("ai", format!("仓库顾问调用失败: {err}"));
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "logs.recent" => {
            let params = serde_json::from_value::<LogsRecentParams>(req.params).unwrap_or_default();
            let res = state.logs.query_recent(&params);
            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
        }
        "logs.clear" => {
            state.logs.clear_buffer();
            RpcResponse::ok(id, json!({ "cleared": true }))
        }
        "logs.export" => {
            let params = serde_json::from_value::<LogsExportParams>(req.params).unwrap_or_default();
            match state.logs.export_logs(&params) {
                Ok(res) => {
                    log_info(
                        "daemon",
                        format!(
                            "已导出 {} 条运行日志至 {}",
                            res.entry_count, res.output_path
                        ),
                    );
                    RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            }
        }
        "ledger.duplicate_stats" => {
            match serde_json::from_value::<LedgerDuplicateStatsParams>(req.params) {
                Ok(p) => {
                    let pack = auto_discover_default_ephpack()
                        .as_deref()
                        .and_then(|path| LoadedFeaturePack::load_cached(path).ok());
                    match compute_and_export_duplicate_stats(&p, &state.ledger, pack.as_deref()) {
                        Ok(res) => {
                            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                        }
                        Err(err) => {
                            RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                        }
                    }
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "inventory.auto_lock" => {
            match serde_json::from_value::<InventoryAutoLockParams>(req.params) {
                Ok(p) => match run_live_auto_lock(&p, &state.ledger, None, |_, _| {}).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "inventory.lock_audit" => {
            match serde_json::from_value::<InventoryLockAuditParams>(req.params) {
                Ok(p) => match run_live_lock_audit(&p, &state.ledger, None, |_, _| {}).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "script.list" => match list_scripts(state.ledger.data_root()) {
            Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "script.get" => match serde_json::from_value::<ScriptIdParams>(req.params) {
            Ok(p) => match load_script(state.ledger.data_root(), &p.script_id) {
                Ok(script) => {
                    RpcResponse::ok(id, serde_json::to_value(script).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "script.validate" => match serde_json::from_value::<ScriptValidateParams>(req.params) {
            Ok(p) => {
                let res = validate_script_json(&p.script_json);
                RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "script.save" => match serde_json::from_value::<ScriptSaveParams>(req.params) {
            Ok(p) => match save_script_json(state.ledger.data_root(), &p.script_json) {
                Ok(summary) => {
                    RpcResponse::ok(id, serde_json::to_value(summary).unwrap_or(Value::Null))
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "script.delete" => match serde_json::from_value::<ScriptIdParams>(req.params) {
            Ok(p) => match delete_script(state.ledger.data_root(), &p.script_id) {
                Ok(deleted) => RpcResponse::ok(id, json!({ "deleted": deleted })),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "script.run" => match serde_json::from_value::<ScriptRunParams>(req.params) {
            Ok(p) => {
                let lock_key = p
                    .device_uri
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|u| format!("script:{u}"))
                    .unwrap_or_else(|| format!("script:{}", p.account_profile_id.as_str()));
                match state.harvests.start(&lock_key) {
                    Some(guard) => {
                        match run_task_script(&p, &state.ledger, Some(&guard.cancel_rx), |_, _| {})
                            .await
                        {
                            Ok(res) => RpcResponse::ok(
                                id,
                                serde_json::to_value(res).unwrap_or(Value::Null),
                            ),
                            Err(err) => RpcResponse::err(
                                id,
                                error_codes::INTERNAL_ERROR,
                                err.to_string(),
                                None,
                            ),
                        }
                    }
                    None => RpcResponse::err(
                        id,
                        error_codes::DEVICE_BUSY,
                        "当前设备正在执行另一项任务脚本，请等待完成或按 F12 急停",
                        None,
                    ),
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "script.capture_and_extract" => {
            match serde_json::from_value::<core_ipc::ScriptCaptureExtractParams>(req.params) {
                Ok(p) => match capture_and_extract_elements(state.ledger.data_root(), &p).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "script.crop_element" => {
            match serde_json::from_value::<core_ipc::ScriptCropElementParams>(req.params) {
                Ok(p) => match crop_and_save_element(state.ledger.data_root(), &p) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "script.list_elements" => {
            let p = serde_json::from_value::<core_ipc::ScriptListElementsParams>(req.params)
                .unwrap_or_default();
            match list_script_elements(state.ledger.data_root(), &p) {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            }
        }
        "script.delete_element" => {
            match serde_json::from_value::<core_ipc::ScriptDeleteElementParams>(req.params) {
                Ok(p) => match delete_script_element(state.ledger.data_root(), &p) {
                    Ok(deleted) => RpcResponse::ok(id, json!({ "deleted": deleted })),
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "script.export_bundle" => {
            match serde_json::from_value::<core_ipc::ScriptExportBundleParams>(req.params) {
                Ok(p) => match export_script_bundle(state.ledger.data_root(), &p) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "script.import_bundle" => {
            match serde_json::from_value::<core_ipc::ScriptImportBundleParams>(req.params) {
                Ok(p) => match import_script_bundle(state.ledger.data_root(), &p) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "account.list" => match state.ledger.list_account_profiles() {
            Ok(mut list) => {
                if list.is_empty() {
                    let _ = ensure_account_profile(
                        &state.ledger,
                        &AccountProfileId::new("acc-main"),
                        "game-fgo-cn",
                        "mumu12://0",
                    );
                    list = state.ledger.list_account_profiles().unwrap_or_default();
                }
                let dtos: Vec<AccountProfileDto> = list
                    .into_iter()
                    .map(|p| AccountProfileDto {
                        account_profile_id: p.account_profile_id,
                        display_name: p.display_name,
                        game_id: p.game_id,
                        device_driver: p.device_driver,
                        device_uri: p.device_uri,
                        plugin_configs_json: p.plugin_configs_json,
                        created_at: p.created_at,
                        updated_at: p.updated_at,
                    })
                    .collect();
                RpcResponse::ok(id, serde_json::to_value(dtos).unwrap_or(json!([])))
            }
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "account.upsert" => match serde_json::from_value::<AccountUpsertParams>(req.params) {
            Ok(p) => {
                let now = now_epoch_ms();
                let existing = state
                    .ledger
                    .get_account_profile(&p.account_profile_id)
                    .ok()
                    .flatten();
                let profile = AccountProfile {
                    account_profile_id: p.account_profile_id.clone(),
                    display_name: if p.display_name.trim().is_empty() {
                        p.account_profile_id.as_str().to_owned()
                    } else {
                        p.display_name.trim().to_owned()
                    },
                    game_id: p.game_id,
                    device_driver: p.device_driver,
                    device_uri: p.device_uri,
                    plugin_configs_json: p.plugin_configs_json.unwrap_or_else(|| {
                        existing
                            .as_ref()
                            .map(|e| e.plugin_configs_json.clone())
                            .unwrap_or_else(|| json!({}))
                    }),
                    created_at: existing.as_ref().map(|e| e.created_at).unwrap_or(now),
                    updated_at: now,
                };
                match state.ledger.upsert_account_profile(&profile) {
                    Ok(()) => {
                        log_info(
                            "account",
                            format!(
                                "已保存账号档案 `{}` ({} · {})",
                                profile.account_profile_id,
                                profile.display_name,
                                profile.device_uri
                            ),
                        );
                        RpcResponse::ok(id, serde_json::to_value(&profile).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "account.delete" => match serde_json::from_value::<AccountDeleteParams>(req.params) {
            Ok(p) => {
                if p.account_profile_id.as_str() == "acc-main" {
                    return RpcResponse::err(
                        id,
                        error_codes::INVALID_PARAMS,
                        "默认主账号 `acc-main` 不可删除",
                        None,
                    );
                }
                match state.ledger.delete_account_profile(&p.account_profile_id) {
                    Ok(deleted) => {
                        log_info(
                            "account",
                            format!(
                                "已删除账号档案 `{}` (deleted={deleted})",
                                p.account_profile_id
                            ),
                        );
                        RpcResponse::ok(id, json!({ "deleted": deleted }))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "notify.get_config" => {
            let cfg = load_notify_config(state.ledger.data_root());
            let dto = NotifyConfigDto {
                enable_toast: cfg.enable_toast,
                enable_webhook: cfg.enable_webhook,
                webhook_provider: cfg.webhook_provider,
                webhook_url: cfg.webhook_url,
                telegram_bot_token: cfg.telegram_bot_token,
                telegram_chat_id: cfg.telegram_chat_id,
                notify_on_panic_stop: cfg.notify_on_panic_stop,
                notify_on_high_tier_pending: cfg.notify_on_high_tier_pending,
                notify_on_cron_completed: cfg.notify_on_cron_completed,
                config_path: Some(
                    notify_config_path(state.ledger.data_root())
                        .to_string_lossy()
                        .into_owned(),
                ),
            };
            RpcResponse::ok(id, serde_json::to_value(dto).unwrap_or(Value::Null))
        }
        "notify.save_config" => match serde_json::from_value::<NotifyConfigDto>(req.params) {
            Ok(dto) => {
                let cfg = NotifyConfig {
                    enable_toast: dto.enable_toast,
                    enable_webhook: dto.enable_webhook,
                    webhook_provider: dto.webhook_provider,
                    webhook_url: dto.webhook_url,
                    telegram_bot_token: dto.telegram_bot_token,
                    telegram_chat_id: dto.telegram_chat_id,
                    notify_on_panic_stop: dto.notify_on_panic_stop,
                    notify_on_high_tier_pending: dto.notify_on_high_tier_pending,
                    notify_on_cron_completed: dto.notify_on_cron_completed,
                };
                match save_notify_config(state.ledger.data_root(), &cfg) {
                    Ok(path) => {
                        log_info(
                            "notify",
                            format!(
                                "已保存通知配置 (toast={} webhook={} provider={}) -> {}",
                                cfg.enable_toast,
                                cfg.enable_webhook,
                                cfg.webhook_provider,
                                path.display()
                            ),
                        );
                        RpcResponse::ok(
                            id,
                            json!({
                                "saved": true,
                                "config_path": path.to_string_lossy().into_owned(),
                            }),
                        )
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                }
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "notify.test" => {
            let p = serde_json::from_value::<NotifyTestParams>(req.params).unwrap_or_default();
            let msg = NotificationMessage {
                title: p
                    .title
                    .unwrap_or_else(|| "Ephemeris 通知通道测试".to_owned()),
                body: p
                    .body
                    .unwrap_or_else(|| "桌面 Toast 与 Webhook 告警通道连接正常。".to_owned()),
                severity: NotifySeverity::Info,
            };
            let (toast_sent, webhook_status) =
                dispatch_notification(state.ledger.data_root(), &msg, true).await;
            let res = NotifyTestResult {
                toast_sent,
                webhook_status,
            };
            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
        }
        "plugin.get_config" => match serde_json::from_value::<PluginGetConfigParams>(req.params) {
            Ok(p) => {
                let cfg = state
                    .ledger
                    .get_account_profile(&p.account_profile_id)
                    .ok()
                    .flatten()
                    .and_then(|prof| prof.plugin_configs_json.get(&p.plugin_id).cloned())
                    .unwrap_or_else(|| json!({}));
                RpcResponse::ok(
                    id,
                    json!({
                        "account_profile_id": p.account_profile_id,
                        "plugin_id": p.plugin_id,
                        "config_json": cfg,
                    }),
                )
            }
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "plugin.save_config" => {
            match serde_json::from_value::<PluginSaveConfigParams>(req.params) {
                Ok(p) => {
                    if let Err(err) = ensure_account_profile(
                        &state.ledger,
                        &p.account_profile_id,
                        "game-fgo-cn",
                        "mumu12://0",
                    ) {
                        return RpcResponse::err(
                            id,
                            error_codes::INTERNAL_ERROR,
                            err.to_string(),
                            None,
                        );
                    }
                    let mut profile = match state.ledger.get_account_profile(&p.account_profile_id)
                    {
                        Ok(Some(prof)) => prof,
                        Ok(None) => {
                            return RpcResponse::err(
                                id,
                                error_codes::INTERNAL_ERROR,
                                "account profile not found after ensure",
                                None,
                            )
                        }
                        Err(err) => {
                            return RpcResponse::err(
                                id,
                                error_codes::INTERNAL_ERROR,
                                err.to_string(),
                                None,
                            )
                        }
                    };
                    if !profile.plugin_configs_json.is_object() {
                        profile.plugin_configs_json = json!({});
                    }
                    if let Some(obj) = profile.plugin_configs_json.as_object_mut() {
                        obj.insert(p.plugin_id.clone(), p.config_json.clone());
                    }
                    profile.updated_at = now_epoch_ms();
                    match state.ledger.upsert_account_profile(&profile) {
                        Ok(()) => {
                            log_info(
                                "plugin",
                                format!(
                                    "已保存账号 `{}` 插件 `{}` 配置",
                                    p.account_profile_id, p.plugin_id
                                ),
                            );
                            RpcResponse::ok(id, json!({ "saved": true, "plugin_id": p.plugin_id }))
                        }
                        Err(err) => {
                            RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                        }
                    }
                }
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "cron.delete" => match serde_json::from_value::<CronScheduleIdParams>(req.params) {
            Ok(p) => match state.ledger.delete_cron_schedule(&p.schedule_id) {
                Ok(deleted) => RpcResponse::ok(id, json!({ "deleted": deleted })),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "cron.trigger_now" => match serde_json::from_value::<CronScheduleIdParams>(req.params) {
            Ok(p) => match state.ledger.get_cron_schedule(&p.schedule_id) {
                Ok(Some(sched)) => {
                    let status =
                        execute_cron_schedule(state, &sched, p.device_uri.as_deref()).await;
                    RpcResponse::ok(
                        id,
                        json!({
                            "schedule_id": sched.schedule_id,
                            "status": status,
                        }),
                    )
                }
                Ok(None) => RpcResponse::err(
                    id,
                    error_codes::INVALID_PARAMS,
                    format!("cron schedule `{}` not found", p.schedule_id),
                    None,
                ),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "fgo.plan_maintenance" => {
            match serde_json::from_value::<FgoPlanMaintenanceParams>(req.params) {
                Ok(p) => match run_fgo_maintenance_planner(&p, &state.ledger).await {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "mm.inspect" => match serde_json::from_value::<MmInspectParams>(req.params) {
            Ok(p)
                if p.device_uri
                    .as_deref()
                    .is_some_and(|uri| state.harvests.is_running(uri)) =>
            {
                RpcResponse::err(
                    id,
                    error_codes::DEVICE_BUSY,
                    "a harvest is running on this device; its frames arrive as event.harvest_frame",
                    None,
                )
            }
            Ok(p) => match inspect_mm_device_or_image(&p, state.ledger.data_root()).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "mm.get_anchors" => match get_mm_anchor_profile_dto(state.ledger.data_root()) {
            Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "mm.save_anchors" => {
            match serde_json::from_value::<MmAnchorProfileSaveParams>(req.params) {
                Ok(p) => match save_mm_anchor_profile_dto(state.ledger.data_root(), &p) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "mm.set_anchor" => match serde_json::from_value::<MmAnchorSetParams>(req.params) {
            Ok(p) => match set_single_mm_anchor(state.ledger.data_root(), &p) {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "mm.reset_anchors" => match reset_mm_anchor_profile(state.ledger.data_root()) {
            Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "mm.daily_harvest" => match serde_json::from_value::<MmDailyHarvestParams>(req.params) {
            Ok(p) => match state.harvests.start(&p.device_uri) {
                Some(guard) => {
                    let (sink, mirror) = spawn_mirror(
                        p.device_uri.clone(),
                        state.ledger.data_root().to_path_buf(),
                        state.events_tx.clone(),
                    );
                    let outcome = run_live_mm_daily_harvest_mirrored(
                        &p,
                        &state.ledger,
                        Some(&guard.cancel_rx),
                        &sink,
                    )
                    .await;
                    // Let the last frame go out before the result does.
                    drop(sink);
                    let _ = mirror.await;
                    match outcome {
                        Ok(res) => {
                            RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                        }
                        Err(err) => {
                            RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                        }
                    }
                }
                None => RpcResponse::err(
                    id,
                    error_codes::DEVICE_BUSY,
                    format!("device {} already has a harvest running", p.device_uri),
                    None,
                ),
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "pcr.inspect" => match serde_json::from_value::<PcrInspectParams>(req.params) {
            Ok(p) => match inspect_pcr_device_or_image(&p, state.ledger.data_root()).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "pcr.get_anchors" => match get_pcr_anchor_profile_dto(state.ledger.data_root()) {
            Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "pcr.save_anchors" => {
            match serde_json::from_value::<PcrAnchorProfileSaveParams>(req.params) {
                Ok(p) => match save_pcr_anchor_profile_dto(state.ledger.data_root(), &p) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "pcr.set_anchor" => match serde_json::from_value::<PcrAnchorSetParams>(req.params) {
            Ok(p) => match set_single_pcr_anchor(state.ledger.data_root(), &p) {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "pcr.reset_anchors" => match reset_pcr_anchor_profile(state.ledger.data_root()) {
            Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
            Err(err) => RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None),
        },
        "pcr.daily_harvest" => match serde_json::from_value::<PcrDailyHarvestParams>(req.params) {
            Ok(p) => match state.harvests.start(&p.device_uri) {
                Some(guard) => match run_live_pcr_daily_harvest(
                    &p,
                    &state.ledger,
                    Some(&guard.cancel_rx),
                    |_, _| {},
                )
                .await
                {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                None => RpcResponse::err(
                    id,
                    error_codes::DEVICE_BUSY,
                    format!("device {} already has a harvest running", p.device_uri),
                    None,
                ),
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "toolkit.list_presets" => {
            let presets = list_toolkit_presets();
            RpcResponse::ok(id, serde_json::to_value(presets).unwrap_or(Value::Null))
        }
        "toolkit.env_status" => match serde_json::from_value::<ToolkitDeviceParams>(req.params) {
            Ok(p) => match inspect_device_env(&p).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "toolkit.install_package" => {
            match serde_json::from_value::<ToolkitInstallPackageParams>(req.params) {
                Ok(p) => match install_package_with_progress(
                    &p,
                    state.ledger.data_root(),
                    Some(&state.events_tx),
                    None,
                    None,
                )
                .await
                {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "toolkit.install_preset" => {
            match serde_json::from_value::<ToolkitInstallPresetParams>(req.params) {
                Ok(p) => match install_preset_with_progress(
                    &p,
                    state.ledger.data_root(),
                    Some(&state.events_tx),
                )
                .await
                {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "toolkit.set_proxy" => match serde_json::from_value::<ToolkitProxyParams>(req.params) {
            Ok(p) => match set_device_proxy(&p).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "toolkit.test_proxy" => match serde_json::from_value::<ToolkitDeviceParams>(req.params) {
            Ok(p) => match test_device_proxy(&p).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "toolkit.run_action" => match serde_json::from_value::<ToolkitActionParams>(req.params) {
            Ok(p) => match run_device_action(&p).await {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "toolkit.setup_vpn_app_proxy" => {
            match serde_json::from_value::<ToolkitVpnAppProxyParams>(req.params) {
                Ok(p) => match setup_vpn_app_proxy_with_progress(
                    &p,
                    state.ledger.data_root(),
                    Some(&state.events_tx),
                )
                .await
                {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "toolkit.root_tproxy" => {
            match serde_json::from_value::<ToolkitRootTproxyParams>(req.params) {
                Ok(p) => match manage_root_tproxy_with_progress(
                    &p,
                    state.ledger.data_root(),
                    Some(&state.events_tx),
                )
                .await
                {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "fgo.plan_present_box" => {
            match serde_json::from_value::<FgoPresentBoxPlanParams>(req.params) {
                Ok(p) => match run_fgo_present_box_planner(&p, &state.ledger) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "fgo.plan_fp_gacha" => match serde_json::from_value::<FgoFpGachaPlanParams>(req.params) {
            Ok(p) => match run_fgo_fp_gacha_planner(&p, &state.ledger) {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "fgo.plan_lottery" => match serde_json::from_value::<FgoLotteryPlanParams>(req.params) {
            Ok(p) => match run_fgo_lottery_planner(&p, &state.ledger) {
                Ok(res) => RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null)),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            },
            Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
        },
        "fgo.plan_battle_loop" => {
            match serde_json::from_value::<FgoBattleLoopPlanParams>(req.params) {
                Ok(p) => match run_fgo_battle_loop_planner(&p, &state.ledger) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "config.export_bundle" => {
            match serde_json::from_value::<ConfigExportBundleParams>(req.params) {
                Ok(p) => match export_config_bundle(&p, &state.ledger) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        "config.import_bundle" => {
            match serde_json::from_value::<ConfigImportBundleParams>(req.params) {
                Ok(p) => match import_config_bundle(&p, &state.ledger) {
                    Ok(res) => {
                        RpcResponse::ok(id, serde_json::to_value(res).unwrap_or(Value::Null))
                    }
                    Err(err) => {
                        RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                    }
                },
                Err(err) => {
                    RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None)
                }
            }
        }
        other => RpcResponse::err(
            id,
            error_codes::METHOD_NOT_FOUND,
            format!("unknown RPC method: {other}"),
            None,
        ),
    }
}

/// Periodic background Cron scheduler tick (`FEAT-CORE-04`).
async fn run_due_cron_schedules(state: &Arc<SharedState>) {
    let now_ms = now_epoch_ms();
    let schedules = match state.ledger.list_enabled_cron_schedules() {
        Ok(list) => list,
        Err(err) => {
            tracing::warn!(error = %err, "cron tick failed to list schedules");
            return;
        }
    };
    for sched in schedules {
        let is_due = match sched.next_run_at {
            Some(next_ts) => next_ts <= now_ms,
            None => true,
        };
        if !is_due {
            continue;
        }
        let _ = execute_cron_schedule(state, &sched, None).await;
    }
}

/// Executes one Cron schedule pipeline (`script:<id>`, `fgo-maintenance-planner`, or
/// `fgo-inventory-scanner`), records its status, computes its next fire timestamp, and notifies.
async fn execute_cron_schedule(
    state: &Arc<SharedState>,
    sched: &CronSchedule,
    device_override: Option<&str>,
) -> String {
    let now_ms = now_epoch_ms();
    let profile = state
        .ledger
        .get_account_profile(&sched.account_profile_id)
        .ok()
        .flatten();
    let resolved_device = if let Some(uri) = device_override {
        Some(uri.to_owned())
    } else if let Some(uri) = profile
        .as_ref()
        .map(|p| p.device_uri.clone())
        .filter(|u| !u.trim().is_empty())
    {
        Some(uri)
    } else {
        state
            .enumerator
            .discover_all()
            .await
            .into_iter()
            .find(|d| d.is_running)
            .map(|d| d.device_uri)
    };

    log_info(
        "cron",
        format!(
            "触发定时计划 `{}` [account={} · expr={} · pipeline={:?}]",
            sched.schedule_id, sched.account_profile_id, sched.cron_expr, sched.plugin_pipeline
        ),
    );

    let mut stage_notes: Vec<String> = Vec::new();
    let mut had_error = false;

    for step_name in &sched.plugin_pipeline {
        if let Some(script_id) = step_name.strip_prefix("script:") {
            match run_task_script(
                &ScriptRunParams {
                    script_id: Some(script_id.to_owned()),
                    script_json: None,
                    account_profile_id: sched.account_profile_id.clone(),
                    device_uri: resolved_device.clone(),
                    dry_run: false,
                },
                &state.ledger,
                None,
                |_, _| {},
            )
            .await
            {
                Ok(res) if res.succeeded => {
                    stage_notes.push(format!("script:{script_id}=ok({}步)", res.steps.len()));
                }
                Ok(_) => {
                    had_error = true;
                    stage_notes.push(format!("script:{script_id}=aborted"));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("script:{script_id}=err({err})"));
                }
            }
        } else if step_name == "mm-daily-routine" {
            let Some(ref dev_uri) = resolved_device else {
                had_error = true;
                stage_notes.push("mm_harvest=skipped(no_online_device)".to_owned());
                continue;
            };
            let mm_saved = profile
                .as_ref()
                .and_then(|p| p.plugin_configs_json.get("mm-daily-routine"));
            let mm_params = MmDailyHarvestParams {
                account_profile_id: sched.account_profile_id.clone(),
                device_uri: dev_uri.clone(),
                tasks: mm_saved
                    .and_then(|v| v.get("tasks"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                dry_run: mm_saved
                    .and_then(|v| v.get("dry_run"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                only_when_red_dot_present: mm_saved
                    .and_then(|v| v.get("only_when_red_dot_present"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                allow_uncalibrated_live: false,
                max_fast_battle_runs: mm_saved
                    .and_then(|v| v.get("max_fast_battle_runs"))
                    .and_then(|v| v.as_u64())
                    .map(|n| (n as u32).clamp(1, 1))
                    .unwrap_or(1),
                max_tower_sweeps: mm_saved
                    .and_then(|v| v.get("max_tower_sweeps"))
                    .and_then(|v| v.as_u64())
                    .map(|n| (n as u32).clamp(1, 3))
                    .unwrap_or(3),
                max_arena_battles: mm_saved
                    .and_then(|v| v.get("max_arena_battles"))
                    .and_then(|v| v.as_u64())
                    .map(|n| (n as u32).clamp(1, 5))
                    .unwrap_or(5),
                step_delay_ms: mm_saved
                    .and_then(|v| v.get("step_delay_ms"))
                    .and_then(|v| v.as_u64())
                    .map(|n| n.clamp(450, 5_000))
                    .unwrap_or(950),
            };
            let Some(guard) = state.harvests.start(&mm_params.device_uri) else {
                had_error = true;
                stage_notes.push("mm_harvest=skipped(device_busy)".to_owned());
                continue;
            };
            match run_live_mm_daily_harvest(
                &mm_params,
                &state.ledger,
                Some(&guard.cancel_rx),
                |_, _| {},
            )
            .await
            {
                Ok(res) => {
                    stage_notes.push(format!(
                        "mm_harvest=ok(stages={}/{},taps={}/{})",
                        res.completed_stages,
                        res.total_stages,
                        res.total_executed_taps,
                        res.total_planned_taps
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("mm_harvest=err({err})"));
                }
            }
        } else if step_name == "pcr-daily-routine" {
            let Some(ref dev_uri) = resolved_device else {
                had_error = true;
                stage_notes.push("pcr_harvest=skipped(no_online_device)".to_owned());
                continue;
            };
            let pcr_saved = profile
                .as_ref()
                .and_then(|p| p.plugin_configs_json.get("pcr-daily-routine"));
            let pcr_params = PcrDailyHarvestParams {
                account_profile_id: sched.account_profile_id.clone(),
                device_uri: dev_uri.clone(),
                tasks: pcr_saved
                    .and_then(|v| v.get("tasks"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                dry_run: pcr_saved
                    .and_then(|v| v.get("dry_run"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                only_when_red_dot_present: pcr_saved
                    .and_then(|v| v.get("only_when_red_dot_present"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                allow_uncalibrated_live: false,
                step_delay_ms: pcr_saved
                    .and_then(|v| v.get("step_delay_ms"))
                    .and_then(|v| v.as_u64())
                    .map(|n| n.clamp(450, 5_000))
                    .unwrap_or(950),
            };
            let Some(guard) = state.harvests.start(&pcr_params.device_uri) else {
                had_error = true;
                stage_notes.push("pcr_harvest=skipped(device_busy)".to_owned());
                continue;
            };
            match run_live_pcr_daily_harvest(
                &pcr_params,
                &state.ledger,
                Some(&guard.cancel_rx),
                |_, _| {},
            )
            .await
            {
                Ok(res) => {
                    stage_notes.push(format!(
                        "pcr_harvest=ok(stages={}/{},taps={}/{})",
                        res.completed_stages,
                        res.total_stages,
                        res.total_executed_taps,
                        res.total_planned_taps
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("pcr_harvest=err({err})"));
                }
            }
        } else if step_name == "fgo-present-box" {
            match run_fgo_present_box_planner(
                &FgoPresentBoxPlanParams {
                    account_profile_id: sched.account_profile_id.clone(),
                    game_id: profile
                        .as_ref()
                        .map(|p| p.game_id.clone())
                        .unwrap_or_else(|| "game-fgo-cn".to_owned()),
                    config_override: None,
                    sample_entries: vec![],
                    dry_run: true,
                },
                &state.ledger,
            ) {
                Ok(res) => {
                    stage_notes.push(format!(
                        "present_box=ok(claim={},skip={})",
                        res.planned_claim_count, res.skipped_count
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("present_box=err({err})"));
                }
            }
        } else if step_name == "fgo-fp-gacha" {
            match run_fgo_fp_gacha_planner(
                &FgoFpGachaPlanParams {
                    account_profile_id: sched.account_profile_id.clone(),
                    game_id: profile
                        .as_ref()
                        .map(|p| p.game_id.clone())
                        .unwrap_or_else(|| "game-fgo-cn".to_owned()),
                    current_fp: None,
                    daily_free_roll_available: None,
                    config_override: None,
                    dry_run: true,
                },
                &state.ledger,
            ) {
                Ok(res) => {
                    stage_notes.push(format!(
                        "fp_gacha=ok(rolls={},cleanups={})",
                        res.planned_ten_rolls, res.planned_cleanup_cycles
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("fp_gacha=err({err})"));
                }
            }
        } else if step_name == "fgo-lottery-farmer" {
            match run_fgo_lottery_planner(
                &FgoLotteryPlanParams {
                    account_profile_id: sched.account_profile_id.clone(),
                    game_id: profile
                        .as_ref()
                        .map(|p| p.game_id.clone())
                        .unwrap_or_else(|| "game-fgo-cn".to_owned()),
                    available_currency: None,
                    current_present_box_entries: None,
                    config_override: None,
                    dry_run: true,
                },
                &state.ledger,
            ) {
                Ok(res) => {
                    stage_notes.push(format!(
                        "lottery=ok(boxes={},handoffs={})",
                        res.planned_boxes, res.present_box_handoffs
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("lottery=err({err})"));
                }
            }
        } else if step_name == "fgo-maintenance-planner" {
            match run_fgo_maintenance_planner(
                &FgoPlanMaintenanceParams {
                    account_profile_id: sched.account_profile_id.clone(),
                    game_id: profile
                        .as_ref()
                        .map(|p| p.game_id.clone())
                        .unwrap_or_else(|| "game-fgo-cn".to_owned()),
                    include_enhancer: true,
                    include_seller: true,
                    enqueue_high_tier: true,
                },
                &state.ledger,
            )
            .await
            {
                Ok(res) => {
                    stage_notes.push(format!(
                        "planner=ok(low={},high_new={})",
                        res.low_tier_steps.len(),
                        res.newly_enqueued_high_tier_count
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("planner=err({err})"));
                }
            }
        } else if step_name == "fgo-inventory-scanner" {
            let Some(ref dev_uri) = resolved_device else {
                had_error = true;
                stage_notes.push("scanner=skipped(no_online_device)".to_owned());
                continue;
            };
            let scan_params = InventoryScanParams {
                account_profile_id: sched.account_profile_id.clone(),
                game_id: profile
                    .as_ref()
                    .map(|p| p.game_id.clone())
                    .unwrap_or_else(|| "game-fgo-cn".to_owned()),
                device_uri: dev_uri.clone(),
                container_id: "inventory".to_owned(),
                asset_category: "servant".to_owned(),
                max_pages: 0,
                single_page: false,
                skip_materials: true,
                auto_navigate: true,
                apply_in_game_filter: true,
                auto_detect_capacity: true,
                fallback_capacity_limit: 1000,
                overflow_allowance: 100,
                safety_margin_pages: 20,
                pack_path: None,
                output_json_path: None,
                output_csv_path: None,
                overlay_output_path: None,
            };
            match scan_live_inventory(&scan_params, &state.ledger, None, |_, _| {}, |_| {}).await {
                Ok(res) => {
                    stage_notes.push(format!(
                        "scanner=ok(pages={},items={})",
                        res.pages_scanned, res.total_items
                    ));
                }
                Err(err) => {
                    had_error = true;
                    stage_notes.push(format!("scanner=err({err})"));
                }
            }
        } else {
            stage_notes.push(format!("{step_name}=noop"));
        }
    }

    let summary = format!(
        "{}: {}",
        if had_error { "PARTIAL_ERROR" } else { "OK" },
        stage_notes.join("; ")
    );
    let next_run = CronSpec::parse(&sched.cron_expr).ok().and_then(|spec| {
        spec.next_run_epoch_ms(chrono::Utc::now(), &sched.timezone)
            .ok()
            .flatten()
    });
    let _ = state
        .ledger
        .update_cron_run_status(&sched.schedule_id, now_ms, &summary, next_run);

    let msg = NotificationMessage {
        title: format!("定时巡检结束：{}", sched.schedule_id),
        body: summary.clone(),
        severity: NotifySeverity::Info,
    };
    let _ = dispatch_notification(state.ledger.data_root(), &msg, false).await;
    summary
}

async fn handle_session_transition<F>(
    state: &SharedState,
    id: Value,
    params: Value,
    op: F,
) -> RpcResponse
where
    F: FnOnce(
        &mut SessionManager,
        &ephemeris_plugin_sdk::SessionId,
    ) -> Result<core_ipc::SessionSummary, SessionError>,
{
    match serde_json::from_value::<SessionIdParams>(params) {
        Ok(p) => {
            let mut mgr = state.sessions.lock().await;
            match op(&mut mgr, &p.session_id) {
                Ok(summary) => {
                    let val = serde_json::to_value(&summary).unwrap_or(Value::Null);
                    let _ = state.events_tx.send(RpcNotification::new(
                        "event.session_state_changed",
                        val.clone(),
                    ));
                    RpcResponse::ok(id, val)
                }
                Err(SessionError::NotFound(s)) => RpcResponse::err(
                    id,
                    error_codes::SESSION_NOT_FOUND,
                    format!("session {s} not found"),
                    None,
                ),
                Err(err) => {
                    RpcResponse::err(id, error_codes::INTERNAL_ERROR, err.to_string(), None)
                }
            }
        }
        Err(err) => RpcResponse::err(id, error_codes::INVALID_PARAMS, err.to_string(), None),
    }
}

/// Live background worker spawned on `session.start`:
/// opens the target hardware driver, captures a real frame, runs `core-vision` grid segmentation
/// & Fail-Closed `.ephpack` matching, saves a Dry-Run audit overlay PNG, and records a ledger audit entry.
async fn run_live_session_worker(
    state: Arc<SharedState>,
    summary: SessionSummary,
    params: SessionStartParams,
    cancel_rx: watch::Receiver<bool>,
) {
    let sid = summary.session_id.clone();
    let plugin_id = params
        .task_chain
        .first()
        .map(|t| t.plugin_id.clone())
        .unwrap_or_else(|| "fgo-inventory-scanner".to_owned());
    let is_dry_run = params.task_chain.first().map(|t| t.dry_run).unwrap_or(true);

    let update_and_emit = |state: &Arc<SharedState>, sid: &SessionId, step: String, pct: u8| {
        let state = Arc::clone(state);
        let sid = sid.clone();
        async move {
            let updated = state.sessions.lock().await.update_progress(&sid, step, pct);
            if let Some(s) = updated {
                let _ = state.events_tx.send(RpcNotification::new(
                    "event.session_state_changed",
                    serde_json::to_value(&s).unwrap_or(Value::Null),
                ));
            }
        }
    };

    if params.task_chain.is_empty() {
        // Attached idle/manual session without an automatic task chain stays running until stopped.
        return;
    }

    if *cancel_rx.borrow() {
        return;
    }
    update_and_emit(&state, &sid, format!("attaching:{}", params.device_uri), 15).await;

    let cfg_override = params
        .task_chain
        .first()
        .map(|t| t.config_override.clone())
        .unwrap_or(Value::Null);
    let container_id = cfg_override
        .get("container_id")
        .and_then(|v| v.as_str())
        .unwrap_or("inventory")
        .to_owned();
    let asset_category = cfg_override
        .get("asset_category")
        .and_then(|v| v.as_str())
        .unwrap_or("servant")
        .to_owned();
    let max_pages = cfg_override
        .get("max_pages")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u32;
    let scroll_enabled = cfg_override
        .get("scroll")
        .and_then(|v| v.as_bool())
        .unwrap_or(!is_dry_run);

    let skip_materials = cfg_override
        .get("skip_materials")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let auto_detect_capacity = cfg_override
        .get("auto_detect_capacity")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let fallback_capacity_limit = cfg_override
        .get("fallback_capacity_limit")
        .and_then(|v| v.as_u64())
        .unwrap_or(1000) as u32;
    let overflow_allowance = cfg_override
        .get("overflow_allowance")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as u32;
    let safety_margin_pages = cfg_override
        .get("safety_margin_pages")
        .and_then(|v| v.as_u64())
        .unwrap_or(20) as u32;
    let auto_navigate = cfg_override
        .get("auto_navigate")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let apply_in_game_filter = cfg_override
        .get("apply_in_game_filter")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    // Expand `"all"` container/category into ordered multi-stage scan targets so a single click
    // automatically switches tabs (`从者 -> 概念礼装 -> 指令纹章`) and/or containers (`现行所持 -> 灵基保管室`).
    let target_containers: Vec<String> = if container_id == "all" {
        vec!["inventory".to_owned(), "second_archive".to_owned()]
    } else {
        vec![container_id.clone()]
    };
    let mut scan_targets: Vec<(String, String)> = Vec::new();
    for c in &target_containers {
        if asset_category == "all" {
            scan_targets.push((c.clone(), "servant".to_owned()));
            scan_targets.push((c.clone(), "craft_essence".to_owned()));
            if c == "inventory" {
                scan_targets.push((c.clone(), "command_code".to_owned()));
            }
        } else if !(c == "second_archive" && asset_category == "command_code") {
            scan_targets.push((c.clone(), asset_category.clone()));
        }
    }
    if scan_targets.is_empty() {
        scan_targets.push(("inventory".to_owned(), "servant".to_owned()));
    }
    let total_stages = scan_targets.len();
    let batch_auto_nav = auto_navigate || total_stages > 1;
    if total_stages > 1 {
        log_info(
            "scan",
            format!(
                "启动多页签/双仓批量盘点：共 {total_stages} 个阶段 -> {:?}",
                scan_targets
            ),
        );
    }

    let mut total_pages_all = 0u32;
    let mut total_items_all = 0usize;
    let mut total_matched_all = 0usize;
    let mut total_unknown_all = 0usize;
    let mut total_locked_all = 0usize;
    let mut last_report: Option<core_ipc::InventoryScanResult> = None;
    let mut last_audit_rel = String::new();
    let mut stage_error: Option<anyhow::Error> = None;

    for (stage_idx, (stage_container, stage_category)) in scan_targets.iter().enumerate() {
        if *cancel_rx.borrow() {
            return;
        }
        let stage_label = format!(
            "[{}/{} {}·{}]",
            stage_idx + 1,
            total_stages,
            if stage_container == "second_archive" {
                "保管室"
            } else {
                "所持"
            },
            match stage_category.as_str() {
                "craft_essence" => "礼装",
                "command_code" => "纹章",
                _ => "从者",
            }
        );

        let audit_rel = format!(
            "audit_snapshots/{}/{}_{}_{}_live_scan.png",
            params.account_profile_id.as_str(),
            now_epoch_ms(),
            stage_container,
            stage_category
        );
        let audit_abs = state.ledger.data_root().join(&audit_rel);

        let scan_params = InventoryScanParams {
            account_profile_id: params.account_profile_id.clone(),
            game_id: params.game_id.clone(),
            device_uri: params.device_uri.clone(),
            container_id: stage_container.clone(),
            asset_category: stage_category.clone(),
            max_pages,
            single_page: !scroll_enabled,
            skip_materials,
            auto_navigate: batch_auto_nav,
            apply_in_game_filter: apply_in_game_filter && stage_category == "servant",
            auto_detect_capacity,
            fallback_capacity_limit,
            overflow_allowance,
            safety_margin_pages,
            pack_path: None,
            output_json_path: None,
            output_csv_path: None,
            overlay_output_path: Some(audit_abs.to_string_lossy().into_owned()),
        };

        let state_for_cb = Arc::clone(&state);
        let sid_for_cb = sid.clone();
        let events_for_preview = state.events_tx.clone();
        let stage_prefix = if total_stages > 1 {
            format!("{stage_label} ")
        } else {
            String::new()
        };
        let stage_base_pct = ((stage_idx * 95) / total_stages.max(1)) as u8;
        let stage_span_pct = (95 / total_stages.max(1)).max(1) as u8;

        let res = tokio::select! {
            r = scan_live_inventory(
                &scan_params,
                &state.ledger,
                Some(cancel_rx.clone()),
                move |step, pct| {
                    let st = Arc::clone(&state_for_cb);
                    let sid_c = sid_for_cb.clone();
                    let mapped_pct = if total_stages > 1 {
                        stage_base_pct.saturating_add(((pct as u16 * stage_span_pct as u16) / 100) as u8).min(98)
                    } else {
                        pct
                    };
                    let prefixed_step = format!("{stage_prefix}{step}");
                    tokio::spawn(async move {
                        let updated = st.sessions.lock().await.update_progress(&sid_c, prefixed_step, mapped_pct);
                        if let Some(s) = updated {
                            let _ = st.events_tx.send(RpcNotification::new(
                                "event.session_state_changed",
                                serde_json::to_value(&s).unwrap_or(Value::Null),
                            ));
                        }
                    });
                },
                move |preview| {
                    let _ = events_for_preview.send(RpcNotification::new(
                        "event.preview_updated",
                        serde_json::to_value(&preview).unwrap_or(Value::Null),
                    ));
                },
            ) => Some(r),
            _ = async {
                let mut rx = cancel_rx.clone();
                let _ = rx.changed().await;
            } => None,
        };

        if *cancel_rx.borrow() {
            return;
        }

        match res {
            Some(Ok(report)) => {
                total_pages_all = total_pages_all.saturating_add(report.pages_scanned);
                total_items_all = total_items_all.saturating_add(report.total_items);
                total_matched_all = total_matched_all.saturating_add(report.matched_count);
                total_unknown_all = total_unknown_all.saturating_add(report.unknown_count);
                total_locked_all = total_locked_all.saturating_add(report.locked_count);
                last_audit_rel = audit_rel;
                last_report = Some(report);
            }
            Some(Err(err)) => {
                stage_error = Some(err);
                break;
            }
            None => return,
        }
    }

    if *cancel_rx.borrow() {
        return;
    }

    if let Some(err) = stage_error {
        tracing::warn!(session_id = %sid, error = %err, "live device worker failed");
        log_error("scan", format!("盘点会话失败 ({sid}): {err}"));
        let failed = state
            .sessions
            .lock()
            .await
            .fail_session(&sid, format!("error:{err}"));
        if let Some(s) = failed {
            let _ = state.events_tx.send(RpcNotification::new(
                "event.session_state_changed",
                serde_json::to_value(&s).unwrap_or(Value::Null),
            ));
        }
    } else if let Some(report) = last_report {
        let mode = if scroll_enabled {
            "scroll"
        } else {
            "single_page"
        };
        let step = if total_stages > 1 {
            format!(
                "scanned:{mode} [{} stages={total_stages} pages={total_pages_all} items={total_items_all} matched={total_matched_all} locked={total_locked_all}]",
                report.transport
            )
        } else {
            let cap_info = match (report.header_current_count, report.header_capacity_limit) {
                (Some(cur), Some(cap)) => {
                    format!(" cap={cur}/{cap} max_pages={}", report.effective_max_pages)
                }
                _ => format!(" max_pages={}", report.effective_max_pages),
            };
            format!(
                "scanned:{mode} [{} pages={} items={} matched={} locked={}{cap_info}]",
                report.transport,
                report.pages_scanned,
                report.total_items,
                report.matched_count,
                report.locked_count
            )
        };
        let _ = state.ledger.record_audit_log(
            &params.account_profile_id,
            &sid,
            &plugin_id,
            AuditEventType::ScanCompleted,
            &step,
            &json!({ "device_uri": params.device_uri, "dry_run": is_dry_run, "scroll": scroll_enabled, "stages": total_stages }),
            &json!({
                "snapshot_id": report.snapshot_id,
                "transport": report.transport,
                "stages": total_stages,
                "pages_scanned": total_pages_all,
                "total_items": total_items_all,
                "matched": total_matched_all,
                "unknown": total_unknown_all,
                "locked": total_locked_all,
                "elapsed_ms": report.elapsed_ms,
            }),
            report
                .overlay_output_path
                .as_ref()
                .map(|_| last_audit_rel.as_str()),
            now_epoch_ms(),
        );
        let completed = state.sessions.lock().await.complete_session(&sid, step);
        if let Some(s) = completed {
            let _ = state.events_tx.send(RpcNotification::new(
                "event.session_state_changed",
                serde_json::to_value(&s).unwrap_or(Value::Null),
            ));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use core_ipc::{
        IpcClient, PreviewSubscribeResult, SessionState, SessionSummary, ShmRingReader,
    };
    use ephemeris_plugin_sdk::AccountProfileId;
    use std::time::Duration;

    #[tokio::test]
    async fn daemon_end_to_end_concurrency_preview_and_panic_stop() {
        let sock = std::path::PathBuf::from(format!("/tmp/eph-d-{}/d.sock", std::process::id()));
        let endpoint = IpcEndpoint::UnixSocket(sock);

        let daemon = EphemerisDaemon::new(DaemonConfig {
            endpoint: endpoint.clone(),
            dev_mode: true,
            preview_width: 128,
            preview_height: 72,
            data_dir: None,
        });
        let shutdown = daemon.shutdown_trigger();
        let server_handle = tokio::spawn(async move { daemon.run().await.unwrap() });

        // Wait briefly for listener bind (bounded retries so a bind error never hangs)
        let mut client = {
            let mut connected = None;
            for _ in 0..50 {
                match IpcClient::connect(&endpoint).await {
                    Ok(c) => {
                        connected = Some(c);
                        break;
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
            connected.expect("failed to connect to ephemerisd test listener within 1s")
        };
        let mut observer = IpcClient::connect(&endpoint).await.unwrap();

        // 1. daemon.ping
        let ping: DaemonPingResult = client.call("daemon.ping", &json!({})).await.unwrap();
        assert_eq!(ping.protocol_ver, PROTOCOL_VERSION);
        assert!(ping.dev_mode);

        // 2. Start session on mumu12://0 (write session)
        let s1: SessionSummary = client
            .call(
                "session.start",
                &SessionStartParams {
                    account_profile_id: AccountProfileId::new("acc-main"),
                    game_id: "game-fgo-cn".into(),
                    device_uri: "mumu12://0".into(),
                    is_write_session: true,
                    task_chain: vec![],
                },
            )
            .await
            .unwrap();
        assert_eq!(s1.state, SessionState::Running);

        // 3. Same-device mutual exclusion must reject a second session on mumu12://0
        let dup_err = client
            .call::<_, SessionSummary>(
                "session.start",
                &SessionStartParams {
                    account_profile_id: AccountProfileId::new("acc-alt"),
                    game_id: "game-fgo-cn".into(),
                    device_uri: "mumu12://0".into(),
                    is_write_session: false,
                    task_chain: vec![],
                },
            )
            .await;
        assert!(matches!(
            dup_err,
            Err(core_ipc::IpcError::RemoteRpc {
                code: error_codes::DEVICE_BUSY,
                ..
            })
        ));

        // 4. Different device mumu12://1 succeeds concurrently
        let s2: SessionSummary = client
            .call(
                "session.start",
                &SessionStartParams {
                    account_profile_id: AccountProfileId::new("acc-alt"),
                    game_id: "game-fgo-cn".into(),
                    device_uri: "mumu12://1".into(),
                    is_write_session: false,
                    task_chain: vec![],
                },
            )
            .await
            .unwrap();
        assert_eq!(s2.state, SessionState::Running);

        // 5. Subscribe to preview SHM ring & verify reader opens EPHRGBA1 cleanly
        let preview: PreviewSubscribeResult = client
            .call(
                "preview.subscribe",
                &PreviewSubscribeParams {
                    session_id: s1.session_id.clone(),
                    target_fps: 30,
                    with_roi_overlay: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(preview.width, 128);
        assert_eq!(preview.height, 72);
        let reader = ShmRingReader::open(&preview.shm_name, preview.width, preview.height).unwrap();
        assert_eq!(reader.info().slot_count, 3);
        drop(reader);

        // 6. Non-forced shutdown must be rejected while s1 is an active write session
        let rej = client
            .call::<_, Value>("daemon.shutdown", &DaemonShutdownParams { force: false })
            .await;
        assert!(matches!(
            rej,
            Err(core_ipc::IpcError::RemoteRpc {
                code: error_codes::ACTIVE_WRITE_SESSION,
                ..
            })
        ));

        // 7. Global panic stop halts both concurrent sessions and broadcasts event.panic_stop
        let panic_res: PanicStopAllResult = client
            .call(
                "session.panic_stop_all",
                &PanicStopAllParams {
                    reason: "F12_pressed".into(),
                },
            )
            .await
            .unwrap();
        assert_eq!(panic_res.stopped_sessions.len(), 2);

        // Observer receives event.panic_stop notification
        let mut saw_panic = false;
        for _ in 0..32 {
            let notif = tokio::time::timeout(Duration::from_secs(2), observer.next_notification())
                .await
                .unwrap()
                .unwrap();
            if notif.method == "event.panic_stop" {
                saw_panic = true;
                break;
            }
        }
        assert!(saw_panic, "observer must receive global event.panic_stop");

        // 8. Now that write sessions are stopped, non-forced shutdown succeeds cleanly
        let _: Value = client
            .call("daemon.shutdown", &DaemonShutdownParams { force: false })
            .await
            .unwrap();
        let _ = shutdown.send(true);
        server_handle.await.unwrap();
    }
}
