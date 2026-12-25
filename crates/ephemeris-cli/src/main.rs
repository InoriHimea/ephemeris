//! Ephemeris CLI (`ephemeris-cli`, `T1-12`):
//! `status` / `devices` / `start` / `stop` / `panic-stop` / `assets rebuild`

use clap::{Parser, Subcommand};
use core_ipc::{
    read_frame, write_frame, AccountDeleteParams, AccountProfileDto, AccountUpsertParams,
    AdbActionResult, AdbConnectParams, AdbDisconnectParams, AdbPairParams, AdbTcpipParams,
    AssetsSyncParams, AssetsSyncResult, ConfigExportBundleParams, ConfigExportBundleResult,
    ConfigImportBundleParams, ConfigImportBundleResult, DaemonPingResult, DeviceCaptureParams,
    DeviceCaptureResult, FgoBattleLoopPlanParams, FgoBattleLoopPlanResult, FgoFpGachaPlanParams,
    FgoFpGachaPlanResult, FgoLotteryPlanParams, FgoLotteryPlanResult, FgoPlanMaintenanceParams,
    FgoPlanMaintenanceResult, FgoPresentBoxPlanParams, FgoPresentBoxPlanResult,
    InventoryAutoLockParams, InventoryAutoLockResult, InventoryExportParams, InventoryExportResult,
    InventoryLockAuditParams, InventoryLockAuditResult, InventoryScanParams, InventoryScanResult,
    IpcClient, IpcEndpoint, LedgerDuplicateStatsParams, LedgerDuplicateStatsResult,
    MmAnchorProfileResult, MmAnchorProfileSaveParams, MmAnchorSetParams, MmDailyHarvestParams,
    MmDailyHarvestResult, MmInspectParams, MmInspectResult, NotifyTestParams, NotifyTestResult,
    PanicStopAllParams, PanicStopAllResult, PcrAnchorProfileResult, PcrAnchorProfileSaveParams,
    PcrAnchorSetParams, PcrDailyHarvestParams, PcrDailyHarvestResult, PcrInspectParams,
    PcrInspectResult, PluginTaskSpec, ProcessListResult, ProcessStopAllParams,
    ProcessStopAllResult, RpcRequest, ScriptListResult, ScriptRunParams, ScriptRunResult,
    ScriptSaveParams, ScriptSummaryDto, ScriptValidateParams, ScriptValidateResult,
    SessionIdParams, SessionStartParams, SessionSummary, ToolkitActionParams, ToolkitActionResult,
    ToolkitDeviceParams, ToolkitEnvStatusResult, ToolkitInstallPackageParams,
    ToolkitInstallPresetParams, ToolkitInstallResult, ToolkitPresetDto, ToolkitProxyParams,
    ToolkitProxyTestResult, VisionInspectParams, VisionInspectResult,
};
use ephemeris_plugin_sdk::{AccountProfileId, SessionId};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Debug, Parser)]
#[command(
    name = "ephemeris-cli",
    version,
    about = "Command-line operations and diagnostics tool for ephemerisd"
)]
struct Cli {
    /// Custom IPC endpoint path (overrides default user UDS / Named Pipe).
    #[arg(long, global = true)]
    endpoint: Option<String>,

    /// Emit raw JSON output instead of human-readable tables.
    #[arg(long, global = true, default_value_t = false)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Query daemon status, version, uptime, and active sessions.
    Status,
    /// Discover connected MuMu 12, LDPlayer 9, and Android ADB devices.
    Devices,
    /// Start an automation session for an account profile and device URI.
    Start {
        #[arg(long)]
        account: String,
        #[arg(long, default_value = "game-fgo-cn")]
        game: String,
        #[arg(long)]
        device: String,
        #[arg(long, default_value_t = false)]
        write_session: bool,
        #[arg(long = "task")]
        tasks: Vec<String>,
        #[arg(long, default_value_t = false)]
        dry_run: bool,
    },
    /// Gracefully stop an active session by session_id.
    Stop { session_id: String },
    /// Trigger global emergency panic-stop across all active sessions.
    PanicStop {
        #[arg(long, default_value = "cli_panic_stop")]
        reason: String,
    },
    /// Manage game asset feature packs (`.ephpack`).
    Assets {
        #[command(subcommand)]
        action: AssetsAction,
    },
    /// Manage Android Wi-Fi wireless ADB pairing, connection, TCP/IP mode, and mDNS scan.
    Adb {
        #[command(subcommand)]
        action: AdbAction,
    },
    /// Capture a live screenshot PNG from a connected emulator or Android phone and measure latency.
    Capture {
        /// Target device URI (e.g. `mumu12://0`, `adb://192.168.1.42:5555`).
        #[arg(long)]
        device: String,
        /// Output PNG file path.
        #[arg(long, alias = "output", default_value = "live-capture.png")]
        out: String,
        /// Crop & normalize the output PNG to canonical 1920x1080 16:9 viewport.
        #[arg(long, default_value_t = false)]
        normalize_1080p: bool,
        /// Optional game display hint (`fgo` / `mm` / `pcr`) for multi-display MuMu 12 virtual-screen routing.
        #[arg(long)]
        game: Option<String>,
    },
    /// Run core-vision grid segmentation, ROI state detection, and .ephpack matching on a live device or PNG.
    Inspect {
        /// Target device URI (captures a live frame when `--image` is omitted).
        #[arg(long)]
        device: Option<String>,
        /// Optional local PNG screenshot path (skips live capture when provided).
        #[arg(long)]
        image: Option<String>,
        /// Optional `.ephpack` feature pack path (auto-discovers `assets/fgo-cn-latest.ephpack` if omitted).
        #[arg(long)]
        pack: Option<String>,
        /// Optional output path for a debug overlay PNG with colored grid & card boxes.
        #[arg(long)]
        out_overlay: Option<String>,
    },
    /// Verify SHA-256 integrity and print catalog/feature stats of a local `.ephpack` file (offline).
    PackInfo {
        /// Path to the `.ephpack` file.
        path: String,
    },
    /// Run a read-only single-page or multi-page auto-scrolling FGO Box scan and persist to SQLite ledger.
    Scan {
        /// Account profile ID for SQLite ledger isolation (e.g. `acc-main`).
        #[arg(long, default_value = "acc-main")]
        account: String,
        /// Target device URI (e.g. `mumu12://0`, `adb://192.168.1.42:5555`).
        #[arg(long)]
        device: String,
        /// Warehouse container (`inventory` or `second_archive`).
        #[arg(long, default_value = "inventory")]
        container: String,
        /// Asset category (`servant` or `craft_essence`).
        #[arg(long, default_value = "servant")]
        category: String,
        /// Enable inertia-free automatic scrolling across pages until end-of-list (default: single-page only).
        #[arg(long, default_value_t = false)]
        scroll: bool,
        /// Maximum pages to scan when `--scroll` is enabled.
        #[arg(long, default_value_t = 150)]
        max_pages: u32,
        /// Optional `.ephpack` path override.
        #[arg(long)]
        pack: Option<String>,
        /// Optional output JSON path for the scanned Box snapshot.
        #[arg(long)]
        out_json: Option<String>,
        /// Optional output UTF-8 BOM CSV path (Excel-ready on Windows).
        #[arg(long)]
        out_csv: Option<String>,
        /// Optional output path for page-1 debug overlay PNG.
        #[arg(long)]
        out_overlay: Option<String>,
    },
    /// Export the latest scanned Box inventory for an account from SQLite to JSON and/or CSV.
    Export {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value = "game-fgo-cn")]
        game: String,
        #[arg(long)]
        out_json: Option<String>,
        #[arg(long)]
        out_csv: Option<String>,
    },
    /// Persistent newline-delimited JSON-RPC 2.0 stdin/stdout bridge for desktop GUI clients.
    StdioBridge,
    /// Inspect and manage related background processes (`ephemerisd`, `adb` server, active sessions).
    Process {
        #[command(subcommand)]
        action: ProcessAction,
    },
    /// Compute FEAT-FGO-15 dual-warehouse duplicate, lock-candidate, sell-candidate, and anomaly stats.
    Duplicates {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value = "game-fgo-cn")]
        game: String,
        #[arg(long, default_value_t = 5)]
        servant_keep: u32,
        #[arg(long, default_value_t = 5)]
        ce_keep: u32,
        #[arg(long, default_value_t = 1)]
        cc_keep: u32,
        #[arg(long)]
        out_json: Option<String>,
        #[arg(long)]
        out_csv: Option<String>,
    },
    /// Execute FEAT-FGO-16 fail-closed on-demand auto-lock (lock-only, never unlock; dry-run by default).
    AutoLock {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long)]
        device: String,
        #[arg(long, default_value = "inventory")]
        container: String,
        #[arg(long, default_value = "servant")]
        category: String,
        #[arg(long, default_value_t = 5)]
        servant_keep: u32,
        #[arg(long, default_value_t = 5)]
        ce_keep: u32,
        /// Actually inject lock taps in verified `统一锁定` mode (defaults to safe dry-run preview).
        #[arg(long, default_value_t = false)]
        live: bool,
        #[arg(long, default_value_t = 30)]
        max_locks: u32,
        #[arg(long, default_value_t = 60)]
        max_pages: u32,
    },
    /// Read-only cross-check of the ledger's lock flags against the in-game `灵基变还` page.
    ///
    /// The emulator must already show that page on the tab being audited. The command only drags
    /// the list (never taps a card or `决定`) and writes nothing to the ledger.
    LockAudit {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long)]
        device: String,
        #[arg(long, default_value = "inventory")]
        container: String,
        /// `craft_essence` or `command_code`.
        #[arg(long, default_value = "craft_essence")]
        category: String,
        #[arg(long, default_value_t = 80)]
        max_steps: u32,
    },
    /// Manage, validate, and run FEAT-CORE-07 declarative automation task scripts.
    Script {
        #[command(subcommand)]
        action: ScriptAction,
    },
    /// Manage multi-account profiles (`FEAT-CORE-03`).
    Account {
        #[command(subcommand)]
        action: AccountAction,
    },
    /// Run FGO Enhancer + Seller maintenance planner against SQLite ledger (`FEAT-FGO-04..14`).
    Plan {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value = "game-fgo-cn")]
        game: String,
        #[arg(long, default_value_t = false)]
        no_enqueue: bool,
    },
    /// Send a test desktop Toast & configured Webhook alert (`FEAT-CORE-05`).
    NotifyTest {
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
    },
    /// MementoMori (Global / zh-TW / MuMu 12) inspection, anchor calibration, and daily harvest trial run (`FEAT-V2-03`).
    Mm {
        #[command(subcommand)]
        action: MmAction,
    },
    /// Princess Connect! Re:Dive TW (So-net zh-TW) inspection, anchor calibration, and zero-jewel daily harvest.
    Pcr {
        #[command(subcommand)]
        action: PcrAction,
    },
    /// Android / MuMu 12 environment toolkit: GMS check, one-click preset/APK/XAPK installer, proxy & app launcher.
    Toolkit {
        #[command(subcommand)]
        action: ToolkitAction,
    },
    /// Plan FGO Present Box conditional claiming (`T5-01` / `FEAT-V2-01`).
    PresentBox {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value_t = false)]
        execute: bool,
    },
    /// Plan FGO Friend Point 10-roll + full-box CE bomb / low-star burn pipeline (`T5-01` / `FEAT-V2-01`).
    FpGacha {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long)]
        current_fp: Option<u64>,
        #[arg(long, default_value_t = false)]
        execute: bool,
    },
    /// Plan FGO infinite lottery box opening with Present Box capacity guard (`T5-02` / `FEAT-V2-02`).
    Lottery {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long)]
        currency: Option<u64>,
        #[arg(long)]
        present_box_entries: Option<u32>,
        #[arg(long, default_value_t = false)]
        execute: bool,
    },
    /// Validate & plan FGO 3T battle-loop farming script with zero-quartz AP guard (`T5-02` / `FEAT-V2-02`).
    BattleLoop {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value_t = 140)]
        current_ap: u32,
        #[arg(long, default_value_t = 140)]
        max_ap: u32,
        #[arg(long, default_value_t = false)]
        execute: bool,
    },
    /// Export or import a portable SHA-256 verified configuration & scripts bundle (`FEAT-V2-04`).
    Bundle {
        #[command(subcommand)]
        action: BundleAction,
    },
}

