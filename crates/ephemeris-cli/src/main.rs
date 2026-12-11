//! Ephemeris CLI (`ephemeris-cli`, `T1-12`):
//! `status` / `devices` / `start` / `stop` / `panic-stop` / `assets rebuild`

use clap::{Parser, Subcommand};
use core_ipc::{
    AdbActionResult, AdbConnectParams, AdbDisconnectParams, AdbPairParams, AdbTcpipParams,
    AssetsSyncParams, AssetsSyncResult, DaemonPingResult, IpcClient, IpcEndpoint,
    PanicStopAllParams, PanicStopAllResult, PluginTaskSpec, SessionIdParams, SessionStartParams,
    SessionSummary,
};
use ephemeris_plugin_sdk::{AccountProfileId, SessionId};
use serde_json::{json, Value};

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
        let qr = render_qr_for_dark_terminal(&build_adb_qr_payload("ADB_WIFI_test", "abc1234567"))
            .unwrap();
        // Top row is quiet zone -> must be white foreground blocks ('█') on dark terminals
        assert!(qr.starts_with('\u{2588}'));
    }
}