#[derive(Debug, Subcommand)]
enum BundleAction {
    /// Export accounts, retention policies, Cron schedules, custom scripts, and MM anchors to JSON.
    Export {
        #[arg(long)]
        out: Option<String>,
        #[arg(long, default_value_t = false)]
        include_secrets: bool,
    },
    /// Validate (default dry-run) or restore a portable Ephemeris configuration bundle.
    Import {
        path: String,
        #[arg(long)]
        sha256: Option<String>,
        #[arg(long, default_value_t = false)]
        apply: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ToolkitAction {
    /// Inspect Android version, GMS / Play Store / QooApp / game install status, proxy, and locale.
    Status {
        #[arg(long, default_value = "mumu12://0")]
        device: String,
    },
    /// List official one-click presets (MuMu Google Installer, QooApp, APKPure, F-Droid, MementoMori).
    Presets,
    /// Install a local `.apk` / `.xapk` / `.apks` file or direct `https://` package URL onto a device.
    Install {
        /// Local `.apk` / `.xapk` / `.apks` path or `https://` download URL.
        source: String,
        #[arg(long, default_value = "mumu12://0")]
        device: String,
        #[arg(long)]
        proxy: Option<String>,
        #[arg(long)]
        launch: Option<String>,
    },
    /// Execute one curated one-click preset (e.g. `mumu_google_installer`, `qooapp`, `fdroid`, `mementomori_play_store`).
    InstallPreset {
        preset_id: String,
        #[arg(long, default_value = "mumu12://0")]
        device: String,
        #[arg(long)]
        proxy: Option<String>,
        #[arg(long, default_value_t = false)]
        no_launch: bool,
    },
    /// Configure, auto-detect, test, or clear Android HTTP proxy across MuMu/LDPlayer/BlueStacks/Nox/phones.
    Proxy {
        #[arg(long, default_value = "mumu12://0")]
        device: String,
        /// Explicit `host:port` (e.g. `127.0.0.1:7897`, `192.168.1.10:7890`) or bare port (`7890`).
        #[arg(long)]
        set: Option<String>,
        /// Proxy strategy: `adb_reverse` (default universal tunnel, no Allow LAN needed) or `gateway_lan`.
        #[arg(long)]
        mode: Option<String>,
        /// Host proxy TCP port (auto-detected if omitted when `--auto` or `--mode adb_reverse` is set).
        #[arg(long)]
        port: Option<u16>,
        /// Automatically detect the running host proxy (Clash/Mihomo/v2rayN/Windows proxy) and bind via ADB reverse.
        #[arg(long, default_value_t = false)]
        auto: bool,
        /// Apply or clear proxy across ALL online ADB emulators/devices simultaneously.
        #[arg(long, default_value_t = false)]
        all: bool,
        /// Test current proxy reachability & print Unity/MementoMori diagnostics without modifying settings.
        #[arg(long, default_value_t = false)]
        test: bool,
        #[arg(long, default_value_t = false)]
        clear: bool,
    },
    /// Run a quick device action (`launch_google_installer`, `open_play_mementomori`, `launch_mementomori`, `open_locale_settings`, `set_resolution_1080p`).
    Action {
        action: String,
        #[arg(long, default_value = "mumu12://0")]
        device: String,
    },
}

#[derive(Debug, Subcommand)]
enum MmAction {
    /// Capture/inspect a MementoMori 16:9 frame for red dots, screen state, and anchor overlay PNG.
    Inspect {
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        image: Option<String>,
        #[arg(long)]
        out_overlay: Option<String>,
    },
    /// Run MementoMori daily harvest (defaults to safe Dry-Run trial preview; pass `--live` to click).
    Harvest {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value = "mumu12://0")]
        device: String,
        /// Optional subset of tasks (e.g. `--task auto_battle_claim --task gift_box_claim`).
        #[arg(long = "task")]
        tasks: Vec<String>,
        /// Execute real guarded clicks on MuMu 12 (default: Dry-Run zero clicks).
        #[arg(long, default_value_t = false)]
        live: bool,
        /// Only run stages whose entry anchor currently shows a red notification badge.
        #[arg(long, default_value_t = false)]
        red_dot_only: bool,
        /// Explicitly allow live clicks even when `mm_anchors.json` has `calibrated=false`.
        #[arg(long, default_value_t = false)]
        allow_uncalibrated: bool,
        #[arg(long, default_value_t = 3)]
        max_tower_sweeps: u32,
        #[arg(long, default_value_t = 5)]
        max_arena_battles: u32,
        #[arg(long, default_value_t = 950)]
        delay_ms: u64,
    },
    /// Inspect, adjust, mark calibrated, or reset `~/.ephemeris/mm_anchors.json`.
    Anchors {
        #[command(subcommand)]
        action: MmAnchorsAction,
    },
}

#[derive(Debug, Subcommand)]
enum MmAnchorsAction {
    /// Print current MementoMori 1920x1080 anchor profile & calibration status.
    Show,
    /// Update one named anchor rectangle in `mm_anchors.json`.
    Set {
        key: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[arg(long)]
        calibrated: Option<bool>,
    },
    /// Mark `mm_anchors.json` as calibrated (or uncalibrated with `--uncalibrated`).
    MarkCalibrated {
        #[arg(long, default_value_t = false)]
        uncalibrated: bool,
    },
    /// Reset `mm_anchors.json` to default 1920x1080 Global zh-TW template.
    Reset,
}

#[derive(Debug, Subcommand)]
enum PcrAction {
    /// Capture/inspect a Princess Connect! Re:Dive TW 16:9 frame for red dots, screen state, and overlay PNG.
    Inspect {
        #[arg(long)]
        device: Option<String>,
        #[arg(long)]
        image: Option<String>,
        #[arg(long)]
        out_overlay: Option<String>,
    },
    /// Run Princess Connect! Re:Dive TW daily harvest (defaults to safe Dry-Run; pass `--live` to click).
    Harvest {
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long, default_value = "mumu12://0")]
        device: String,
        /// Optional subset of tasks (e.g. `--task guildhouse_collect --task grotto_sweep`).
        #[arg(long = "task")]
        tasks: Vec<String>,
        /// Execute real guarded clicks (default: Dry-Run zero clicks).
        #[arg(long, default_value_t = false)]
        live: bool,
        /// Only run stages whose entry anchor currently shows a red notification badge.
        #[arg(long, default_value_t = false)]
        red_dot_only: bool,
        /// Explicitly allow live clicks even when `pcr_tw_anchors.json` has `calibrated=false`.
        #[arg(long, default_value_t = false)]
        allow_uncalibrated: bool,
        #[arg(long, default_value_t = 950)]
        delay_ms: u64,
    },
    /// Inspect, adjust, mark calibrated, or reset `~/.ephemeris/pcr_tw_anchors.json`.
    Anchors {
        #[command(subcommand)]
        action: PcrAnchorsAction,
    },
}

#[derive(Debug, Subcommand)]
enum PcrAnchorsAction {
    /// Print current PCR TW 1920x1080 anchor profile & calibration status.
    Show,
    /// Update one named anchor rectangle in `pcr_tw_anchors.json`.
    Set {
        key: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[arg(long)]
        calibrated: Option<bool>,
    },
    /// Mark `pcr_tw_anchors.json` as calibrated (or uncalibrated with `--uncalibrated`).
    MarkCalibrated {
        #[arg(long, default_value_t = false)]
        uncalibrated: bool,
    },
    /// Reset `pcr_tw_anchors.json` to default 1920x1080 TW template.
    Reset,
}

#[derive(Debug, Subcommand)]
enum AccountAction {
    /// List all account profiles.
    List,
    /// Create or update an account profile.
    Upsert {
        #[arg(long)]
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "game-fgo-cn")]
        game: String,
        #[arg(long, default_value = "mumu12://0")]
        device: String,
    },
    /// Delete a non-default account profile and its isolated ledger rows.
    Delete { id: String },
}

#[derive(Debug, Subcommand)]
enum ScriptAction {
    /// List built-in and saved task scripts in `~/.ephemeris/scripts/`.
    List,
    /// Validate a task script JSON file against schema and Ephemeris safety guardrails.
    Validate { file: String },
    /// Validate and save a task script JSON file into `~/.ephemeris/scripts/`.
    Save { file: String },
    /// Run a saved script by ID (defaults to safe dry-run preview unless `--live` is passed).
    Run {
        script_id: String,
        #[arg(long, default_value = "acc-main")]
        account: String,
        #[arg(long)]
        device: Option<String>,
        #[arg(long, default_value_t = false)]
        live: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ProcessAction {
    /// List status of `ephemerisd`, `adb` server, and active sessions.
    List,
    /// Stop all active sessions and optionally shut down `ephemerisd` and `adb` server.
    StopAll {
        /// Also stop the `adb` background server (`adb kill-server`).
        #[arg(long, default_value_t = false)]
        stop_adb: bool,
        /// Keep `ephemerisd` running (only stop sessions / adb).
        #[arg(long, default_value_t = false)]
        keep_daemon: bool,
        /// Force stop even if an active write session is running.
        #[arg(long, default_value_t = false)]
        force: bool,
    },
    /// Start the bundled `adb` background server.
    AdbStart,
    /// Stop the `adb` background server (`adb kill-server`).
    AdbKill,
    /// Restart the `adb` background server (`kill-server` + `start-server`).
    AdbRestart,
}

#[derive(Debug, Subcommand)]
enum AdbAction {
    /// Pair an Android 11+ device via Wireless Debugging (`ip:pair_port` + 6-digit code).
    Pair {
        /// Pairing endpoint shown on phone (e.g. 192.168.1.42:37891).
        address: String,
        /// 6-digit wireless pairing code shown on phone.
        code: String,
    },
    /// Connect to an Android device over Wi-Fi (`ip:port`).
    Connect {
        /// Connect endpoint shown on phone or `<ip>:5555`.
        address: String,
    },
    /// Disconnect one wireless ADB device or all wireless devices if omitted.
    Disconnect {
        /// Optional `ip:port` to disconnect.
        address: Option<String>,
    },
    /// Switch a USB-connected Android phone into Wi-Fi TCP/IP ADB mode (default port 5555).
    Tcpip {
        /// Optional USB device serial (e.g. d17e9989 or adb://d17e9989).
        #[arg(long)]
        serial: Option<String>,
        /// TCP port to open on the device.
        #[arg(long, default_value_t = 5555)]
        port: u16,
    },
    /// Scan LAN mDNS services for Android 11+ wireless debugging endpoints.
    Scan,
    /// Display a terminal QR code for zero-typing Android 11+ Wireless Debugging pairing.
    QrPair {
        /// Seconds to wait for the phone to scan the QR code and broadcast mDNS pairing.
        #[arg(long, default_value_t = 90)]
        timeout_secs: u64,
    },
}

#[derive(Debug, Subcommand)]
enum AssetsAction {
    /// Sync or locally rebuild a game's `.ephpack` catalog and clairvoyance table.
    Rebuild {
        #[arg(long, default_value = "game-fgo-cn")]
        game: String,
        #[arg(long, default_value = "local_builder")]
        mode: String,
        #[arg(long)]
        proxy: Option<String>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    // Local offline commands that do not require ephemerisd to be running
    if let Commands::PackInfo { path } = &cli.command {
        return run_local_pack_info(path, cli.json);
    }

    let endpoint = match cli.endpoint {
        Some(raw) => IpcEndpoint::from_str_path(&raw),
        None => IpcEndpoint::default_user_endpoint(),
    };

    let mut client = IpcClient::connect(&endpoint).await.map_err(|e| {
        anyhow::anyhow!(
            "failed to connect to ephemerisd at {}: {e}",
            endpoint.display_string()
        )
    })?;

    match cli.command {
        Commands::Status => {
            let ping: DaemonPingResult = client.call("daemon.ping", &json!({})).await?;
            let sessions: Vec<SessionSummary> = client.call("session.list", &json!({})).await?;
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "daemon": ping,
                        "sessions": sessions,
                    }))?
                );
            } else {
                println!(
                    "ephemerisd v{} (protocol v{}, pid={}, uptime={}ms, dev_mode={})",
                    ping.version, ping.protocol_ver, ping.pid, ping.uptime_ms, ping.dev_mode
                );
                if sessions.is_empty() {
                    println!("Active sessions: none");
                } else {
                    println!("Sessions ({}):", sessions.len());
                    for s in sessions {
                        println!(
                            "  - {} [{:?}] account={} device={} game={} step={} ({}%)",
                            s.session_id,
                            s.state,
                            s.account_profile_id,
                            s.device_uri,
                            s.game_id,
                            s.current_step,
                            s.progress_pct
                        );
                    }
                }
            }
        }
        Commands::Devices => {
            let devices: Value = client.call("device.discover", &json!({})).await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&devices)?);
            } else {
                let arr = devices.as_array().cloned().unwrap_or_default();
                if arr.is_empty() {
                    println!("No active devices discovered.");
                    println!("Hint: For Android phones, ensure USB debugging is enabled and either an ADB server is active on 127.0.0.1:5037 or adb.exe is in PATH / EPHEMERIS_ADB_PATH / alongside ephemerisd.exe.");
                } else {
                    for d in arr {
                        println!(
                            "  - {} ({}) [running={}]",
                            d["device_uri"].as_str().unwrap_or("unknown"),
                            d["display_name"].as_str().unwrap_or(""),
                            d["is_running"].as_bool().unwrap_or(false)
                        );
                    }
                }
            }
        }
        Commands::Start {
            account,
            game,
            device,
            write_session,
            tasks,
            dry_run,
        } => {
            let task_chain = tasks
                .into_iter()
                .map(|plugin_id| PluginTaskSpec {
                    plugin_id,
                    dry_run,
                    config_override: Value::Null,
                })
                .collect();
            let summary: SessionSummary = client
                .call(
                    "session.start",
                    &SessionStartParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: game,
                        device_uri: device,
                        is_write_session: write_session,
                        task_chain,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "Started session {} on {} ({:?})",
                    summary.session_id, summary.device_uri, summary.state
                );
            }
        }
        Commands::Stop { session_id } => {
            let summary: SessionSummary = client
                .call(
                    "session.stop",
                    &SessionIdParams {
                        session_id: SessionId::new(session_id),
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                println!(
                    "Stopped session {} ({:?})",
                    summary.session_id, summary.state
                );
            }
        }
        Commands::PanicStop { reason } => {
            let res: PanicStopAllResult = client
                .call("session.panic_stop_all", &PanicStopAllParams { reason })
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "PANIC STOP broadcast ({}) - halted {} session(s)",
                    res.reason,
                    res.stopped_sessions.len()
                );
            }
        }
        Commands::Assets { action } => match action {
            AssetsAction::Rebuild { game, mode, proxy } => {
                let res: AssetsSyncResult = client
                    .call(
                        "assets.sync",
                        &AssetsSyncParams {
                            game_id: game,
                            mode,
                            proxy_url: proxy,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("[{}] {}: {}", res.game_id, res.status, res.message);
                }
            }
        },
        Commands::Adb { action } => match action {
            AdbAction::Pair { address, code } => {
                let res: AdbActionResult = client
                    .call("device.adb_pair", &AdbPairParams { address, code })
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
            AdbAction::Connect { address } => {
                let res: AdbActionResult = client
                    .call("device.adb_connect", &AdbConnectParams { address })
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
            AdbAction::Disconnect { address } => {
                let res: AdbActionResult = client
                    .call("device.adb_disconnect", &AdbDisconnectParams { address })
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
            AdbAction::Tcpip { serial, port } => {
                let res: AdbActionResult = client
                    .call("device.adb_tcpip", &AdbTcpipParams { serial, port })
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
            AdbAction::Scan => {
                let services: Value = client.call("device.adb_mdns", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&services)?);
                } else {
                    let arr = services.as_array().cloned().unwrap_or_default();
                    if arr.is_empty() {
                        println!("No LAN wireless ADB (mDNS) endpoints discovered.");
                        println!("Hint: Enable Developer Options -> Wireless debugging on your Android 11+ phone on the same Wi-Fi.");
                    } else {
                        println!("Discovered LAN wireless ADB endpoints ({}):", arr.len());
                        for s in arr {
                            let kind = if s["is_pairing"].as_bool().unwrap_or(false) {
                                "PAIR"
                            } else {
                                "CONNECT"
                            };
                            println!(
                                "  - [{}] {} ({})",
                                kind,
                                s["address"].as_str().unwrap_or("unknown"),
                                s["instance_name"].as_str().unwrap_or("")
                            );
                        }
                    }
                }
            }
            AdbAction::QrPair { timeout_secs } => {
                run_adb_qr_pair(&mut client, timeout_secs, cli.json).await?;
            }
        },
        Commands::Capture {
            device,
            out,
            normalize_1080p,
            game,
        } => {
            let res: DeviceCaptureResult = client
                .call(
                    "device.capture",
                    &DeviceCaptureParams {
                        device_uri: device,
                        output_path: out,
                        normalize_1080p,
                        game_hint: game,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Captured {} via {} ({}x{}, layout={}, latency={}ms) -> {}",
                    res.device_uri,
                    res.transport,
                    res.width,
                    res.height,
                    res.layout,
                    res.capture_ms,
                    res.output_path
                );
            }
        }
        Commands::Inspect {
            device,
            image,
            pack,
            out_overlay,
        } => {
            let res: VisionInspectResult = client
                .call(
                    "vision.inspect",
                    &VisionInspectParams {
                        device_uri: device,
                        image_path: image,
                        pack_path: pack,
                        overlay_output_path: out_overlay,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Inspect source={} via {} ({}x{}, layout={})",
                    res.source, res.transport, res.width, res.height, res.layout
                );
                println!(
                    "Timing: capture={}ms, vision={}ms | Grid: {} cols x {} rows (dropped_partial_rows={})",
                    res.capture_ms, res.vision_ms, res.cols, res.rows, res.dropped_partial_rows
                );
                println!(
                    "Pack: {} | Matched={} Unknown(Fail-Closed)={} Locked={}",
                    res.pack_loaded.as_deref().unwrap_or("none"),
                    res.matched_count,
                    res.unknown_count,
                    res.locked_count
                );
                if let Some(ov) = &res.overlay_output_path {
                    println!("Debug overlay PNG saved -> {ov}");
                }
                for c in res.cells.iter().take(28) {
                    let label = c.display_name.as_deref().unwrap_or(c.asset_id.as_str());
                    println!(
                        "  [{:>2}] (r{},c{}) {:<12} {:<20} sim={:.4} margin={:.4} lock={} mlb={}",
                        c.cell_index,
                        c.row,
                        c.col,
                        c.asset_id,
                        label,
                        c.confidence,
                        c.margin,
                        c.is_locked,
                        c.is_mlb
                    );
                }
                if res.cells.len() > 28 {
                    println!(
                        "  ... ({} more cells; pass --json to dump all)",
                        res.cells.len() - 28
                    );
                }
            }
        }
        Commands::Scan {
            account,
            device,
            container,
            category,
            scroll,
            max_pages,
            pack,
            out_json,
            out_csv,
            out_overlay,
        } => {
            let res: InventoryScanResult = client
                .call(
                    "inventory.scan",
                    &InventoryScanParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".to_owned(),
                        device_uri: device,
                        container_id: container,
                        asset_category: category,
                        max_pages,
                        single_page: !scroll,
                        skip_materials: true,
                        auto_navigate: true,
                        apply_in_game_filter: false,
                        auto_detect_capacity: true,
                        fallback_capacity_limit: 1000,
                        overflow_allowance: 100,
                        safety_margin_pages: 20,
                        pack_path: pack,
                        output_json_path: out_json,
                        output_csv_path: out_csv,
                        overlay_output_path: out_overlay,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Scan complete: snapshot={} device={} via {} ({}ms)",
                    res.snapshot_id, res.device_uri, res.transport, res.elapsed_ms
                );
                println!(
                    "Container={}:{} | Pages={} (reached_end={}) | Total={} Matched={} Unknown={} Locked={}",
                    res.container_id,
                    res.asset_category,
                    res.pages_scanned,
                    res.reached_end,
                    res.total_items,
                    res.matched_count,
                    res.unknown_count,
                    res.locked_count
                );
                if let Some(p) = &res.output_json_path {
                    println!("JSON exported -> {p}");
                }
                if let Some(p) = &res.output_csv_path {
                    println!("CSV exported  -> {p}");
                }
                if let Some(p) = &res.overlay_output_path {
                    println!("Overlay PNG   -> {p}");
                }
            }
        }
        Commands::Export {
            account,
            game,
            out_json,
            out_csv,
        } => {
            let res: InventoryExportResult = client
                .call(
                    "inventory.export",
                    &InventoryExportParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: game,
                        output_json_path: out_json,
                        output_csv_path: out_csv,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Exported {} records for account {}",
                    res.total_records, res.account_profile_id
                );
                if let Some(p) = &res.output_json_path {
                    println!("  JSON -> {p}");
                }
                if let Some(p) = &res.output_csv_path {
                    println!("  CSV  -> {p}");
                }
            }
        }
        Commands::StdioBridge => {
            run_stdio_bridge(client).await?;
        }
        Commands::Process { action } => match action {
            ProcessAction::List => {
                let res: ProcessListResult = client.call("process.list", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "Managed processes (daemon_pid={}, active_sessions={}, ipc_clients={}):",
                        res.daemon_pid, res.active_sessions, res.connected_ipc_clients
                    );
                    for p in res.processes {
                        let pid_s = p
                            .pid
                            .map(|v| format!("pid={v}"))
                            .unwrap_or_else(|| "pid=-".into());
                        println!("  - [{}] {} ({}) :: {}", p.status, p.name, pid_s, p.detail);
                    }
                }
            }
            ProcessAction::StopAll {
                stop_adb,
                keep_daemon,
                force,
            } => {
                let res: ProcessStopAllResult = client
                    .call(
                        "process.stop_all",
                        &ProcessStopAllParams {
                            stop_daemon: !keep_daemon,
                            stop_adb,
                            force,
                            reason: Some("cli_process_stop_all".into()),
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "Stopped {} session(s), adb_stopped={}, daemon_shutting_down={}",
                        res.stopped_sessions, res.adb_stopped, res.daemon_shutting_down
                    );
                    if let Some(msg) = res.adb_message {
                        println!("ADB: {msg}");
                    }
                }
            }
            ProcessAction::AdbStart => {
                let res: AdbActionResult = client.call("process.adb_start", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
            ProcessAction::AdbKill => {
                let res: AdbActionResult = client.call("process.adb_kill", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
            ProcessAction::AdbRestart => {
                let res: AdbActionResult = client.call("process.adb_restart", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
        },
        Commands::Duplicates {
            account,
            game,
            servant_keep,
            ce_keep,
            cc_keep,
            out_json,
            out_csv,
        } => {
            let res: LedgerDuplicateStatsResult = client
                .call(
                    "ledger.duplicate_stats",
                    &LedgerDuplicateStatsParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: game,
                        servant_keep_target: servant_keep,
                        ce_keep_target: ce_keep,
                        cc_keep_target: cc_keep,
                        categories: vec!["servant".into(), "craft_essence".into()],
                        output_json_path: out_json,
                        output_csv_path: out_csv,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Duplicate stats: {} unique assets / {} total cards (locked={}, unlocked={}, lock_candidates={}, sell_candidates={}, anomaly_below_keep={}, unknown_skipped={})",
                    res.total_unique_assets,
                    res.total_cards_counted,
                    res.total_locked,
                    res.total_unlocked,
                    res.total_lock_candidates,
                    res.total_sell_candidates,
                    res.anomaly_below_target_count,
                    res.unknown_skipped_count
                );
                for it in res.items.iter().take(25) {
                    let flag = if it.anomaly_below_target_unprotected {
                        " [ANOMALY:<keep&0locked]"
                    } else if it.lock_candidates > 0 {
                        " [LOCK]"
                    } else if it.sell_candidates > 0 {
                        " [OVERFLOW]"
                    } else {
                        ""
                    };
                    println!(
                        "  - {} ({}★ {}) total={} (inv={} sa={}) locked={} unlocked={} keep={} lock_cand={} sell_cand={}{}",
                        it.display_name,
                        it.rarity,
                        it.asset_id,
                        it.total_count,
                        it.inventory_count,
                        it.second_archive_count,
                        it.locked_count,
                        it.unlocked_count,
                        it.retention_target,
                        it.lock_candidates,
                        it.sell_candidates,
                        flag
                    );
                }
            }
        }
        Commands::AutoLock {
            account,
            device,
            container,
            category,
            servant_keep,
            ce_keep,
            live,
            max_locks,
            max_pages,
        } => {
            let res: InventoryAutoLockResult = client
                .call(
                    "inventory.auto_lock",
                    &InventoryAutoLockParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".into(),
                        device_uri: device,
                        container_id: container,
                        asset_category: category,
                        servant_keep_target: servant_keep,
                        ce_keep_target: ce_keep,
                        dry_run: !live,
                        max_locks_per_run: max_locks,
                        max_pages,
                        auto_navigate: true,
                        asset_ids_filter: vec![],
                        pack_path: None,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Auto-lock [dry_run={}] pages={} planned={} executed={} skipped(locked={}, low_conf={}, no_card_frame={}) elapsed={}ms",
                    res.dry_run,
                    res.pages_scanned,
                    res.planned_lock_count,
                    res.executed_lock_count,
                    res.skipped_locked_count,
                    res.skipped_low_confidence_count,
                    res.skipped_no_card_frame_count,
                    res.elapsed_ms
                );
                if let Some(p) = res.before_screenshot_path {
                    println!("Before screenshot: {p}");
                }
                if let Some(p) = res.after_screenshot_path {
                    println!("After screenshot:  {p}");
                }
            }
        }
        Commands::LockAudit {
            account,
            device,
            container,
            category,
            max_steps,
        } => {
            let res: InventoryLockAuditResult = client
                .call(
                    "inventory.lock_audit",
                    &InventoryLockAuditParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".into(),
                        device_uri: device,
                        container_id: container,
                        asset_category: category,
                        max_steps,
                        pack_path: None,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Lock audit {}/{}: 页面未锁={} (跳过强化素材 {}, 未识别 {}), 账本未锁={} 已锁={}, 步数={}, 用时={}ms",
                    res.container_id,
                    res.asset_category,
                    res.shop_unlocked_total,
                    res.shop_skipped_materials,
                    res.shop_unknown_count,
                    res.ledger_unlocked_total,
                    res.ledger_locked_total,
                    res.steps,
                    res.elapsed_ms
                );
                if res.truncated {
                    println!("结果不完整：达到步数上限前没有走到锁定区。");
                }
                if !res.order_consistent {
                    println!(
                        "警告：页面上出现「已锁卡在未锁卡之前」，该页排序假设不成立，结论不可靠。"
                    );
                }
                if res.matches {
                    println!("结论：页面未锁卡与账本逐 asset_id 完全一致。");
                } else if res.items.is_empty() {
                    println!("没有 asset_id 级差异，但结果不确定（见上方说明或未识别数）。");
                } else {
                    println!(
                        "差异（delta = 账本未锁 − 页面未锁；负数表示账本把可出售的卡记成了已锁）："
                    );
                    for it in &res.items {
                        println!(
                            "  {:+4}  页面={} 账本={}  {}  {}",
                            it.delta,
                            it.shop_unlocked,
                            it.ledger_unlocked,
                            it.asset_id,
                            it.display_name.as_deref().unwrap_or("")
                        );
                    }
                }
            }
        }
        Commands::Script { action } => match action {
            ScriptAction::List => {
                let res: ScriptListResult = client.call("script.list", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("Scripts directory: {}", res.scripts_dir);
                    for s in res.scripts {
                        println!(
                            "  - {} [v{}, {} steps{}] {}",
                            s.id,
                            s.version,
                            s.step_count,
                            if s.builtin { ", builtin" } else { "" },
                            s.name
                        );
                    }
                }
            }
            ScriptAction::Validate { file } => {
                let raw = std::fs::read_to_string(&file)?;
                let val: Value = serde_json::from_str(&raw)?;
                let res: ScriptValidateResult = client
                    .call(
                        "script.validate",
                        &ScriptValidateParams { script_json: val },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "valid={} schema={} steps={} requires_write_confirmation={}",
                        res.valid,
                        res.schema_version,
                        res.step_count,
                        res.requires_write_confirmation
                    );
                    for i in res.issues {
                        println!("  [{}] {}: {}", i.severity, i.code, i.message);
                    }
                }
            }
            ScriptAction::Save { file } => {
                let raw = std::fs::read_to_string(&file)?;
                let val: Value = serde_json::from_str(&raw)?;
                let res: ScriptSummaryDto = client
                    .call("script.save", &ScriptSaveParams { script_json: val })
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "Saved script `{}` ({}) -> {}",
                        res.id, res.name, res.file_path
                    );
                }
            }
            ScriptAction::Run {
                script_id,
                account,
                device,
                live,
            } => {
                let res: ScriptRunResult = client
                    .call(
                        "script.run",
                        &ScriptRunParams {
                            script_id: Some(script_id),
                            script_json: None,
                            account_profile_id: AccountProfileId::new(account),
                            device_uri: device,
                            dry_run: !live,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "Script `{}` ({}) dry_run={} succeeded={} elapsed={}ms",
                        res.script_id, res.script_name, res.dry_run, res.succeeded, res.elapsed_ms
                    );
                    for st in res.steps {
                        println!(
                            "  #{}. [{}] {} ({}) - {}",
                            st.step_index + 1,
                            st.status,
                            st.label,
                            st.step_kind,
                            st.detail
                        );
                    }
                }
            }
        },
        Commands::Account { action } => match action {
            AccountAction::List => {
                let list: Vec<AccountProfileDto> = client.call("account.list", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&list)?);
                } else {
                    for p in list {
                        println!(
                            "  - {} ({}) game={} device={}",
                            p.account_profile_id, p.display_name, p.game_id, p.device_uri
                        );
                    }
                }
            }
            AccountAction::Upsert {
                id,
                name,
                game,
                device,
            } => {
                let driver = if device.starts_with("adb://") {
                    "android_direct"
                } else if device.starts_with("ldplayer9://") {
                    "ldplayer9"
                } else {
                    "mumu12"
                };
                let res: Value = client
                    .call(
                        "account.upsert",
                        &AccountUpsertParams {
                            account_profile_id: AccountProfileId::new(id),
                            display_name: name,
                            game_id: game,
                            device_driver: driver.into(),
                            device_uri: device,
                            plugin_configs_json: None,
                        },
                    )
                    .await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            AccountAction::Delete { id } => {
                let res: Value = client
                    .call(
                        "account.delete",
                        &AccountDeleteParams {
                            account_profile_id: AccountProfileId::new(id),
                        },
                    )
                    .await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
        },
        Commands::Plan {
            account,
            game,
            no_enqueue,
        } => {
            let res: FgoPlanMaintenanceResult = client
                .call(
                    "fgo.plan_maintenance",
                    &FgoPlanMaintenanceParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: game,
                        include_enhancer: true,
                        include_seller: true,
                        enqueue_high_tier: !no_enqueue,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Maintenance Plan: dual_container_fresh={} seller_blocked={} low_tier_steps={} high_tier_proposed={} newly_enqueued={}",
                    res.dual_container_fresh,
                    res.seller_blocked_by_freshness_gate,
                    res.low_tier_steps.len(),
                    res.proposed_high_tier_count,
                    res.newly_enqueued_high_tier_count
                );
                for st in &res.low_tier_steps {
                    println!("  [LOW/{}] {}", st.plugin_id, st.description);
                }
            }
        }
        Commands::NotifyTest { title, body } => {
            let res: NotifyTestResult = client
                .call("notify.test", &NotifyTestParams { title, body })
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "Toast sent: {}, Webhook: {}",
                    res.toast_sent,
                    res.webhook_status.as_deref().unwrap_or("disabled")
                );
            }
        }
        Commands::Mm { action } => match action {
            MmAction::Inspect {
                device,
                image,
                out_overlay,
            } => {
                let res: MmInspectResult = client
                    .call(
                        "mm.inspect",
                        &MmInspectParams {
                            device_uri: device,
                            image_path: image,
                            output_overlay_path: out_overlay,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "MementoMori Inspect [{}] {}x{} | screen={} ({}) | bottom_nav={} | modal_dark={} | calibrated={} | {}ms",
                        res.transport,
                        res.physical_width,
                        res.physical_height,
                        res.screen_state,
                        res.screen_label_zh_tw,
                        res.bottom_nav_visible,
                        res.modal_backdrop_dark,
                        res.anchors_calibrated,
                        res.elapsed_ms
                    );
                    println!(
                        "Active Red Dots ({}): {}",
                        res.active_red_dot_keys.len(),
                        if res.active_red_dot_keys.is_empty() {
                            "none".to_owned()
                        } else {
                            res.active_red_dot_keys.join(", ")
                        }
                    );
                    if let Some(p) = &res.overlay_output_path {
                        println!("Overlay PNG: {p}");
                    }
                }
            }
            MmAction::Harvest {
                account,
                device,
                tasks,
                live,
                red_dot_only,
                allow_uncalibrated,
                max_tower_sweeps,
                max_arena_battles,
                delay_ms,
            } => {
                let res: MmDailyHarvestResult = client
                    .call(
                        "mm.daily_harvest",
                        &MmDailyHarvestParams {
                            account_profile_id: AccountProfileId::new(account),
                            device_uri: device,
                            tasks,
                            dry_run: !live,
                            only_when_red_dot_present: red_dot_only,
                            allow_uncalibrated_live: allow_uncalibrated,
                            max_fast_battle_runs: 1,
                            max_tower_sweeps,
                            max_arena_battles,
                            step_delay_ms: delay_ms,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "MementoMori Daily Harvest [mode={} | region={}/{} | calibrated={} | screen={}]",
                        if res.dry_run { "DRY-RUN" } else { "LIVE" },
                        res.server_region,
                        res.locale,
                        res.anchors_calibrated,
                        res.initial_screen_label_zh_tw
                    );
                    println!(
                        "Stages: {}/{} completed ({} skipped) | Taps: {}/{} | Diamond Guard Blocks: {} | {}ms",
                        res.completed_stages,
                        res.total_stages,
                        res.skipped_stages,
                        res.total_executed_taps,
                        res.total_planned_taps,
                        res.diamond_guard_blocks,
                        res.elapsed_ms
                    );
                    for st in &res.stages {
                        println!(
                            "  - [{}] {} (taps {}/{}, diamond_blocked={}, disabled_skipped={}) :: {}",
                            st.status,
                            st.title_zh_tw,
                            st.executed_taps,
                            st.planned_taps,
                            st.blocked_diamond_guard_taps,
                            st.skipped_disabled_taps,
                            st.detail
                        );
                        for n in &st.notices {
                            println!(
                                "      ! {} {}",
                                n.message,
                                n.screenshot_path.as_deref().unwrap_or("")
                            );
                        }
                    }
                    if let Some(p) = &res.before_overlay_path {
                        println!("Before Overlay PNG: {p}");
                    }
                    if let Some(p) = &res.after_screenshot_path {
                        println!("After Screenshot PNG: {p}");
                    }
                }
            }
            MmAction::Anchors { action } => match action {
                MmAnchorsAction::Show => {
                    let res: MmAnchorProfileResult =
                        client.call("mm.get_anchors", &json!({})).await?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!(
                            "MementoMori Anchors: {} | {}/{} | calibrated={} | anchors={} | forbidden_zones={}",
                            res.config_path,
                            res.server_region,
                            res.locale,
                            res.calibrated,
                            res.anchor_count,
                            res.forbidden_zone_count
                        );
                        println!("{}", serde_json::to_string_pretty(&res.profile_json)?);
                    }
                }
                MmAnchorsAction::Set {
                    key,
                    x,
                    y,
                    width,
                    height,
                    calibrated,
                } => {
                    let res: MmAnchorProfileResult = client
                        .call(
                            "mm.set_anchor",
                            &MmAnchorSetParams {
                                key,
                                x,
                                y,
                                width,
                                height,
                                mark_calibrated: calibrated,
                            },
                        )
                        .await?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                MmAnchorsAction::MarkCalibrated { uncalibrated } => {
                    let cur: MmAnchorProfileResult =
                        client.call("mm.get_anchors", &json!({})).await?;
                    let mut prof = cur.profile_json;
                    if let Some(obj) = prof.as_object_mut() {
                        obj.insert("calibrated".into(), Value::Bool(!uncalibrated));
                    }
                    let res: MmAnchorProfileResult = client
                        .call(
                            "mm.save_anchors",
                            &MmAnchorProfileSaveParams { profile_json: prof },
                        )
                        .await?;
                    println!(
                        "MementoMori anchors calibrated={} ({})",
                        res.calibrated, res.config_path
                    );
                }
                MmAnchorsAction::Reset => {
                    let res: MmAnchorProfileResult =
                        client.call("mm.reset_anchors", &json!({})).await?;
                    println!(
                        "Reset MementoMori anchors -> {} (calibrated={})",
                        res.config_path, res.calibrated
                    );
                }
            },
        },
        Commands::Pcr { action } => match action {
            PcrAction::Inspect {
                device,
                image,
                out_overlay,
            } => {
                let res: PcrInspectResult = client
                    .call(
                        "pcr.inspect",
                        &PcrInspectParams {
                            device_uri: device,
                            image_path: image,
                            output_overlay_path: out_overlay,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "PCR TW Inspect [{}] {}x{} | screen={} ({}) | bottom_nav={} | modal_dark={} | calibrated={} | {}ms",
                        res.transport,
                        res.physical_width,
                        res.physical_height,
                        res.screen_state,
                        res.screen_label_zh_tw,
                        res.bottom_nav_visible,
                        res.modal_backdrop_dark,
                        res.anchors_calibrated,
                        res.elapsed_ms
                    );
                    println!(
                        "Active Red Dots ({}): {}",
                        res.active_red_dot_keys.len(),
                        if res.active_red_dot_keys.is_empty() {
                            "none".to_owned()
                        } else {
                            res.active_red_dot_keys.join(", ")
                        }
                    );
                    if let Some(p) = &res.overlay_output_path {
                        println!("Overlay PNG: {p}");
                    }
                }
            }
            PcrAction::Harvest {
                account,
                device,
                tasks,
                live,
                red_dot_only,
                allow_uncalibrated,
                delay_ms,
            } => {
                let res: PcrDailyHarvestResult = client
                    .call(
                        "pcr.daily_harvest",
                        &PcrDailyHarvestParams {
                            account_profile_id: AccountProfileId::new(account),
                            device_uri: device,
                            tasks,
                            dry_run: !live,
                            only_when_red_dot_present: red_dot_only,
                            allow_uncalibrated_live: allow_uncalibrated,
                            step_delay_ms: delay_ms,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "PCR TW Daily Harvest [mode={} | region={}/{} | calibrated={} | screen={}]",
                        if res.dry_run { "DRY-RUN" } else { "LIVE" },
                        res.server_region,
                        res.locale,
                        res.anchors_calibrated,
                        res.initial_screen_label_zh_tw
                    );
                    println!(
                        "Stages: {}/{} completed ({} skipped) | Taps: {}/{} | Jewel Guard Blocks: {} | {}ms",
                        res.completed_stages,
                        res.total_stages,
                        res.skipped_stages,
                        res.total_executed_taps,
                        res.total_planned_taps,
                        res.jewel_guard_blocks,
                        res.elapsed_ms
                    );
                    for st in &res.stages {
                        println!(
                            "  - [{}] {} (taps {}/{}, jewel_blocked={}, disabled_skipped={}) :: {}",
                            st.status,
                            st.title_zh_tw,
                            st.executed_taps,
                            st.planned_taps,
                            st.blocked_jewel_guard_taps,
                            st.skipped_disabled_taps,
                            st.detail
                        );
                    }
                    if let Some(p) = &res.before_overlay_path {
                        println!("Before Overlay PNG: {p}");
                    }
                    if let Some(p) = &res.after_screenshot_path {
                        println!("After Screenshot PNG: {p}");
                    }
                }
            }
            PcrAction::Anchors { action } => match action {
                PcrAnchorsAction::Show => {
                    let res: PcrAnchorProfileResult =
                        client.call("pcr.get_anchors", &json!({})).await?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!(
                            "PCR TW Anchors: {} | {}/{} | server={} | calibrated={} | anchors={} | forbidden_zones={}",
                            res.config_path,
                            res.server_region,
                            res.locale,
                            res.server_name.as_deref().unwrap_or("-"),
                            res.calibrated,
                            res.anchor_count,
                            res.forbidden_zone_count
                        );
                        println!("{}", serde_json::to_string_pretty(&res.profile_json)?);
                    }
                }
                PcrAnchorsAction::Set {
                    key,
                    x,
                    y,
                    width,
                    height,
                    calibrated,
                } => {
                    let res: PcrAnchorProfileResult = client
                        .call(
                            "pcr.set_anchor",
                            &PcrAnchorSetParams {
                                key,
                                x,
                                y,
                                width,
                                height,
                                mark_calibrated: calibrated,
                            },
                        )
                        .await?;
                    println!("{}", serde_json::to_string_pretty(&res)?);
                }
                PcrAnchorsAction::MarkCalibrated { uncalibrated } => {
                    let cur: PcrAnchorProfileResult =
                        client.call("pcr.get_anchors", &json!({})).await?;
                    let mut prof = cur.profile_json;
                    if let Some(obj) = prof.as_object_mut() {
                        obj.insert("calibrated".into(), Value::Bool(!uncalibrated));
                    }
                    let res: PcrAnchorProfileResult = client
                        .call(
                            "pcr.save_anchors",
                            &PcrAnchorProfileSaveParams { profile_json: prof },
                        )
                        .await?;
                    println!(
                        "PCR TW anchors calibrated={} ({})",
                        res.calibrated, res.config_path
                    );
                }
                PcrAnchorsAction::Reset => {
                    let res: PcrAnchorProfileResult =
                        client.call("pcr.reset_anchors", &json!({})).await?;
                    println!(
                        "Reset PCR TW anchors -> {} (calibrated={})",
                        res.config_path, res.calibrated
                    );
                }
            },
        },
        Commands::Toolkit { action } => match action {
            ToolkitAction::Status { device } => {
                let res: ToolkitEnvStatusResult = client
                    .call(
                        "toolkit.env_status",
                        &ToolkitDeviceParams { device_uri: device },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "Device: {} [{} | adb={}] | Android {} ({}) | {} | Locale={} | Proxy={}",
                        res.device_uri,
                        res.emulator_label,
                        res.adb_serial,
                        res.android_version,
                        res.cpu_abi,
                        res.display_size,
                        res.system_locale,
                        res.current_http_proxy
                    );
                    if let Some(gw) = &res.device_gateway_ip {
                        println!("Emulator default gateway: {gw}");
                    }
                    if let Some(ip) = &res.suggested_host_lan_ip {
                        println!("Host LAN IP hint: {ip}:<proxy_port>");
                    }
                    if !res.detected_host_proxies.is_empty() {
                        println!("Detected active host proxies:");
                        for cand in &res.detected_host_proxies {
                            println!("  - {} ({})", cand.host_port, cand.source_label);
                        }
                    }
                    if !res.active_adb_reverse_rules.is_empty() {
                        println!(
                            "Active ADB reverse tunnels: {}",
                            res.active_adb_reverse_rules.join(", ")
                        );
                    }
                    println!(
                        "Summary: GMS={} | PlayStore={} | MementoMori={} | FGO_CN={}",
                        res.gms_ready,
                        res.play_store_installed,
                        res.mementomori_installed,
                        res.fgo_cn_installed
                    );
                    for app in &res.apps {
                        println!(
                            "  - [{}] {} ({}) {}",
                            if app.installed {
                                "INSTALLED"
                            } else {
                                "MISSING  "
                            },
                            app.name,
                            app.package_name,
                            app.version_name.as_deref().unwrap_or("")
                        );
                    }
                }
            }
            ToolkitAction::Presets => {
                let presets: Vec<ToolkitPresetDto> =
                    client.call("toolkit.list_presets", &json!({})).await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&presets)?);
                } else {
                    println!("Toolkit Presets ({}):", presets.len());
                    for p in presets {
                        println!(
                            "  - {} [{} / {}] {} :: {}",
                            p.id, p.category, p.action_kind, p.name, p.description
                        );
                    }
                }
            }
            ToolkitAction::Install {
                source,
                device,
                proxy,
                launch,
            } => {
                let res: ToolkitInstallResult = client
                    .call(
                        "toolkit.install_package",
                        &ToolkitInstallPackageParams {
                            device_uri: device,
                            source,
                            proxy_url: proxy,
                            auto_launch_package: launch,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{} ({}ms)", res.message, res.elapsed_ms);
                    if let Some(sha) = &res.sha256 {
                        println!("SHA-256: {sha}");
                    }
                }
            }
            ToolkitAction::InstallPreset {
                preset_id,
                device,
                proxy,
                no_launch,
            } => {
                let res: ToolkitInstallResult = client
                    .call(
                        "toolkit.install_preset",
                        &ToolkitInstallPresetParams {
                            device_uri: device,
                            preset_id,
                            proxy_url: proxy,
                            auto_launch: !no_launch,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{} ({}ms)", res.message, res.elapsed_ms);
                }
            }
            ToolkitAction::Proxy {
                device,
                set,
                mode,
                port,
                auto,
                all,
                test,
                clear,
            } => {
                if test {
                    let res: ToolkitProxyTestResult = client
                        .call(
                            "toolkit.test_proxy",
                            &ToolkitDeviceParams { device_uri: device },
                        )
                        .await?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!(
                            "[{}] {} ({}) | Proxy={} | HostListening={} | DeviceReachable={}",
                            if res.ok { "OK" } else { "WARN" },
                            res.emulator_label,
                            res.adb_serial,
                            res.current_http_proxy,
                            res.host_proxy_reachable,
                            res.device_proxy_reachable
                        );
                        if !res.active_adb_reverse_rules.is_empty() {
                            println!("ADB Reverse: {}", res.active_adb_reverse_rules.join(", "));
                        }
                        println!("{}", res.detail);
                        println!("{}", res.unity_tun_hint);
                    }
                } else {
                    let effective_mode = if clear {
                        Some("clear".to_owned())
                    } else if auto && mode.is_none() {
                        Some("adb_reverse".to_owned())
                    } else {
                        mode
                    };
                    let proxy_host_port = if clear { None } else { set };
                    let res: ToolkitActionResult = client
                        .call(
                            "toolkit.set_proxy",
                            &ToolkitProxyParams {
                                device_uri: device,
                                proxy_host_port,
                                mode: effective_mode,
                                host_port: port,
                                apply_to_all: all,
                            },
                        )
                        .await?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&res)?);
                    } else {
                        println!("{}", res.message);
                    }
                }
            }
            ToolkitAction::Action { action, device } => {
                let res: ToolkitActionResult = client
                    .call(
                        "toolkit.run_action",
                        &ToolkitActionParams {
                            device_uri: device,
                            action,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!("{}", res.message);
                }
            }
        },
        Commands::PresentBox { account, execute } => {
            let res: FgoPresentBoxPlanResult = client
                .call(
                    "fgo.plan_present_box",
                    &FgoPresentBoxPlanParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".into(),
                        config_override: None,
                        sample_entries: vec![],
                        dry_run: !execute,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "FGO 礼物箱条件领取 ({}): 计划领取={} 跳过={} 空位(从者={}, 礼装={}) 容量护栏触发={}",
                    if res.dry_run { "Dry-Run" } else { "就绪" },
                    res.planned_claim_count,
                    res.skipped_count,
                    res.free_servant_slots,
                    res.free_ce_slots,
                    res.stopped_by_capacity_guard
                );
                for note in &res.safety_notes {
                    println!("  · {note}");
                }
            }
        }
        Commands::FpGacha {
            account,
            current_fp,
            execute,
        } => {
            let res: FgoFpGachaPlanResult = client
                .call(
                    "fgo.plan_fp_gacha",
                    &FgoFpGachaPlanParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".into(),
                        current_fp,
                        daily_free_roll_available: None,
                        config_override: None,
                        dry_run: !execute,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "FGO 友情池连抽流水线 ({}): 锁定={} 计划10连={} 消耗={} FP (余 {}) 满仓清理循环={}",
                    if res.dry_run { "Dry-Run" } else { "就绪" },
                    res.banner_locked_to,
                    res.planned_ten_rolls,
                    res.total_fp_cost,
                    res.remaining_fp_after,
                    res.planned_cleanup_cycles
                );
                for note in &res.safety_notes {
                    println!("  · {note}");
                }
            }
        }
        Commands::Lottery {
            account,
            currency,
            present_box_entries,
            execute,
        } => {
            let res: FgoLotteryPlanResult = client
                .call(
                    "fgo.plan_lottery",
                    &FgoLotteryPlanParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".into(),
                        available_currency: currency,
                        current_present_box_entries: present_box_entries,
                        config_override: None,
                        dry_run: !execute,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "FGO 无限池抽箱 ({}): 第 {}~{} 箱（共 {} 箱 · 消耗 {} 代币 · 预估绿方 {} / FP {} · 礼物箱交接 {}）",
                    if res.dry_run { "Dry-Run" } else { "就绪" },
                    res.start_box,
                    res.end_box,
                    res.planned_boxes,
                    res.total_currency_cost,
                    res.estimated_mana_prisms,
                    res.estimated_friend_points,
                    res.present_box_handoffs
                );
                for note in &res.safety_notes {
                    println!("  · {note}");
                }
            }
        }
        Commands::BattleLoop {
            account,
            current_ap,
            max_ap,
            execute,
        } => {
            let res: FgoBattleLoopPlanResult = client
                .call(
                    "fgo.plan_battle_loop",
                    &FgoBattleLoopPlanParams {
                        account_profile_id: AccountProfileId::new(account),
                        game_id: "game-fgo-cn".into(),
                        current_ap,
                        max_ap_pool: max_ap,
                        config_override: None,
                        dry_run: !execute,
                    },
                )
                .await?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&res)?);
            } else {
                println!(
                    "FGO 周回战斗脚本 ({}): 「{}」{} 轮 · {} Wave / {} 动作 · 总需 {} AP · 预估苹果 {} 颗",
                    if res.dry_run { "Dry-Run" } else { "就绪" },
                    res.script_name,
                    res.planned_runs,
                    res.wave_count,
                    res.total_actions_per_run,
                    res.total_ap_required,
                    res.estimated_apples_needed
                );
                for note in &res.safety_notes {
                    println!("  · {note}");
                }
            }
        }
        Commands::Bundle { action } => match action {
            BundleAction::Export {
                out,
                include_secrets,
            } => {
                let res: ConfigExportBundleResult = client
                    .call(
                        "config.export_bundle",
                        &ConfigExportBundleParams {
                            output_path: out,
                            redact_secrets: !include_secrets,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "已导出配置备份包: {}\n  SHA-256: {}\n  账号={}, 策略={}, 定时={}, 自定义脚本={}, MM锚点={}",
                        res.bundle_path,
                        res.sha256,
                        res.account_count,
                        res.retention_policy_count,
                        res.cron_schedule_count,
                        res.custom_script_count,
                        res.includes_mm_anchors
                    );
                }
            }
            BundleAction::Import {
                path,
                sha256,
                apply,
            } => {
                let res: ConfigImportBundleResult = client
                    .call(
                        "config.import_bundle",
                        &ConfigImportBundleParams {
                            bundle_path: path,
                            dry_run: !apply,
                            expected_sha256: sha256,
                        },
                    )
                    .await?;
                if cli.json {
                    println!("{}", serde_json::to_string_pretty(&res)?);
                } else {
                    println!(
                        "配置备份包{}通过: {}\n  SHA-256: {}\n  账号={}, 策略={}, 定时={}, 自定义脚本={}, MM锚点={}",
                        if res.dry_run { " Dry-Run 校验" } else { "导入" },
                        res.bundle_path,
                        res.sha256,
                        res.accounts_imported,
                        res.retention_policies_imported,
                        res.cron_schedules_imported,
                        res.custom_scripts_imported,
                        res.mm_anchors_imported
                    );
                    for w in &res.warnings {
                        println!("  [WARN] {w}");
                    }
                }
            }
        },
        Commands::PackInfo { .. } => unreachable!("handled before daemon connect"),
    }

    Ok(())
}

/// Bridges newline-delimited JSON-RPC 2.0 on stdin/stdout to `ephemerisd`'s length-prefixed
/// Named Pipe / Unix Domain Socket stream (both responses and server-pushed notifications).
async fn run_stdio_bridge(client: IpcClient) -> anyhow::Result<()> {
    let stream = client.into_stream();
    let (mut ipc_reader, mut ipc_writer) = tokio::io::split(stream);

    let read_task = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Ok(val) = read_frame::<_, Value>(&mut ipc_reader).await {
            if let Ok(mut line) = serde_json::to_string(&val) {
                line.push('\n');
                if stdout.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if stdout.flush().await.is_err() {
                    break;
                }
            }
        }
    });

    let mut stdin_lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = stdin_lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<RpcRequest>(trimmed) {
            Ok(req) => {
                if write_frame(&mut ipc_writer, &req).await.is_err() {
                    break;
                }
            }
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("invalid JSON-RPC request: {err}"),
                    }
                });
                let mut stdout = tokio::io::stdout();
                let _ = stdout.write_all(format!("{}\n", err_resp).as_bytes()).await;
                let _ = stdout.flush().await;
            }
        }
    }

    read_task.abort();
    Ok(())
}

fn run_local_pack_info(path: &str, json_mode: bool) -> anyhow::Result<()> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    use std::io::Read;

    let file = std::fs::File::open(path)?;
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

    let manifest: Value = serde_json::from_slice(
        raw_files
            .get("pack_manifest.json")
            .ok_or_else(|| anyhow::anyhow!("missing pack_manifest.json"))?,
    )?;

    let mut verified_files = 0usize;
    if let Some(sha_map) = manifest["sha256_files"].as_object() {
        for (name, expected_val) in sha_map {
            let expected = expected_val.as_str().unwrap_or("");
            let bytes = raw_files
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("missing file {name}"))?;
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            let digest = hasher.finalize();
            let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            if actual != expected {
                anyhow::bail!("SHA-256 mismatch for {name}: expected {expected}, got {actual}");
            }
            verified_files += 1;
        }
    }

    let catalog: Vec<Value> = serde_json::from_slice(
        raw_files
            .get("catalog.json")
            .ok_or_else(|| anyhow::anyhow!("missing catalog.json"))?,
    )?;
    let servants = catalog
        .iter()
        .filter(|c| c["asset_category"] == "servant")
        .count();
    let ces = catalog
        .iter()
        .filter(|c| c["asset_category"] == "craft_essence")
        .count();
    let hard_protected = catalog
        .iter()
        .filter(|c| c["hard_protected"].as_bool().unwrap_or(false))
        .count();

    let summary = json!({
        "path": path,
        "pack_version": manifest["pack_version"],
        "game_id": manifest["game_id"],
        "built_at_utc": manifest["built_at_utc"],
        "verified_files": verified_files,
        "catalog_count": catalog.len(),
        "servants": servants,
        "craft_essences": ces,
        "hard_protected": hard_protected,
        "feature_count": manifest["feature_count"],
    });

    if json_mode {
        println!("{}", serde_json::to_string_pretty(&summary)?);
    } else {
        println!(
            "Pack OK: {} ({}) | built_at={}",
            summary["pack_version"].as_str().unwrap_or(""),
            summary["game_id"].as_str().unwrap_or(""),
            summary["built_at_utc"].as_str().unwrap_or("")
        );
        println!(
            "SHA-256 verified files: {} | Catalog: {} total ({} servants, {} CEs, {} hard-protected) | Features: {}",
            verified_files,
            catalog.len(),
            servants,
            ces,
            hard_protected,
            summary["feature_count"]
        );
    }
    Ok(())
}

fn build_adb_qr_payload(service_name: &str, password: &str) -> String {
    format!("WIFI:T:ADB;S:{service_name};P:{password};;")
}

fn render_qr_for_dark_terminal(payload: &str) -> anyhow::Result<String> {
    use qrcode::render::unicode;
    let code = qrcode::QrCode::new(payload.as_bytes())?;
    // In qrcode's unicode::Dense1x2: Dark => '█' (foreground), Light => ' ' (background).
    // On dark terminals (black background, white foreground text), standard QR codes need
    // black modules on a white quiet zone, so map dark_color -> Light (' ') and light_color -> Dark ('█').
    Ok(code
        .render::<unicode::Dense1x2>()
        .dark_color(unicode::Dense1x2::Light)
        .light_color(unicode::Dense1x2::Dark)
        .quiet_zone(true)
        .build())
}

async fn run_adb_qr_pair(
    client: &mut IpcClient,
    timeout_secs: u64,
    json_mode: bool,
) -> anyhow::Result<()> {
    use rand::Rng;

    if let Ok(check) = client
        .call::<_, AdbActionResult>("device.adb_mdns_check", &json!({}))
        .await
    {
        if !json_mode && check.message.to_ascii_lowercase().contains("error") {
            println!("Warning: ADB mDNS check reported: {}", check.message);
            println!("Hint: If an emulator started an older adb server on port 5037, run .\\platform-tools\\adb.exe kill-server and retry.");
        }
    }

    let (service_name, password) = {
        let mut rng = rand::thread_rng();
        let suffix: u32 = rng.gen();
        let charset = b"abcdefghjkmnpqrstuvwxyz23456789";
        let pw: String = (0..10)
            .map(|_| charset[rng.gen_range(0..charset.len())] as char)
            .collect();
        (format!("ADB_WIFI_ephemeris_{suffix:08x}"), pw)
    };
    let payload = build_adb_qr_payload(&service_name, &password);

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "status": "waiting_for_scan",
                "service_name": service_name,
                "payload": payload,
                "timeout_secs": timeout_secs,
            }))?
        );
    } else {
        let qr = render_qr_for_dark_terminal(&payload)?;
        println!("============================================================");
        println!("  Android 11+ 无线调试扫码配对（免手输 IP / 端口 / 配对码）");
        println!("============================================================");
        println!("手机操作：开发者选项 -> 无线调试 -> 使用二维码配对设备，扫描下方二维码：\n");
        println!("{qr}");
        println!("正在监听局域网 mDNS 广播（最多等待 {timeout_secs} 秒，按 Ctrl+C 取消）...");
    }

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    let mut paired_address: Option<String> = None;

    while tokio::time::Instant::now() < deadline {
        if let Ok(services) = client.call::<_, Value>("device.adb_mdns", &json!({})).await {
            if let Some(arr) = services.as_array() {
                for svc in arr {
                    let is_pairing = svc["is_pairing"].as_bool().unwrap_or(false);
                    let inst = svc["instance_name"].as_str().unwrap_or("");
                    let addr = svc["address"].as_str().unwrap_or("");
                    if is_pairing
                        && !addr.is_empty()
                        && (inst == service_name || inst.contains(&service_name))
                    {
                        paired_address = Some(addr.to_owned());
                        break;
                    }
                }
            }
        }
        if paired_address.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    let Some(pair_addr) = paired_address else {
        anyhow::bail!(
            "扫码配对超时（{timeout_secs}s 内未收到手机 mDNS 配对广播）。请确认手机与电脑在同一 Wi-Fi，且 Windows 防火墙未拦截 adb.exe；若模拟器占用了旧版 adb，可先执行 .\\platform-tools\\adb.exe kill-server 后重试。"
        );
    };

    if !json_mode {
        println!("检测到手机扫码（{pair_addr}），正在自动完成配对...");
    }
    let pair_res: AdbActionResult = client
        .call(
            "device.adb_pair",
            &AdbPairParams {
                address: pair_addr.clone(),
                code: password,
            },
        )
        .await?;

    if !json_mode {
        println!("{}", pair_res.message);
        println!("配对成功！正在自动发现并连接无线调试端口...");
    }

    let phone_ip = pair_addr.split(':').next().unwrap_or("").to_owned();
    let connect_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut connected_addr: Option<String> = None;

    while tokio::time::Instant::now() < connect_deadline {
        if let Ok(services) = client.call::<_, Value>("device.adb_mdns", &json!({})).await {
            if let Some(arr) = services.as_array() {
                for svc in arr {
                    let is_pairing = svc["is_pairing"].as_bool().unwrap_or(false);
                    let addr = svc["address"].as_str().unwrap_or("");
                    if !is_pairing
                        && !addr.is_empty()
                        && (phone_ip.is_empty() || addr.starts_with(&format!("{phone_ip}:")))
                    {
                        if let Ok(conn_res) = client
                            .call::<_, AdbActionResult>(
                                "device.adb_connect",
                                &AdbConnectParams {
                                    address: addr.to_owned(),
                                },
                            )
                            .await
                        {
                            connected_addr = Some(addr.to_owned());
                            if !json_mode {
                                println!("{}", conn_res.message);
                            }
                            break;
                        }
                    }
                }
            }
        }
        if connected_addr.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "pair_address": pair_addr,
                "pair_message": pair_res.message,
                "connected_address": connected_addr,
            }))?
        );
    } else if let Some(addr) = connected_addr {
        println!("无线连接完成！设备 URI：adb://{addr}");
        println!("运行 .\\ephemeris-cli.exe devices 可查看当前在线设备。");
    } else {
        println!("配对已完成！请运行 .\\ephemeris-cli.exe devices 查看是否已自动连上，或用 .\\ephemeris-cli.exe adb connect <无线调试页面IP:端口> 连接。");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_required_cli_subcommands() {
        assert!(Cli::try_parse_from(["ephemeris-cli", "status"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "devices"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "start",
            "--account",
            "acc-1",
            "--device",
            "mumu12://0",
            "--task",
            "fgo-inventory-scanner",
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "stop", "sess-123"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "panic-stop", "--reason", "F12"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "assets",
            "rebuild",
            "--game",
            "game-fgo-cn"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "adb",
            "pair",
            "192.168.1.42:37891",
            "123456"
        ])
        .is_ok());
        assert!(
            Cli::try_parse_from(["ephemeris-cli", "adb", "connect", "192.168.1.42:5555"]).is_ok()
        );
        assert!(Cli::try_parse_from(["ephemeris-cli", "adb", "disconnect"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "adb",
            "tcpip",
            "--serial",
            "d17e9989",
            "--port",
            "5555"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "adb", "scan"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "adb", "qr-pair"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "capture",
            "--device",
            "mumu12://0",
            "--out",
            "frame.png"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "inspect",
            "--device",
            "mumu12://0",
            "--out-overlay",
            "overlay.png"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "pack-info", "fgo-cn.ephpack"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "scan",
            "--account",
            "acc-main",
            "--device",
            "mumu12://0",
            "--scroll",
            "--max-pages",
            "20",
            "--out-csv",
            "box.csv",
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "export",
            "--account",
            "acc-main",
            "--out-json",
            "box.json",
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "stdio-bridge"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "process", "list"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "process",
            "stop-all",
            "--stop-adb",
            "--force"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "process", "adb-kill"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "duplicates",
            "--account",
            "acc-main",
            "--servant-keep",
            "5",
            "--out-csv",
            "dup.csv",
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "auto-lock",
            "--device",
            "mumu12://0",
            "--max-locks",
            "20",
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "lock-audit",
            "--device",
            "mumu12://0",
            "--category",
            "command_code",
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "script", "list"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "script",
            "run",
            "fgo-cn-full-audit",
            "--account",
            "acc-main",
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "account", "list"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "plan", "--account", "acc-main"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "notify-test"]).is_ok());
        assert!(
            Cli::try_parse_from(["ephemeris-cli", "mm", "inspect", "--device", "mumu12://0"])
                .is_ok()
        );
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "mm",
            "harvest",
            "--device",
            "mumu12://0",
            "--task",
            "auto_battle_claim"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "mm", "anchors", "show"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "toolkit",
            "status",
            "--device",
            "mumu12://0"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "toolkit", "presets"]).is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "toolkit",
            "install-preset",
            "qooapp",
            "--device",
            "mumu12://0"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "toolkit",
            "proxy",
            "--device",
            "mumu12://0",
            "--auto",
            "--all"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "toolkit",
            "proxy",
            "--device",
            "ldplayer9://0",
            "--test"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "toolkit",
            "proxy",
            "--device",
            "mumu12://0",
            "--set",
            "192.168.1.10:7890"
        ])
        .is_ok());
        assert!(
            Cli::try_parse_from(["ephemeris-cli", "present-box", "--account", "acc-main"]).is_ok()
        );
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "fp-gacha",
            "--account",
            "acc-main",
            "--current-fp",
            "200000"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "lottery",
            "--account",
            "acc-main",
            "--currency",
            "12000"
        ])
        .is_ok());
        assert!(Cli::try_parse_from([
            "ephemeris-cli",
            "battle-loop",
            "--account",
            "acc-main",
            "--current-ap",
            "140"
        ])
        .is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "bundle", "export"]).is_ok());
        assert!(Cli::try_parse_from(["ephemeris-cli", "bundle", "import", "b.json"]).is_ok());
        let qr = render_qr_for_dark_terminal(&build_adb_qr_payload("ADB_WIFI_test", "abc1234567"))
            .unwrap();
        // Top row is quiet zone -> must be white foreground blocks ('█') on dark terminals
        assert!(qr.starts_with('\u{2588}'));
    }
}
