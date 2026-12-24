//! Android / MuMu 12 Environment Toolkit (`toolkit.*`).
//!
//! Provides safe, official-channel one-click environment helpers over bundled `adb`:
//! - Device & GMS / store / game installation status diagnostics (`inspect_device_env`)
//! - Smart `.apk` + `.xapk` / `.apks` / `.apkm` split-APK & OBB installer (`install_package`)
//! - Curated official-source presets (MuMu Google Installer, QooApp, APKPure, F-Droid,
//!   Google Play MementoMori deep link, MementoMori XAPK) with proxy support & ZIP magic checks
//! - One-click emulator HTTP proxy configuration, 1920x1080 display helper, locale settings & app launcher

use crate::runtime_log::{log_info, log_warn};
use anyhow::{Context, Result};
use core_hal::{
    parse_resumed_packages, resolve_device_adb_serial, run_adb_command, MuMu12Enumerator,
};
use core_ipc::{
    RpcNotification, ToolkitActionParams, ToolkitActionResult, ToolkitAppStatusDto,
    ToolkitDeviceParams, ToolkitEnvStatusResult, ToolkitHostProcessProxyParams,
    ToolkitHostProcessProxyResult, ToolkitHostProxyCandidateDto, ToolkitInstallPackageParams,
    ToolkitInstallPresetParams, ToolkitInstallResult, ToolkitPresetDto, ToolkitProgressEvent,
    ToolkitProxyParams, ToolkitProxyTestResult, ToolkitRootTproxyParams, ToolkitRootTproxyResult,
    ToolkitStageStepDto, ToolkitVpnAppProxyParams, ToolkitVpnAppProxyResult,
};
use core_ledger::now_epoch_ms;
use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";
const GZIP_MAGIC: &[u8; 2] = &[0x1f, 0x8b];
const ELF_MAGIC: &[u8; 4] = b"\x7fELF";

const SING_BOX_VERSION: &str = "1.14.11";
const SOCKSDROID_PACKAGE: &str = "net.typeblog.socks";
const SUPERPROXY_PACKAGE: &str = "com.scheler.superproxy";
const SING_BOX_REMOTE_BIN: &str = "/data/local/tmp/ephemeris_singbox";
const SING_BOX_REMOTE_CFG: &str = "/data/local/tmp/ephemeris_tproxy.json";
const SING_BOX_REMOTE_LOG: &str = "/data/local/tmp/ephemeris_singbox.log";
const SING_BOX_REMOTE_PID: &str = "/data/local/tmp/ephemeris_singbox.pid";
const SING_BOX_REMOTE_STATE: &str = "/data/local/tmp/ephemeris_tproxy.state";
const TPROXY_REMOTE_UP_SH: &str = "/data/local/tmp/ephemeris_tproxy_up.sh";
const TPROXY_REMOTE_DOWN_SH: &str = "/data/local/tmp/ephemeris_tproxy_down.sh";
const TPROXY_IPTABLES_CHAIN: &str = "EPHEMERIS_TPROXY";
const TPROXY_REDIRECT_PORT: u16 = 12345;
const TPROXY_DNS_PORT: u16 = 1053;

const TPROXY_MM_GMS_PACKAGES: &[&str] = &[
    "jp.boi.mementomori.android",
    "com.google.android.gms",
    "com.google.android.gsf",
    "com.android.vending",
    "com.qooapp.qoohelper",
    "com.apkpure.aegon",
];

const SOCKSDROID_BYPASS_CN_PACKAGES: &[&str] = &["com.bilibili.fgo", "com.bilibili.fatego"];
const SOCKSDROID_REMOTE_PREF_TMP: &str = "/data/local/tmp/ephemeris_socksdroid_profile.xml";
const SOCKSDROID_REMOTE_APPLY_SH: &str = "/data/local/tmp/ephemeris_socksdroid_apply.sh";

const DEFAULT_EMULATOR_PROCESSES: &[&str] = &[
    "MuMuVMMHeadless.exe",
    "MuMuNxDevice.exe",
    "MuMuNxMain.exe",
    "MuMuPlayer.exe",
    "MuMuManager.exe",
    "NemuHeadless.exe",
    "NemuPlayer.exe",
    "NemuService.exe",
    "Ld9BoxHeadless.exe",
    "dnplayer.exe",
    "HD-Player.exe",
    "BstkSVC.exe",
];

/// Emits real-time `event.toolkit_progress` notifications over the daemon broadcast channel.
pub struct ToolkitProgressReporter<'a> {
    events_tx: Option<&'a broadcast::Sender<RpcNotification>>,
    task_label: String,
    device_uri: String,
    steps: Vec<(&'static str, &'static str)>,
    current_idx: usize,
}

impl<'a> ToolkitProgressReporter<'a> {
    pub fn new(
        events_tx: Option<&'a broadcast::Sender<RpcNotification>>,
        task_label: impl Into<String>,
        device_uri: impl Into<String>,
        steps: Vec<(&'static str, &'static str)>,
    ) -> Self {
        Self {
            events_tx,
            task_label: task_label.into(),
            device_uri: device_uri.into(),
            steps,
            current_idx: 0,
        }
    }

    fn build_steps(&self, active_idx: usize, status: &str) -> Vec<ToolkitStageStepDto> {
        self.steps
            .iter()
            .enumerate()
            .map(|(i, (key, label))| {
                let state = if status == "done" {
                    "done"
                } else if status == "failed" {
                    if i < active_idx {
                        "done"
                    } else if i == active_idx {
                        "failed"
                    } else {
                        "pending"
                    }
                } else if i < active_idx {
                    "done"
                } else if i == active_idx {
                    "active"
                } else {
                    "pending"
                };
                ToolkitStageStepDto {
                    key: (*key).to_owned(),
                    label: (*label).to_owned(),
                    state: state.to_owned(),
                }
            })
            .collect()
    }

    fn emit_raw(
        &mut self,
        idx: usize,
        overall_progress: f32,
        stage_progress: Option<f32>,
        detail: impl Into<String>,
        bytes: Option<(u64, Option<u64>)>,
        status: &str,
    ) {
        let clamped_idx = idx.min(self.steps.len().saturating_sub(1));
        self.current_idx = clamped_idx;
        let (stage_key, stage_label) = self
            .steps
            .get(clamped_idx)
            .copied()
            .unwrap_or(("working", "執行中"));
        let total = self.steps.len().max(1) as u32;
        let stage_index = (clamped_idx + 1).min(total as usize) as u32;
        let stage_title = format!("{stage_index}/{total} {stage_label}");

        let event = ToolkitProgressEvent {
            task_label: self.task_label.clone(),
            device_uri: self.device_uri.clone(),
            stage: stage_key.to_owned(),
            stage_title,
            stage_index,
            total_stages: total,
            overall_progress: overall_progress.clamp(0.0, 1.0),
            stage_progress: stage_progress.map(|p| p.clamp(0.0, 1.0)),
            detail: detail.into(),
            bytes_downloaded: bytes.map(|(d, _)| d),
            bytes_total: bytes.and_then(|(_, t)| t),
            status: status.to_owned(),
            steps: self.build_steps(clamped_idx, status),
            updated_at_ms: now_epoch_ms(),
        };

        if let Some(tx) = self.events_tx {
            if let Ok(val) = serde_json::to_value(&event) {
                let _ = tx.send(RpcNotification::new("event.toolkit_progress", val));
            }
        }
    }

    pub fn stage(
        &mut self,
        stage_key: &str,
        overall_progress: f32,
        stage_progress: Option<f32>,
        detail: impl Into<String>,
        bytes: Option<(u64, Option<u64>)>,
    ) {
        let idx = self
            .steps
            .iter()
            .position(|(k, _)| *k == stage_key)
            .unwrap_or(self.current_idx);
        self.emit_raw(
            idx,
            overall_progress,
            stage_progress,
            detail,
            bytes,
            "running",
        );
    }

    pub fn done(&mut self, detail: impl Into<String>) {
        let last = self.steps.len().saturating_sub(1);
        self.emit_raw(last, 1.0, Some(1.0), detail, None, "done");
    }

    pub fn failed(&mut self, detail: impl Into<String>) {
        let idx = self.current_idx;
        let total = self.steps.len().max(1) as f32;
        let approx = ((idx as f32) / total).clamp(0.05, 0.95);
        self.emit_raw(idx, approx, None, detail, None, "failed");
    }
}

fn preset_post_install_hint(preset_id: &str) -> &'static str {
    match preset_id {
        "qooapp" => "QooApp 已安裝就緒！請在模擬器開啟 QooApp，搜尋「MementoMori」並點安裝（會自動處理拆分包）。",
        "apkpure" => "APKPure 已安裝就緒！可在模擬器內打開搜尋並安裝 MementoMori。",
        "fdroid" => "F-Droid 已安裝就緒！可於 F-Droid 內搜尋安裝 Aurora Store 以免登入下載 Play 商店正版包。",
        "socksdroid" => "SocksDroid 已安裝就緒！搭配上方「ADB 反向隧道」，在 SocksDroid 填入 127.0.0.1 與宿主機代理端口並開啟開關，免開宿主機 TUN 即可讓 MementoMori 穩定走代理。",
        "mementomori_xapk" => "《MementoMori》已安裝就緒！建議先點擊上方「打開語言設定」切換繁體中文並確認為 1920x1080 橫屏。",
        _ => "操作已完成！請查看模擬器畫面並依指引繼續。",
    }
}

/// Finds a compatible built-in/official Google installer package (e.g. MuMu/NetEase/KK),
/// explicitly excluding legacy `com.goplaycn.googleinstall` which crashes on MuMu 12 Android 12.
pub fn find_official_google_installer_pkg(installed: &HashSet<String>) -> Option<String> {
    let mut candidates: Vec<&String> = installed
        .iter()
        .filter(|pkg| {
            let lower = pkg.to_ascii_lowercase();
            lower != "com.goplaycn.googleinstall"
                && lower.contains("google")
                && (lower.contains("install") || lower.contains("helper") || lower.contains("gms"))
                && (lower.contains("mumu") || lower.contains("netease") || lower.contains("kk"))
        })
        .collect();
    candidates.sort();
    candidates.first().map(|s| (*s).clone())
}

struct TrackedAppMeta {
    id: &'static str,
    name: &'static str,
    package_name: &'static str,
    category: &'static str,
}

const TRACKED_APPS: &[TrackedAppMeta] = &[
    TrackedAppMeta {
        id: "gsf",
        name: "Google 服務框架 (GSF)",
        package_name: "com.google.android.gsf",
        category: "gms",
    },
    TrackedAppMeta {
        id: "gms",
        name: "Google Play 服務 (GMS)",
        package_name: "com.google.android.gms",
        category: "gms",
    },
    TrackedAppMeta {
        id: "play_store",
        name: "Google Play 商店",
        package_name: "com.android.vending",
        category: "gms",
    },
    TrackedAppMeta {
        id: "mumu_store",
        name: "MuMu 遊戲中心 / 應用中心",
        package_name: "com.mumu.store",
        category: "installer",
    },
    TrackedAppMeta {
        id: "go_google_installer",
        name: "Go 谷歌安裝器（舊版不建議，Android 12 易閃退）",
        package_name: "com.goplaycn.googleinstall",
        category: "installer",
    },
    TrackedAppMeta {
        id: "qooapp",
        name: "QooApp",
        package_name: "com.qooapp.qoohelper",
        category: "store",
    },
    TrackedAppMeta {
        id: "apkpure",
        name: "APKPure",
        package_name: "com.apkpure.aegon",
        category: "store",
    },
    TrackedAppMeta {
        id: "fdroid",
        name: "F-Droid（開源市場，可裝 Aurora Store）",
        package_name: "org.fdroid.fdroid",
        category: "store",
    },
    TrackedAppMeta {
        id: "socksdroid",
        name: "SocksDroid（免 Root 輕量透明代理）",
        package_name: SOCKSDROID_PACKAGE,
        category: "proxy",
    },
    TrackedAppMeta {
        id: "superproxy",
        name: "SuperProxy（輕量透明代理）",
        package_name: SUPERPROXY_PACKAGE,
        category: "proxy",
    },
    TrackedAppMeta {
        id: "mementomori",
        name: "MementoMori（國際服）",
        package_name: "jp.boi.mementomori.android",
        category: "game",
    },
    TrackedAppMeta {
        id: "fgo_cn",
        name: "FGO 國服 (Bilibili)",
        package_name: "com.bilibili.fgo",
        category: "game",
    },
];

/// Returns the curated official-channel toolkit presets for MuMu 12 / Android setup.
pub fn list_toolkit_presets() -> Vec<ToolkitPresetDto> {
    vec![
        ToolkitPresetDto {
            id: "mumu_google_installer".into(),
            name: "安裝谷歌三件套（MuMu 官方安全引導）".into(),
            category: "gms".into(),
            package_name: "com.google.android.gms".into(),
            description:
                "檢測谷歌框架狀態；若尚未安裝則優先喚起 MuMu 官方谷歌安裝器或直接打開「MuMu 遊戲中心」（頂部搜「谷歌安裝器」一鍵裝三件套並重啟桌面，不裝會閃退的第三方舊包）。"
                    .into(),
            action_kind: "device_action".into(),
            download_url: None,
            official_page_url: Some("https://mumu.163.com".into()),
            requires_proxy_hint: false,
        },
        ToolkitPresetDto {
            id: "qooapp".into(),
            name: "一鍵安裝 QooApp（日韓台服手遊市場）".into(),
            category: "store".into(),
            package_name: "com.qooapp.qoohelper".into(),
            description:
                "從 QooApp 官方 APK 直鏈（自動跟隨動態跳轉）下載安裝，免切 Google Play 區服即可直接搜裝並更新 MementoMori（自動處理 XAPK）。"
                    .into(),
            action_kind: "download_install".into(),
            download_url: Some("https://d.qoo-apk.com/QooApp.apk".into()),
            official_page_url: Some("https://apps.qoo-app.com/dl".into()),
            requires_proxy_hint: true,
        },
        ToolkitPresetDto {
            id: "apkpure".into(),
            name: "一鍵安裝 APKPure 官方客戶端".into(),
            category: "store".into(),
            package_name: "com.apkpure.aegon".into(),
            description: "下載安裝 APKPure 客戶端，支援直接搜尋並安裝 MementoMori XAPK 拆分包。"
                .into(),
            action_kind: "download_install".into(),
            download_url: Some(
                "https://d.apkpure.com/b/APK/com.apkpure.aegon?version=latest".into(),
            ),
            official_page_url: Some("https://apkpure.com/apkpure/com.apkpure.aegon".into()),
            requires_proxy_hint: true,
        },
        ToolkitPresetDto {
            id: "fdroid".into(),
            name: "一鍵安裝 F-Droid（開源市場）".into(),
            category: "store".into(),
            package_name: "org.fdroid.fdroid".into(),
            description:
                "從 F-Droid 官網直下安裝（零驗證碼、極穩定），內建可安裝 Aurora Store 免登入拉取 Play 商店正版包。"
                    .into(),
            action_kind: "download_install".into(),
            download_url: Some("https://f-droid.org/F-Droid.apk".into()),
            official_page_url: Some("https://f-droid.org".into()),
            requires_proxy_hint: false,
        },
        ToolkitPresetDto {
            id: "socksdroid".into(),
            name: "一鍵安裝 SocksDroid（免宿主機 TUN · 輕量透明代理）".into(),
            category: "proxy".into(),
            package_name: SOCKSDROID_PACKAGE.into(),
            description:
                "開源輕量 Android SOCKS5 VPN 轉發工具（~790KB）。搭配「ADB 反向隧道」填入 127.0.0.1:<端口>，無需開啟 Windows 全局 TUN，也不影響宿主機其他軟體流量，可分應用僅代理 MementoMori 與 Google Play。"
                    .into(),
            action_kind: "download_install".into(),
            download_url: Some(
                "https://github.com/bndeff/socksdroid/releases/download/1.0.4/socksdroid-1.0.4.apk"
                    .into(),
            ),
            official_page_url: Some("https://github.com/bndeff/socksdroid/releases".into()),
            requires_proxy_hint: true,
        },
        ToolkitPresetDto {
            id: "mementomori_play_store".into(),
            name: "跳轉 Google Play 安裝 MementoMori".into(),
            category: "game".into(),
            package_name: "jp.boi.mementomori.android".into(),
            description:
                "直接呼叫模擬器 Google Play 商店跳轉至《MementoMori》官方頁面（需先安裝谷歌三件套）。"
                    .into(),
            action_kind: "device_action".into(),
            download_url: None,
            official_page_url: Some(
                "https://play.google.com/store/apps/details?id=jp.boi.mementomori.android".into(),
            ),
            requires_proxy_hint: true,
        },
        ToolkitPresetDto {
            id: "mementomori_xapk".into(),
            name: "一鍵下載並拆包安裝 MementoMori (.xapk)".into(),
            category: "game".into(),
            package_name: "jp.boi.mementomori.android".into(),
            description:
                "下載《MementoMori》XAPK 並自動拆包執行 adb install-multiple + OBB 推送（若遇下載站反爬攔截，請於瀏覽器下載 .xapk 後直接貼到本地安裝欄一鍵裝入）。"
                    .into(),
            action_kind: "download_install".into(),
            download_url: Some(
                "https://d.apkpure.com/b/XAPK/jp.boi.mementomori.android?version=latest".into(),
            ),
            official_page_url: Some(
                "https://apkpure.com/mementomori-afkrpg/jp.boi.mementomori.android".into(),
            ),
            requires_proxy_hint: true,
        },
    ]
}

/// Parses `adb shell pm list packages` output into a set of installed package IDs.
pub fn parse_installed_packages(stdout: &str) -> HashSet<String> {
    stdout
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            trimmed
                .strip_prefix("package:")
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty())
        })
        .collect()
}

/// Parses `versionName=...` out of `adb shell dumpsys package <pkg>`.
pub fn parse_dumpsys_version_name(stdout: &str) -> Option<String> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("versionName=") {
            let ver = rest.split_whitespace().next().unwrap_or("").trim();
            if !ver.is_empty() {
                return Some(ver.to_owned());
            }
        }
    }
    None
}

/// Best-effort discovery of the host machine's non-loopback LAN IPv4 address for emulator proxy hints.
pub fn detect_host_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    // UDP connect does not transmit packets; it simply asks the OS routing table for outbound IP.
    sock.connect("8.8.8.8:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip.to_string())
    }
}

/// Validates an Android `host:port` proxy string (rejects whitespace/shell metacharacters).
pub fn validate_proxy_host_port(raw: &str) -> Result<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_start_matches("socks5://")
        .trim_start_matches("socks5h://")
        .trim_end_matches('/');
    let Some((host, port_str)) = trimmed.rsplit_once(':') else {
        anyhow::bail!(
            "代理格式應為 `主機:端口`（例如 127.0.0.1:7890、192.168.1.10:7890 或 10.0.2.2:7890）"
        );
    };
    let port: u16 = port_str
        .parse()
        .map_err(|_| anyhow::anyhow!("代理端口無效：`{port_str}`"))?;
    if port == 0 {
        anyhow::bail!("代理端口不可為 0");
    }
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !host_ok {
        anyhow::bail!("代理主機名稱含非法字元：`{host}`");
    }
    Ok(format!("{host}:{port}"))
}

/// Parses either a bare port (`"7890"`) or `host:port` (optional URL scheme) into `(Option<host>, port)`.
pub fn parse_proxy_host_or_port(raw: &str) -> Result<(Option<String>, u16)> {
    let trimmed = raw
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_start_matches("socks5://")
        .trim_start_matches("socks5h://")
        .trim_end_matches('/');
    if trimmed.is_empty() {
        anyhow::bail!("代理地址不可為空");
    }
    if let Ok(port) = trimmed.parse::<u16>() {
        if port == 0 {
            anyhow::bail!("代理端口不可為 0");
        }
        return Ok((None, port));
    }
    let validated = validate_proxy_host_port(trimmed)?;
    let (host, port_str) = validated
        .rsplit_once(':')
        .expect("validate_proxy_host_port guarantees host:port");
    let port: u16 = port_str.parse()?;
    Ok((Some(host.to_owned()), port))
}

/// Classifies emulator brand or physical Android device from URI and `getprop` fields.
pub fn detect_emulator_kind(
    device_uri: &str,
    manufacturer: &str,
    model: &str,
    brand: &str,
    hardware: &str,
) -> (&'static str, &'static str) {
    let uri = device_uri.to_ascii_lowercase();
    let combined = format!("{manufacturer} {model} {brand} {hardware}").to_ascii_lowercase();
    if uri.starts_with("mumu")
        || combined.contains("mumu")
        || combined.contains("netease")
        || combined.contains("nemux")
    {
        ("mumu12", "MuMu 模擬器 12")
    } else if uri.starts_with("ldplayer")
        || combined.contains("ldplayer")
        || combined.contains("changzhi")
        || combined.contains("leidian")
    {
        ("ldplayer9", "雷電模擬器 9")
    } else if combined.contains("bluestacks") || combined.contains("bst") {
        ("bluestacks", "BlueStacks 藍疊模擬器")
    } else if combined.contains("nox") || combined.contains("bignox") {
        ("nox", "夜神模擬器 (Nox)")
    } else if combined.contains("memu") || combined.contains("microvirt") {
        ("memu", "逍遙模擬器 (MEmu)")
    } else if combined.contains("genymotion") || combined.contains("vbox") {
        ("genymotion", "Genymotion 模擬器")
    } else if combined.contains("ranchu")
        || combined.contains("goldfish")
        || combined.contains("sdk_gphone")
        || combined.contains("emulator")
    {
        ("avd", "Android 官方模擬器 (AVD)")
    } else {
        ("physical_android", "實體 Android 裝置 / 通用 ADB")
    }
}

/// Parses default IPv4 gateway from `adb shell ip route` output.
pub fn parse_android_default_gateway(ip_route_stdout: &str) -> Option<String> {
    for line in ip_route_stdout.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.first().copied() == Some("default") {
            if let Some(pos) = tokens.iter().position(|&t| t == "via") {
                if let Some(ip) = tokens.get(pos + 1) {
                    if ip.split('.').count() == 4
                        && ip.split('.').all(|seg| seg.parse::<u8>().is_ok())
                    {
                        return Some((*ip).to_owned());
                    }
                }
            }
        }
    }
    None
}

/// Parses `adb -s <serial> reverse --list` output into human-readable `tcp:<emu> -> tcp:<host>` strings.
pub fn parse_adb_reverse_list(stdout: &str) -> Vec<String> {
    let mut rules = Vec::new();
    for line in stdout.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 3 && cols[1].starts_with("tcp:") && cols[2].starts_with("tcp:") {
            rules.push(format!("{} -> {}", cols[1], cols[2]));
        }
    }
    rules
}

/// Parses `reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings"` output
/// for an enabled Windows system HTTP proxy.
pub fn parse_windows_registry_proxy(reg_stdout: &str) -> Option<(String, u16)> {
    let mut enabled = false;
    let mut server_raw: Option<String> = None;
    for line in reg_stdout.lines() {
        let trimmed = line.trim();
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 3 && parts[0].eq_ignore_ascii_case("ProxyEnable") {
            let val = parts.last().copied().unwrap_or("");
            enabled = val == "0x1" || val == "1";
        } else if parts.len() >= 3 && parts[0].eq_ignore_ascii_case("ProxyServer") {
            let val = parts[2..].join(" ");
            if !val.trim().is_empty() {
                server_raw = Some(val);
            }
        }
    }
    if !enabled {
        return None;
    }
    let raw = server_raw?;
    // Handle both `127.0.0.1:7897` and `http=127.0.0.1:7890;https=127.0.0.1:7890`
    let mut candidate = raw.trim();
    if candidate.contains('=') {
        candidate = raw
            .split(';')
            .find_map(|seg| {
                seg.trim()
                    .strip_prefix("https=")
                    .or_else(|| seg.trim().strip_prefix("http="))
            })
            .unwrap_or(candidate);
    }
    let validated = validate_proxy_host_port(candidate).ok()?;
    let (h, p) = validated.rsplit_once(':')?;
    let port: u16 = p.parse().ok()?;
    Some((h.to_owned(), port))
}

fn is_local_tcp_port_listening(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok()
}

/// Best-effort discovery of active host proxy listeners (Windows system proxy, env vars, and
/// common Clash/Mihomo/v2rayN/Sing-box/Shadowsocks local ports).
pub fn detect_host_proxies() -> Vec<ToolkitHostProxyCandidateDto> {
    let mut out: Vec<ToolkitHostProxyCandidateDto> = Vec::new();
    let mut seen_ports: HashSet<u16> = HashSet::new();

    let mut push_candidate = |host: &str, port: u16, label: &str, check_listen: bool| {
        if port == 0 || !seen_ports.insert(port) {
            return;
        }
        let listening = if check_listen {
            is_local_tcp_port_listening(port)
        } else {
            true
        };
        if listening {
            out.push(ToolkitHostProxyCandidateDto {
                host_port: format!("{host}:{port}"),
                port,
                source_label: label.to_owned(),
                listening,
            });
        }
    };

    // 1. Windows system proxy registry (highest priority on Windows hosts)
    #[cfg(windows)]
    {
        if let Ok(output) = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            ])
            .output()
        {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                if let Some((h, p)) = parse_windows_registry_proxy(&stdout) {
                    push_candidate(&h, p, "Windows 系統代理", true);
                }
            }
        }
    }

    // 2. Environment variables (`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`)
    for var in [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
    ] {
        if let Ok(val) = std::env::var(var) {
            if let Ok((Some(h), p)) = parse_proxy_host_or_port(&val) {
                push_candidate(&h, p, &format!("環境變數 {var}"), true);
            }
        }
    }

    // 3. Probe common local proxy ports (Clash / Mihomo / v2rayN / Sing-box / Shadowsocks)
    const COMMON_PORTS: &[(u16, &str)] = &[
        (7897, "Clash Verge / Mihomo"),
        (7890, "Clash / Mihomo 預設"),
        (10809, "v2rayN HTTP"),
        (10808, "v2rayN Mixed/SOCKS"),
        (2080, "Sing-box / NekoRay"),
        (2081, "NekoRay / Sing-box"),
        (1080, "Shadowsocks / 通用代理"),
        (8118, "Privoxy / HTTP 代理"),
        (8888, "本地代理 (8888)"),
        (8080, "本地代理 (8080)"),
    ];
    for &(port, label) in COMMON_PORTS {
        if !seen_ports.contains(&port) && is_local_tcp_port_listening(port) {
            seen_ports.insert(port);
            out.push(ToolkitHostProxyCandidateDto {
                host_port: format!("127.0.0.1:{port}"),
                port,
                source_label: label.to_owned(),
                listening: true,
            });
        }
    }

    out
}

async fn query_device_emulator_identity(
    serial: &str,
    device_uri: &str,
    timeout: Duration,
) -> (&'static str, &'static str) {
    let mfg = run_adb_command(
        None,
        &["-s", serial, "shell", "getprop", "ro.product.manufacturer"],
        timeout,
    )
    .await
    .unwrap_or_default();
    let model = run_adb_command(
        None,
        &["-s", serial, "shell", "getprop", "ro.product.model"],
        timeout,
    )
    .await
    .unwrap_or_default();
    let brand = run_adb_command(
        None,
        &["-s", serial, "shell", "getprop", "ro.product.brand"],
        timeout,
    )
    .await
    .unwrap_or_default();
    let hw = run_adb_command(
        None,
        &["-s", serial, "shell", "getprop", "ro.hardware"],
        timeout,
    )
    .await
    .unwrap_or_default();
    detect_emulator_kind(
        device_uri,
        mfg.trim(),
        model.trim(),
        brand.trim(),
        hw.trim(),
    )
}

async fn query_device_gateway_ip(serial: &str, timeout: Duration) -> Option<String> {
    let out = run_adb_command(
        None,
        &["-s", serial, "shell", "ip", "route", "show", "default"],
        timeout,
    )
    .await
    .ok()
    .unwrap_or_default();
    if let Some(ip) = parse_android_default_gateway(&out) {
        return Some(ip);
    }
    let out2 = run_adb_command(None, &["-s", serial, "shell", "ip", "route"], timeout)
        .await
        .ok()
        .unwrap_or_default();
    parse_android_default_gateway(&out2)
}

async fn query_active_adb_reverse_rules(serial: &str, timeout: Duration) -> Vec<String> {
    run_adb_command(None, &["-s", serial, "reverse", "--list"], timeout)
        .await
        .ok()
        .map(|s| parse_adb_reverse_list(&s))
        .unwrap_or_default()
}

/// Lists all currently online ADB device serials (`adb devices`).
async fn list_all_online_adb_serials() -> Vec<String> {
    let out = run_adb_command(None, &["devices"], Duration::from_secs(6))
        .await
        .unwrap_or_default();
    out.lines()
        .skip(1)
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let serial = it.next()?;
            let state = it.next()?;
            (state == "device").then(|| serial.to_owned())
        })
        .collect()
}

fn is_loopback_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    lower == "127.0.0.1" || lower == "localhost" || lower == "::1" || lower == "0.0.0.0"
}

fn unity_game_proxy_guidance(emulator_label: &str, reverse_port: Option<u16>) -> String {
    if let Some(port) = reverse_port {
        format!(
            "提示（針對 MementoMori 等 Unity/gRPC 遊戲）：已為 {emulator_label} 建立通用 ADB 反向隧道（模擬器內 127.0.0.1:{port} 直通宿主機代理，免開 Allow LAN）。Google Play / QooApp / 瀏覽器已立即生效；若 MementoMori 登入仍提示網路錯誤（Unity 部分連線不讀系統 HTTP 代理），推薦在宿主機代理開啟「TUN 模式（虛擬網卡）」即可透明接管全部模擬器流量，或在模擬器內代理工具（如 SuperProxy / Clash Meta）填入 127.0.0.1:{port}。"
        )
    } else {
        format!(
            "提示（針對 MementoMori 等 Unity/gRPC 遊戲）：已為 {emulator_label} 套用系統 HTTP 代理。若 Google Play 已可連線但 MementoMori 登入仍報錯，建議在宿主機代理一鍵開啟「TUN 模式（虛擬網卡）」，或改用本工具「ADB 反向隧道」模式以繞過防火牆與 Allow LAN 限制。"
        )
    }
}

/// Inspects a connected MuMu 12 / LDPlayer 9 / Android device's GMS, app store, game, proxy,
/// locale, and display status over ADB.
pub async fn inspect_device_env(params: &ToolkitDeviceParams) -> Result<ToolkitEnvStatusResult> {
    let serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;

    let timeout = Duration::from_secs(10);
    let pkgs_raw = run_adb_command(
        None,
        &["-s", &serial, "shell", "pm", "list", "packages"],
        timeout,
    )
    .await
    .with_context(|| format!("無法在 {serial} 上查詢已安裝套件（請確認模擬器已啟動）"))?;
    let installed_set = parse_installed_packages(&pkgs_raw);

    let android_version = run_adb_command(
        None,
        &[
            "-s",
            &serial,
            "shell",
            "getprop",
            "ro.build.version.release",
        ],
        timeout,
    )
    .await
    .map(|s| s.trim().to_owned())
    .unwrap_or_else(|_| "unknown".into());

    let cpu_abi = run_adb_command(
        None,
        &["-s", &serial, "shell", "getprop", "ro.product.cpu.abi"],
        timeout,
    )
    .await
    .map(|s| s.trim().to_owned())
    .unwrap_or_else(|_| "unknown".into());

    let display_size = run_adb_command(None, &["-s", &serial, "shell", "wm", "size"], timeout)
        .await
        .map(|s| {
            s.lines()
                .last()
                .map(|l| l.trim().to_owned())
                .unwrap_or_else(|| "unknown".into())
        })
        .unwrap_or_else(|_| "unknown".into());

    let locale_sys = run_adb_command(
        None,
        &["-s", &serial, "shell", "getprop", "persist.sys.locale"],
        timeout,
    )
    .await
    .map(|s| s.trim().to_owned())
    .unwrap_or_default();
    let system_locale = if !locale_sys.is_empty() {
        locale_sys
    } else {
        run_adb_command(
            None,
            &["-s", &serial, "shell", "getprop", "ro.product.locale"],
            timeout,
        )
        .await
        .map(|s| s.trim().to_owned())
        .unwrap_or_else(|_| "unknown".into())
    };

    let current_http_proxy = run_adb_command(
        None,
        &[
            "-s",
            &serial,
            "shell",
            "settings",
            "get",
            "global",
            "http_proxy",
        ],
        timeout,
    )
    .await
    .map(|s| {
        let t = s.trim();
        if t.is_empty() || t == "null" || t == ":0" {
            "未設定".to_owned()
        } else {
            t.to_owned()
        }
    })
    .unwrap_or_else(|_| "未設定".into());

    let mut apps = Vec::with_capacity(TRACKED_APPS.len());
    for meta in TRACKED_APPS {
        let installed = installed_set.contains(meta.package_name);
        let version_name = if installed {
            run_adb_command(
                None,
                &[
                    "-s",
                    &serial,
                    "shell",
                    "dumpsys",
                    "package",
                    meta.package_name,
                ],
                Duration::from_secs(6),
            )
            .await
            .ok()
            .and_then(|out| parse_dumpsys_version_name(&out))
        } else {
            None
        };
        apps.push(ToolkitAppStatusDto {
            id: meta.id.to_owned(),
            name: meta.name.to_owned(),
            package_name: meta.package_name.to_owned(),
            category: meta.category.to_owned(),
            installed,
            version_name,
        });
    }

    let gms_ready = installed_set.contains("com.google.android.gsf")
        && installed_set.contains("com.google.android.gms");
    let play_store_installed = installed_set.contains("com.android.vending");
    let mementomori_installed = installed_set.contains("jp.boi.mementomori.android");
    let fgo_cn_installed = installed_set.contains("com.bilibili.fgo");

    let (emulator_kind, emulator_label) =
        query_device_emulator_identity(&serial, &params.device_uri, timeout).await;
    let device_gateway_ip = query_device_gateway_ip(&serial, timeout).await;
    let active_adb_reverse_rules = query_active_adb_reverse_rules(&serial, timeout).await;
    let detected_host_proxies = tokio::task::spawn_blocking(detect_host_proxies)
        .await
        .unwrap_or_default();
    let allow_adb_root = active_adb_reverse_rules.is_empty();
    let (root_mode, _root_diag) = detect_adb_root_mode_with_diag(&serial, allow_adb_root).await;
    let root_available = root_mode.is_some();
    let (root_tproxy_active, root_tproxy_detail) = if let Some(ref mode) = root_mode {
        query_root_tproxy_runtime(&serial, mode).await
    } else {
        (false, None)
    };

    Ok(ToolkitEnvStatusResult {
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        emulator_kind: emulator_kind.to_owned(),
        emulator_label: emulator_label.to_owned(),
        android_version,
        cpu_abi,
        display_size,
        system_locale,
        current_http_proxy,
        suggested_host_lan_ip: detect_host_lan_ip(),
        device_gateway_ip,
        detected_host_proxies,
        active_adb_reverse_rules,
        root_available,
        root_tproxy_active,
        root_tproxy_detail,
        gms_ready,
        play_store_installed,
        mementomori_installed,
        fgo_cn_installed,
        apps,
    })
}

/// Extracted contents of an `.xapk` / `.apks` / `.apkm` split-APK archive.
#[derive(Debug, Clone)]
pub struct ExtractedBundle {
    pub apk_paths: Vec<PathBuf>,
    /// `(local_obb_path, remote_android_obb_dir)` pairs (e.g. `/sdcard/Android/obb/<pkg>`).
    pub obb_files: Vec<(PathBuf, String)>,
}

/// Checks whether a file begins with ZIP/APK magic bytes `PK\x03\x04` and returns its SHA-256 hex.
pub fn verify_zip_magic_and_sha256(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("無法開啟安裝包檔案: {}", path.display()))?;
    let mut header = [0u8; 4];
    file.read_exact(&mut header).with_context(|| {
        format!(
            "檔案過小（不足 4 位元組），不是有效的 APK / XAPK：{}",
            path.display()
        )
    })?;
    if &header != ZIP_MAGIC {
        anyhow::bail!(
            "檔案標頭不是有效的 APK/XAPK/ZIP（可能下載到網頁或遇到下載站驗證頁）；請改用瀏覽器從官網下載 .apk/.xapk 後再填入本地路徑一鍵安裝。"
        );
    }

    let mut hasher = Sha256::new();
    hasher.update(header);
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Safely extracts inner `.apk` splits and optional `Android/obb/<pkg>/*.obb` files from an
/// `.xapk` / `.apks` / `.apkm` / `.zip` archive into `extract_dir` (blocks Zip-Slip traversal).
pub fn extract_split_apk_bundle(
    archive_path: &Path,
    extract_dir: &Path,
) -> Result<ExtractedBundle> {
    std::fs::create_dir_all(extract_dir)?;
    let file = std::fs::File::open(archive_path)?;
    let mut zip = zip::ZipArchive::new(file)
        .with_context(|| format!("無法作為 ZIP/XAPK 解壓: {}", archive_path.display()))?;

    let mut apk_paths = Vec::new();
    let mut obb_files = Vec::new();

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().replace('\\', "/");
        if raw_name.starts_with("__MACOSX/") {
            continue;
        }
        let rel_path = Path::new(&raw_name);
        if rel_path.is_absolute()
            || rel_path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            anyhow::bail!("偵測到異常壓縮包路徑（Zip-Slip 防護攔截）：{raw_name}");
        }

        let lower = raw_name.to_ascii_lowercase();
        let is_apk = lower.ends_with(".apk");
        let is_obb = lower.ends_with(".obb") && lower.contains("android/obb/");
        if !is_apk && !is_obb {
            continue;
        }

        let out_path = extract_dir.join(rel_path);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out_file = std::fs::File::create(&out_path)?;
        std::io::copy(&mut entry, &mut out_file)?;

        if is_apk {
            apk_paths.push(out_path);
        } else if is_obb {
            // Preserve `Android/obb/<pkg>/<file.obb>` under `/sdcard/`
            if let Some(pos) = lower.find("android/obb/") {
                let tail = &raw_name[pos..];
                if let Some((dir_part, _file_name)) = tail.rsplit_once('/') {
                    obb_files.push((out_path, format!("/sdcard/{dir_part}")));
                }
            }
        }
    }

    if apk_paths.is_empty() {
        anyhow::bail!("壓縮包內未找到任何 .apk 檔案（請確認是否為有效的 .xapk / .apks 安裝包）");
    }

    // Place base.apk first so `adb install-multiple` always resolves base manifest cleanly.
    apk_paths.sort_by(|a, b| {
        let a_base = a
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("base.apk"));
        let b_base = b
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("base.apk"));
        b_base.cmp(&a_base).then_with(|| a.cmp(b))
    });

    Ok(ExtractedBundle {
        apk_paths,
        obb_files,
    })
}

async fn download_package_to_cache(
    url: &str,
    proxy_url: Option<&str>,
    downloads_dir: &Path,
    filename_hint: &str,
    reporter: &mut ToolkitProgressReporter<'_>,
) -> Result<PathBuf> {
    use std::io::Write;

    if !url.starts_with("https://") && !url.starts_with("http://") {
        anyhow::bail!("不支援的下載協定：{url}");
    }
    std::fs::create_dir_all(downloads_dir)?;

    let mut client_builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(1800))
        .user_agent("EphemerisToolkit/1.0");
    if let Some(proxy_raw) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let proxy = reqwest::Proxy::all(proxy_raw)
            .with_context(|| format!("無效的代理地址：{proxy_raw}"))?;
        client_builder = client_builder.proxy(proxy);
    }
    let client = client_builder.build()?;

    reporter.stage(
        "download",
        0.10,
        Some(0.0),
        format!("正在連線遠端下載來源：{url}（若長時間卡住請確認本機下載代理設定）"),
        None,
    );
    log_info("toolkit", format!("開始下載安裝包：{url}"));
    let mut resp = client.get(url).send().await.with_context(|| {
        format!("連線下載失敗：{url}（如在牆內請填入代理地址如 http://127.0.0.1:7890）")
    })?;

    let status = resp.status();
    let final_url = resp.url().to_string();
    if final_url != url {
        log_info("toolkit", format!("下載連結已自動跳轉 -> {final_url}"));
    }
    if !status.is_success() {
        anyhow::bail!(
            "下載來源回應 HTTP {}（若為 403/503 可能是下載站反爬驗證；請用瀏覽器從官網下載 .apk/.xapk 後貼入本地路徑安裝）",
            status.as_u16()
        );
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.contains("text/html") {
        anyhow::bail!(
            "下載端點回傳了 HTML 頁面而非 APK/XAPK（{final_url}）；請改用直鏈或於瀏覽器下載安裝包後使用本地路徑一鍵安裝。"
        );
    }

    let total_len = resp.content_length();
    if let Some(total) = total_len {
        let total_mb = total as f64 / (1024.0 * 1024.0);
        log_info(
            "toolkit",
            format!("遠端檔案大小：{total_mb:.2} MB，開始串流寫入磁碟..."),
        );
        reporter.stage(
            "download",
            0.12,
            Some(0.0),
            format!("已連線，檔案大小 {total_mb:.1} MB，正在串流下載至本機快取..."),
            Some((0, Some(total))),
        );
    }

    let out_path = downloads_dir.join(filename_hint);
    let part_path = downloads_dir.join(format!("{filename_hint}.part"));
    let dl_started = Instant::now();
    let write_res: Result<u64> = async {
        let file = std::fs::File::create(&part_path)?;
        let mut writer = std::io::BufWriter::with_capacity(256 * 1024, file);
        let mut magic_buf = Vec::with_capacity(4);
        let mut magic_checked = false;
        let mut downloaded: u64 = 0;
        let mut next_log_pct: u64 = 20;
        let mut next_log_bytes: u64 = 25 * 1024 * 1024;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        while let Some(chunk) = resp.chunk().await? {
            if !magic_checked {
                let need = 4 - magic_buf.len();
                let take = need.min(chunk.len());
                magic_buf.extend_from_slice(&chunk[..take]);
                if magic_buf.len() == 4 {
                    if magic_buf.as_slice() != ZIP_MAGIC {
                        anyhow::bail!(
                            "下載內容標頭不是有效的 APK/XAPK/ZIP（{final_url}）；請改用瀏覽器下載後選擇本地檔案安裝。"
                        );
                    }
                    magic_checked = true;
                }
            }
            writer.write_all(&chunk)?;
            downloaded += chunk.len() as u64;

            if last_emit.elapsed() >= Duration::from_millis(250) {
                last_emit = Instant::now();
                let elapsed_s = dl_started.elapsed().as_secs_f64().max(0.05);
                let speed_mb_s = (downloaded as f64 / (1024.0 * 1024.0)) / elapsed_s;
                let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                if let Some(total) = total_len.filter(|&t| t > 0) {
                    let frac = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
                    let total_mb = total as f64 / (1024.0 * 1024.0);
                    let overall = 0.10 + frac * 0.52;
                    reporter.stage(
                        "download",
                        overall,
                        Some(frac),
                        format!(
                            "正在下載安裝包：{dl_mb:.1} / {total_mb:.1} MB ({:.0}%) · {speed_mb_s:.1} MB/s，下載完會自動校驗並安裝",
                            frac * 100.0
                        ),
                        Some((downloaded, Some(total))),
                    );
                } else {
                    reporter.stage(
                        "download",
                        0.36,
                        None,
                        format!("正在下載安裝包：已接收 {dl_mb:.1} MB · {speed_mb_s:.1} MB/s..."),
                        Some((downloaded, None)),
                    );
                }
            }

            if let Some(total) = total_len.filter(|&t| t > 0) {
                let pct = downloaded.saturating_mul(100) / total;
                if pct >= next_log_pct && next_log_pct < 100 {
                    log_info(
                        "toolkit",
                        format!(
                            "下載進度：{}% ({:.1}/{:.1} MB)",
                            pct.min(100),
                            downloaded as f64 / (1024.0 * 1024.0),
                            total as f64 / (1024.0 * 1024.0)
                        ),
                    );
                    next_log_pct = (pct / 20 + 1) * 20;
                }
            } else if downloaded >= next_log_bytes {
                log_info(
                    "toolkit",
                    format!("已下載 {:.1} MB...", downloaded as f64 / (1024.0 * 1024.0)),
                );
                next_log_bytes += 25 * 1024 * 1024;
            }
        }

        if !magic_checked {
            anyhow::bail!(
                "下載內容過小（僅 {downloaded} bytes），不是有效的 APK/XAPK/ZIP；請改用瀏覽器下載後選擇本地檔案安裝。"
            );
        }
        writer.flush()?;
        Ok(downloaded)
    }
    .await;

    let downloaded = match write_res {
        Ok(n) => n,
        Err(err) => {
            let _ = std::fs::remove_file(&part_path);
            return Err(err);
        }
    };

    std::fs::rename(&part_path, &out_path)?;
    let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
    reporter.stage(
        "download",
        0.62,
        Some(1.0),
        format!("下載完成 ({dl_mb:.1} MB)，準備進行安全校驗..."),
        Some((downloaded, Some(downloaded))),
    );
    log_info(
        "toolkit",
        format!("已下載安裝包 ({dl_mb:.2} MB) -> {}", out_path.display()),
    );
    Ok(out_path)
}

fn looks_like_split_bundle(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "xapk" | "apks" | "apkm" | "zip") {
        return true;
    }
    // Also peek inside ZIP entries: if it contains `*.apk` rather than `AndroidManifest.xml`, treat as split bundle!
    if let Ok(file) = std::fs::File::open(path) {
        if let Ok(mut zip) = zip::ZipArchive::new(file) {
            let mut has_manifest = false;
            let mut has_inner_apk = false;
            for i in 0..zip.len().min(32) {
                if let Ok(e) = zip.by_index(i) {
                    let n = e.name();
                    if n == "AndroidManifest.xml" {
                        has_manifest = true;
                        break;
                    }
                    if n.to_ascii_lowercase().ends_with(".apk") {
                        has_inner_apk = true;
                    }
                }
            }
            if !has_manifest && has_inner_apk {
                return true;
            }
        }
    }
    false
}

/// Installs a local `.apk` / `.xapk` / `.apks` / `.apkm` file OR an `https://` download URL
/// onto the target MuMu 12 / Android device via bundled `adb`.
pub async fn install_package(
    params: &ToolkitInstallPackageParams,
    data_root: &Path,
) -> Result<ToolkitInstallResult> {
    install_package_with_progress(params, data_root, None, None, None).await
}

/// Same as [`install_package`] but emits live staged progress via `events_tx`.
pub async fn install_package_with_progress(
    params: &ToolkitInstallPackageParams,
    data_root: &Path,
    events_tx: Option<&broadcast::Sender<RpcNotification>>,
    task_label_override: Option<&str>,
    post_install_hint: Option<&str>,
) -> Result<ToolkitInstallResult> {
    let t0 = Instant::now();
    let src = params.source.trim().trim_matches('"');
    let is_remote = src.starts_with("https://") || src.starts_with("http://");
    let task_label = task_label_override
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| {
            if is_remote {
                "遠端直鏈下載並安裝套件".to_owned()
            } else {
                "本地 APK / XAPK 拆包安裝".to_owned()
            }
        });
    let steps = if is_remote {
        vec![
            ("connect", "連接模擬器"),
            ("download", "下載安裝包"),
            ("verify", "安全校驗"),
            ("extract", "解析與拆包"),
            ("install", "寫入模擬器"),
            ("launch", "啟動並完成"),
        ]
    } else {
        vec![
            ("connect", "連接模擬器"),
            ("verify", "安全校驗"),
            ("extract", "解析與拆包"),
            ("install", "寫入模擬器"),
            ("launch", "啟動並完成"),
        ]
    };
    let mut reporter =
        ToolkitProgressReporter::new(events_tx, task_label, &params.device_uri, steps);

    let res = install_package_inner(
        params,
        data_root,
        src,
        is_remote,
        t0,
        post_install_hint,
        &mut reporter,
    )
    .await;
    if let Err(ref err) = res {
        reporter.failed(format!("執行失敗：{err}"));
    }
    res
}

async fn install_package_inner(
    params: &ToolkitInstallPackageParams,
    data_root: &Path,
    src: &str,
    is_remote: bool,
    t0: Instant,
    post_install_hint: Option<&str>,
    reporter: &mut ToolkitProgressReporter<'_>,
) -> Result<ToolkitInstallResult> {
    reporter.stage(
        "connect",
        0.04,
        None,
        format!("正在連接目標裝置 {} 並解析 ADB 通道...", params.device_uri),
        None,
    );
    let serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;

    if src.is_empty() {
        anyhow::bail!("請提供本地 .apk / .xapk 路徑或 https:// 下載連結");
    }

    let local_path = if is_remote {
        let downloads_dir = data_root.join("downloads");
        let ext = if src.to_ascii_lowercase().contains("xapk") {
            "xapk"
        } else if src.to_ascii_lowercase().contains("apks") {
            "apks"
        } else {
            "apk"
        };
        let fname = format!("toolkit_pkg_{}.{ext}", now_epoch_ms());
        download_package_to_cache(
            src,
            params.proxy_url.as_deref(),
            &downloads_dir,
            &fname,
            reporter,
        )
        .await?
    } else {
        let p = PathBuf::from(src);
        if !p.is_file() {
            anyhow::bail!("找不到本地安裝包檔案：{}", p.display());
        }
        p
    };

    reporter.stage(
        "verify",
        if is_remote { 0.66 } else { 0.25 },
        None,
        "正在驗證 APK/XAPK 壓縮魔數標頭並計算 SHA-256 完整性校驗碼...",
        None,
    );
    let sha256 = verify_zip_magic_and_sha256(&local_path)?;

    reporter.stage(
        "extract",
        if is_remote { 0.72 } else { 0.42 },
        None,
        "正在分析安裝包格式（自動識別單檔 APK 或 XAPK/APKS 拆分包）...",
        None,
    );
    let is_split = looks_like_split_bundle(&local_path);

    let (package_format, apk_count, obb_count, install_stdout) = if is_split {
        let temp_dir = std::env::temp_dir().join(format!(
            "ephemeris-xapk-{}-{}",
            std::process::id(),
            now_epoch_ms()
        ));
        reporter.stage(
            "extract",
            if is_remote { 0.75 } else { 0.50 },
            None,
            "偵測到拆分安裝包（XAPK/APKS），正在解壓內含分包與 OBB 資源檔...",
            None,
        );
        let bundle = extract_split_apk_bundle(&local_path, &temp_dir)?;
        let apk_strs: Vec<String> = bundle
            .apk_paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let mut args: Vec<&str> = vec!["-s", &serial, "install-multiple", "-r", "-d"];
        for s in &apk_strs {
            args.push(s.as_str());
        }
        reporter.stage(
            "install",
            if is_remote { 0.82 } else { 0.68 },
            None,
            format!(
                "正在透過 ADB 寫入 {} 個分包至模擬器（大遊戲約需 15~60 秒，模擬器若出現安裝確認彈窗請點允許）...",
                bundle.apk_paths.len()
            ),
            None,
        );
        log_info(
            "toolkit",
            format!(
                "正在向 {serial} 執行拆包安裝 ({} 個 APK, {} 個 OBB)...",
                bundle.apk_paths.len(),
                bundle.obb_files.len()
            ),
        );
        let install_res = run_adb_command(None, &args, Duration::from_secs(240)).await;

        let mut pushed_obbs = 0usize;
        if install_res.is_ok() {
            let total_obbs = bundle.obb_files.len();
            for (idx, (local_obb, remote_dir)) in bundle.obb_files.iter().enumerate() {
                reporter.stage(
                    "install",
                    if is_remote { 0.89 } else { 0.82 },
                    Some(((idx + 1) as f32) / (total_obbs.max(1) as f32)),
                    format!(
                        "APK 主程式安裝完成，正在推送大型 OBB 資料檔 ({}/{total_obbs}) 至模擬器...",
                        idx + 1
                    ),
                    None,
                );
                let _ = run_adb_command(
                    None,
                    &["-s", &serial, "shell", "mkdir", "-p", remote_dir],
                    Duration::from_secs(10),
                )
                .await;
                let local_str = local_obb.to_string_lossy().into_owned();
                run_adb_command(
                    None,
                    &["-s", &serial, "push", &local_str, remote_dir],
                    Duration::from_secs(240),
                )
                .await
                .with_context(|| format!("推送 OBB 失敗：{local_str} -> {remote_dir}"))?;
                pushed_obbs += 1;
            }
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
        let out = install_res.with_context(|| "adb install-multiple 失敗")?;
        (
            "split_xapk_bundle".to_owned(),
            bundle.apk_paths.len(),
            pushed_obbs,
            out,
        )
    } else {
        let path_str = local_path.to_string_lossy().into_owned();
        reporter.stage(
            "install",
            if is_remote { 0.84 } else { 0.72 },
            None,
            format!("單檔 APK 校驗通過，正在執行 adb install 安裝至 {serial}（約 5~20 秒）..."),
            None,
        );
        log_info("toolkit", format!("正在向 {serial} 安裝 APK：{path_str}"));
        let out = run_adb_command(
            None,
            &["-s", &serial, "install", "-r", "-d", &path_str],
            Duration::from_secs(180),
        )
        .await
        .with_context(|| "adb install 失敗")?;
        ("single_apk".to_owned(), 1usize, 0usize, out)
    };

    let mut launched = false;
    if let Some(pkg) = params
        .auto_launch_package
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        reporter.stage(
            "launch",
            0.96,
            None,
            format!("安裝成功！正在模擬器內自動啟動 `{pkg}`..."),
            None,
        );
        launched = launch_package_by_monkey(&serial, pkg).await.is_ok();
    }

    let msg = format!(
        "安裝完成 ({package_format}, {apk_count} APK, {obb_count} OBB)：{}",
        install_stdout.trim()
    );
    log_info("toolkit", &msg);
    let done_hint = post_install_hint
        .unwrap_or("安裝已完成！上方環境狀態會自動重新整理，請切換到模擬器視窗繼續後續步驟。");
    reporter.done(done_hint);

    Ok(ToolkitInstallResult {
        ok: true,
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        source_resolved: local_path.to_string_lossy().into_owned(),
        package_format,
        apk_count,
        obb_count,
        sha256: Some(sha256),
        launched,
        message: msg,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

async fn launch_package_by_monkey(serial: &str, package_name: &str) -> Result<String> {
    run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "monkey",
            "-p",
            package_name,
            "-c",
            "android.intent.category.LAUNCHER",
            "1",
        ],
        Duration::from_secs(10),
    )
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// Executes one curated preset from `list_toolkit_presets()`.
pub async fn install_preset(
    params: &ToolkitInstallPresetParams,
    data_root: &Path,
) -> Result<ToolkitInstallResult> {
    install_preset_with_progress(params, data_root, None).await
}

/// Same as [`install_preset`] but pushes live staged progress via `events_tx`.
pub async fn install_preset_with_progress(
    params: &ToolkitInstallPresetParams,
    data_root: &Path,
    events_tx: Option<&broadcast::Sender<RpcNotification>>,
) -> Result<ToolkitInstallResult> {
    let t0 = Instant::now();
    let preset = list_toolkit_presets()
        .into_iter()
        .find(|p| p.id == params.preset_id)
        .ok_or_else(|| anyhow::anyhow!("未知的工具箱預設項 `{}`", params.preset_id))?;

    if preset.action_kind == "device_action" {
        let mut reporter = ToolkitProgressReporter::new(
            events_tx,
            &preset.name,
            &params.device_uri,
            vec![("connect", "連接模擬器"), ("launch", "喚起應用")],
        );
        reporter.stage(
            "connect",
            0.25,
            None,
            format!("正在連接 {} 並檢查目標應用狀態...", params.device_uri),
            None,
        );
        let action_name = match preset.id.as_str() {
            "mumu_google_installer" => "launch_google_installer",
            "mementomori_play_store" => "open_play_mementomori",
            other => other,
        };
        reporter.stage(
            "launch",
            0.65,
            None,
            format!("正在模擬器內執行 `{}`...", preset.name),
            None,
        );
        let act = match run_device_action(&ToolkitActionParams {
            device_uri: params.device_uri.clone(),
            action: action_name.to_owned(),
        })
        .await
        {
            Ok(a) => a,
            Err(err) => {
                reporter.failed(format!("執行失敗：{err}"));
                return Err(err);
            }
        };
        reporter.done(act.message.clone());
        return Ok(ToolkitInstallResult {
            ok: act.ok,
            device_uri: act.device_uri,
            adb_serial: act.adb_serial,
            source_resolved: preset.id,
            package_format: "device_action".into(),
            apk_count: 0,
            obb_count: 0,
            sha256: None,
            launched: true,
            message: act.message,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        });
    }

    let Some(url) = preset.download_url else {
        anyhow::bail!("預設項 `{}` 缺少下載連結", preset.id);
    };

    install_package_with_progress(
        &ToolkitInstallPackageParams {
            device_uri: params.device_uri.clone(),
            source: url,
            proxy_url: params.proxy_url.clone(),
            auto_launch_package: if params.auto_launch {
                Some(preset.package_name)
            } else {
                None
            },
        },
        data_root,
        events_tx,
        Some(&preset.name),
        Some(preset_post_install_hint(&preset.id)),
    )
    .await
}

async fn clear_proxy_on_serial(serial: &str) -> Result<()> {
    let timeout = Duration::from_secs(10);
    let _ = run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "settings",
            "put",
            "global",
            "http_proxy",
            ":0",
        ],
        timeout,
    )
    .await;
    for key in [
        "http_proxy",
        "global_http_proxy_host",
        "global_http_proxy_port",
    ] {
        let _ = run_adb_command(
            None,
            &["-s", serial, "shell", "settings", "delete", "global", key],
            timeout,
        )
        .await;
    }
    let _ = run_adb_command(None, &["-s", serial, "reverse", "--remove-all"], timeout).await;
    Ok(())
}

async fn write_android_global_proxy(serial: &str, host: &str, port: u16) -> Result<()> {
    let timeout = Duration::from_secs(10);
    let combined = format!("{host}:{port}");
    let port_str = port.to_string();
    run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "settings",
            "put",
            "global",
            "http_proxy",
            &combined,
        ],
        timeout,
    )
    .await?;
    let _ = run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "settings",
            "put",
            "global",
            "global_http_proxy_host",
            host,
        ],
        timeout,
    )
    .await;
    let _ = run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "settings",
            "put",
            "global",
            "global_http_proxy_port",
            &port_str,
        ],
        timeout,
    )
    .await;
    Ok(())
}

/// Sets or clears the Android global HTTP proxy on one or all online emulators/phones.
///
/// Supports three strategies:
/// - `adb_reverse` (recommended default): binds `adb -s <serial> reverse tcp:<port> tcp:<host_port>`
///   and writes `127.0.0.1:<port>` into Android global HTTP proxy. Works identically across MuMu 12,
///   LDPlayer 9, BlueStacks, Nox, MEmu, AVD, and USB phones WITHOUT enabling Allow LAN or opening
///   Windows Firewall rules.
/// - `gateway_lan`: resolves the optimal host IP for the specific emulator (`ip route` gateway or
///   host LAN IP) and writes `<host>:<port>` directly.
/// - `clear`: removes all Android global proxy keys and active `adb reverse` tunnels.
pub async fn set_device_proxy(params: &ToolkitProxyParams) -> Result<ToolkitActionResult> {
    let primary_serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;

    let target_serials: Vec<String> = if params.apply_to_all {
        let mut all = list_all_online_adb_serials().await;
        if !all.contains(&primary_serial) {
            all.insert(0, primary_serial.clone());
        }
        all
    } else {
        vec![primary_serial.clone()]
    };

    let raw = params.proxy_host_port.as_deref().unwrap_or("").trim();
    let mode_norm = params
        .mode
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    let is_clear = mode_norm == "clear"
        || raw == ":0"
        || raw.eq_ignore_ascii_case("clear")
        || (raw.is_empty() && params.host_port.is_none() && mode_norm != "adb_reverse");

    if is_clear {
        for serial in &target_serials {
            clear_proxy_on_serial(serial).await?;
        }
        let msg = if target_serials.len() > 1 {
            format!(
                "已徹底清除全部 {} 台在線模擬器/裝置的系統 HTTP 代理與 ADB 反向隧道（{}）",
                target_serials.len(),
                target_serials.join(", ")
            )
        } else {
            format!("已徹底清除 {primary_serial} 的系統 HTTP 代理與 ADB 反向隧道")
        };
        log_info("toolkit", &msg);
        return Ok(ToolkitActionResult {
            ok: true,
            device_uri: params.device_uri.clone(),
            adb_serial: primary_serial,
            action: "clear_proxy".into(),
            message: msg,
        });
    }

    // Parse explicit host/port if provided; auto-detect host proxy when omitted in adb_reverse mode.
    let parsed_pair: Option<(Option<String>, u16)> = if let Some(p) = params.host_port {
        if p == 0 {
            anyhow::bail!("代理端口不可為 0");
        }
        Some((None, p))
    } else if !raw.is_empty() {
        Some(parse_proxy_host_or_port(raw)?)
    } else {
        None
    };

    let effective_mode = if !mode_norm.is_empty() {
        mode_norm.as_str()
    } else {
        match &parsed_pair {
            // Bare port (`7890`) or loopback (`127.0.0.1:7890`) -> automatically use universal ADB reverse!
            None | Some((None, _)) => "adb_reverse",
            Some((Some(h), _)) if is_loopback_host(h) => "adb_reverse",
            Some((Some(_), _)) => "gateway_lan",
        }
    };

    if effective_mode == "adb_reverse" {
        let host_port = match parsed_pair {
            Some((_, p)) => p,
            None => {
                let detected = tokio::task::spawn_blocking(detect_host_proxies)
                    .await
                    .unwrap_or_default();
                let first = detected.first().ok_or_else(|| {
                    anyhow::anyhow!(
                        "未能自動偵測到宿主機本地代理監聽端口，請先啟動 Clash / v2rayN / Sing-box 等代理程式，或手動輸入端口號（如 7890 / 7897 / 10809）"
                    )
                })?;
                first.port
            }
        };

        let host_listening =
            tokio::task::spawn_blocking(move || is_local_tcp_port_listening(host_port))
                .await
                .unwrap_or(false);
        if !host_listening {
            anyhow::bail!(
                "宿主機 127.0.0.1:{host_port} 未偵測到監聽，請確認代理程式已啟動且 HTTP/Mixed 端口為 {host_port}"
            );
        }

        let mut applied_labels = Vec::new();
        for serial in &target_serials {
            let (_, emu_label) =
                query_device_emulator_identity(serial, &params.device_uri, Duration::from_secs(6))
                    .await;
            let tcp_spec = format!("tcp:{host_port}");
            run_adb_command(
                None,
                &["-s", serial, "reverse", &tcp_spec, &tcp_spec],
                Duration::from_secs(10),
            )
            .await
            .with_context(|| {
                format!(
                    "在 {serial} ({emu_label}) 建立 adb reverse {tcp_spec} 失敗（無線 ADB 裝置不支援 reverse 時請改用「局域網/網關直連」模式）"
                )
            })?;
            write_android_global_proxy(serial, "127.0.0.1", host_port).await?;
            applied_labels.push(format!("{emu_label}[{serial}]"));
        }

        let msg = format!(
            "已透過「ADB 反向隧道」將宿主機 127.0.0.1:{host_port} 套用至 {}（無需開啟 Allow LAN，模擬器內代理位址 127.0.0.1:{host_port}）。{}",
            applied_labels.join("、"),
            unity_game_proxy_guidance(
                applied_labels.first().map(|s| s.as_str()).unwrap_or("模擬器"),
                Some(host_port),
            )
        );
        log_info("toolkit", &msg);
        return Ok(ToolkitActionResult {
            ok: true,
            device_uri: params.device_uri.clone(),
            adb_serial: primary_serial,
            action: "set_proxy_adb_reverse".into(),
            message: msg,
        });
    }

    // `gateway_lan` mode: resolve optimal reachable host IP per emulator kind
    let (explicit_host, port) = match parsed_pair {
        Some(pair) => pair,
        None => {
            let detected = tokio::task::spawn_blocking(detect_host_proxies)
                .await
                .unwrap_or_default();
            let first = detected.first().ok_or_else(|| {
                anyhow::anyhow!("請輸入代理位址（例如 192.168.1.10:7890 或端口 7890）")
            })?;
            (None, first.port)
        }
    };
    let lan_ip = detect_host_lan_ip();
    let mut applied_notes = Vec::new();
    for serial in &target_serials {
        let (emu_kind, emu_label) =
            query_device_emulator_identity(serial, &params.device_uri, Duration::from_secs(6))
                .await;
        let target_host = match &explicit_host {
            Some(h) if !is_loopback_host(h) => h.clone(),
            _ => {
                // Auto-resolve reachable host IP for this emulator/device!
                if emu_kind == "physical_android" {
                    lan_ip.clone().ok_or_else(|| {
                        anyhow::anyhow!("無法自動取得宿主機區域網路 IP，請手動填寫 `宿主機IP:端口`")
                    })?
                } else if let Some(gw) =
                    query_device_gateway_ip(serial, Duration::from_secs(5)).await
                {
                    gw
                } else if let Some(ip) = lan_ip.clone() {
                    ip
                } else {
                    "10.0.2.2".to_owned()
                }
            }
        };
        write_android_global_proxy(serial, &target_host, port).await?;
        applied_notes.push(format!("{emu_label}[{serial}] -> {target_host}:{port}"));
    }

    let msg = format!(
        "已透過「網關/局域網直連」寫入系統 HTTP 代理（請確保宿主機代理已開啟「允許區域網路連線 Allow LAN」）：{}。{}",
        applied_notes.join("；"),
        unity_game_proxy_guidance(
            applied_notes.first().map(|s| s.as_str()).unwrap_or("模擬器"),
            None,
        )
    );
    log_info("toolkit", &msg);
    Ok(ToolkitActionResult {
        ok: true,
        device_uri: params.device_uri.clone(),
        adb_serial: primary_serial,
        action: "set_proxy_gateway_lan".into(),
        message: msg,
    })
}

/// Tests host proxy listening state, ADB reverse tunnel, and in-emulator TCP reachability.
pub async fn test_device_proxy(params: &ToolkitDeviceParams) -> Result<ToolkitProxyTestResult> {
    let serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;
    let timeout = Duration::from_secs(10);

    let (emulator_kind, emulator_label) =
        query_device_emulator_identity(&serial, &params.device_uri, timeout).await;
    let active_adb_reverse_rules = query_active_adb_reverse_rules(&serial, timeout).await;
    let current_http_proxy = run_adb_command(
        None,
        &[
            "-s",
            &serial,
            "shell",
            "settings",
            "get",
            "global",
            "http_proxy",
        ],
        timeout,
    )
    .await
    .map(|s| {
        let t = s.trim();
        if t.is_empty() || t == "null" || t == ":0" {
            "未設定".to_owned()
        } else {
            t.to_owned()
        }
    })
    .unwrap_or_else(|_| "未設定".into());

    if current_http_proxy == "未設定" {
        return Ok(ToolkitProxyTestResult {
            ok: false,
            device_uri: params.device_uri.clone(),
            adb_serial: serial,
            emulator_kind: emulator_kind.to_owned(),
            emulator_label: emulator_label.to_owned(),
            current_http_proxy,
            active_adb_reverse_rules,
            host_proxy_reachable: false,
            device_proxy_reachable: false,
            unity_tun_hint: unity_game_proxy_guidance(emulator_label, None),
            detail: "模擬器尚未設定系統 HTTP 代理（若宿主機已開啟 TUN 模式則無需設定系統代理）。"
                .into(),
        });
    }

    let (proxy_host, proxy_port) = match parse_proxy_host_or_port(&current_http_proxy) {
        Ok((Some(h), p)) => (h, p),
        _ => {
            return Ok(ToolkitProxyTestResult {
                ok: false,
                device_uri: params.device_uri.clone(),
                adb_serial: serial,
                emulator_kind: emulator_kind.to_owned(),
                emulator_label: emulator_label.to_owned(),
                current_http_proxy: current_http_proxy.clone(),
                active_adb_reverse_rules,
                host_proxy_reachable: false,
                device_proxy_reachable: false,
                unity_tun_hint: unity_game_proxy_guidance(emulator_label, None),
                detail: format!("系統代理字串格式無法解析：`{current_http_proxy}`"),
            });
        }
    };

    let host_proxy_reachable =
        tokio::task::spawn_blocking(move || is_local_tcp_port_listening(proxy_port))
            .await
            .unwrap_or(false);

    let reverse_active = is_loopback_host(&proxy_host)
        && active_adb_reverse_rules
            .iter()
            .any(|r| r.starts_with(&format!("tcp:{proxy_port} ->")));

    // Best-effort in-emulator TCP connectivity check (uses toybox nc or curl when present; falls back to reverse status)
    let shell_probe_cmd = format!(
        "if command -v nc >/dev/null 2>&1; then nc -z -w 3 {proxy_host} {proxy_port} && echo EPH_PROXY_OK || echo EPH_PROXY_FAIL; \
         elif command -v toybox >/dev/null 2>&1; then toybox nc -w 3 {proxy_host} {proxy_port} </dev/null >/dev/null 2>&1 && echo EPH_PROXY_OK || echo EPH_PROXY_FAIL; \
         elif command -v curl >/dev/null 2>&1; then curl -sS --max-time 4 -x http://{proxy_host}:{proxy_port} -I https://www.gstatic.com/generate_204 >/dev/null 2>&1 && echo EPH_PROXY_OK || echo EPH_PROXY_FAIL; \
         else echo EPH_PROXY_NO_TOOL; fi"
    );
    let probe_out = run_adb_command(None, &["-s", &serial, "shell", &shell_probe_cmd], timeout)
        .await
        .unwrap_or_default();
    let device_proxy_reachable = if probe_out.contains("EPH_PROXY_OK") {
        true
    } else if probe_out.contains("EPH_PROXY_FAIL") {
        false
    } else {
        reverse_active && host_proxy_reachable
    };

    let ok = host_proxy_reachable && device_proxy_reachable;
    let detail = if ok {
        format!(
            "代理鏈路暢通：{emulator_label} ({serial}) → {proxy_host}:{proxy_port} → 宿主機監聽正常{}",
            if reverse_active {
                "（ADB 反向隧道已建立）"
            } else {
                "（局域網/網關直連）"
            }
        )
    } else if !host_proxy_reachable {
        format!("宿主機 127.0.0.1:{proxy_port} 未在監聽！請啟動宿主機代理軟體並核對端口。")
    } else if is_loopback_host(&proxy_host) && !reverse_active {
        format!(
            "模擬器代理指向 {proxy_host}:{proxy_port}，但未發現對應的 ADB 反向隧道（可能模擬器重啟後隧道已斷開），請重新點擊「套用 ADB 反向隧道代理」。"
        )
    } else {
        format!(
            "模擬器無法連通 {proxy_host}:{proxy_port}：若為局域網直連，請確認宿主機代理已開啟 Allow LAN 且 Windows 防火牆放行；建議改用「ADB 反向隧道」模式一鍵穿透。"
        )
    };

    Ok(ToolkitProxyTestResult {
        ok,
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        emulator_kind: emulator_kind.to_owned(),
        emulator_label: emulator_label.to_owned(),
        current_http_proxy,
        active_adb_reverse_rules,
        host_proxy_reachable,
        device_proxy_reachable,
        unity_tun_hint: unity_game_proxy_guidance(
            emulator_label,
            reverse_active.then_some(proxy_port),
        ),
        detail,
    })
}

/// Runs a one-click device action (launch store/installer/game, open locale settings, set 1080p).
pub async fn run_device_action(params: &ToolkitActionParams) -> Result<ToolkitActionResult> {
    let serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;

    let timeout = Duration::from_secs(12);
    let message = match params.action.as_str() {
        "launch_google_installer" => {
            let pkgs_raw = run_adb_command(
                None,
                &["-s", &serial, "shell", "pm", "list", "packages"],
                timeout,
            )
            .await
            .unwrap_or_default();
            let installed = parse_installed_packages(&pkgs_raw);
            let gms_all_ready = installed.contains("com.google.android.gsf")
                && installed.contains("com.google.android.gms")
                && installed.contains("com.android.vending");
            if gms_all_ready {
                "谷歌三件套（GSF / GMS / Google Play 商店）已完整就緒，無需重複安裝！".to_owned()
            } else if let Some(official_pkg) = find_official_google_installer_pkg(&installed) {
                launch_package_by_monkey(&serial, &official_pkg).await?;
                format!(
                    "已啟動模擬器官方谷歌安裝器 ({official_pkg})，請依畫面點擊一鍵安裝並在完成後重啟桌面。"
                )
            } else if installed.contains("com.mumu.store") {
                launch_package_by_monkey(&serial, "com.mumu.store").await?;
                "已為您打開「MuMu 遊戲中心」！請在頂部搜尋「谷歌安裝器」→ 安裝官方版 → 點一鍵安裝並重啟桌面（勿裝舊版第三方 Go 安裝器）。".to_owned()
            } else {
                log_warn(
                    "toolkit",
                    "模擬器未發現 MuMu 遊戲中心或官方谷歌安裝器，已改提供系統引導",
                );
                "未偵測到 MuMu 遊戲中心：若為雷電模擬器請於模擬器「設定 → 其他設定」開啟谷歌框架；若為實體手機請於系統設定開啟 Google 基礎服務，或直接安裝 QooApp。".to_owned()
            }
        }
        "uninstall_go_google_installer" => {
            let out = run_adb_command(
                None,
                &["-s", &serial, "uninstall", "com.goplaycn.googleinstall"],
                timeout,
            )
            .await
            .with_context(|| "卸載 Go 谷歌安裝器失敗（可能已卸載或無權限）")?;
            format!(
                "已清理衝突的舊版 Go 谷歌安裝器 (com.goplaycn.googleinstall)：{}",
                out.trim()
            )
        }
        "launch_mumu_store" => {
            launch_package_by_monkey(&serial, "com.mumu.store").await?;
            "已啟動 MuMu 遊戲中心 (com.mumu.store)".to_owned()
        }
        "open_play_mementomori" => {
            run_adb_command(
                None,
                &[
                    "-s",
                    &serial,
                    "shell",
                    "am",
                    "start",
                    "-a",
                    "android.intent.action.VIEW",
                    "-d",
                    "market://details?id=jp.boi.mementomori.android",
                ],
                timeout,
            )
            .await
            .context("開啟 Google Play 跳轉失敗（請確認已安裝 Google Play 商店）")?;
            "已在模擬器跳轉至 Google Play《MementoMori》官方安裝頁".to_owned()
        }
        "launch_mementomori" => {
            launch_package_by_monkey(&serial, "jp.boi.mementomori.android").await?;
            "已啟動《MementoMori》(jp.boi.mementomori.android)".to_owned()
        }
        "launch_fgo_cn" => {
            launch_package_by_monkey(&serial, "com.bilibili.fgo").await?;
            "已啟動《FGO 國服》(com.bilibili.fgo)".to_owned()
        }
        "launch_qooapp" => {
            launch_package_by_monkey(&serial, "com.qooapp.qoohelper").await?;
            "已啟動 QooApp (com.qooapp.qoohelper)".to_owned()
        }
        "launch_apkpure" => {
            launch_package_by_monkey(&serial, "com.apkpure.aegon").await?;
            "已啟動 APKPure (com.apkpure.aegon)".to_owned()
        }
        "launch_socksdroid" => {
            launch_package_by_monkey(&serial, SOCKSDROID_PACKAGE).await?;
            "已啟動 SocksDroid (net.typeblog.socks)".to_owned()
        }
        "launch_superproxy" => {
            launch_package_by_monkey(&serial, SUPERPROXY_PACKAGE).await?;
            "已啟動 SuperProxy (com.scheler.superproxy)".to_owned()
        }
        "open_locale_settings" => {
            run_adb_command(
                None,
                &[
                    "-s",
                    &serial,
                    "shell",
                    "am",
                    "start",
                    "-a",
                    "android.settings.LOCALE_SETTINGS",
                ],
                timeout,
            )
            .await?;
            "已打開安卓「語言設定」，請將「繁體中文（台灣/香港）」拖曳至第一位".to_owned()
        }
        "set_resolution_1080p" => {
            run_adb_command(
                None,
                &["-s", &serial, "shell", "wm", "size", "1920x1080"],
                timeout,
            )
            .await?;
            "已將模擬器顯示解析度設為 1920x1080（橫屏 16:9）".to_owned()
        }
        "reset_resolution" => {
            run_adb_command(
                None,
                &["-s", &serial, "shell", "wm", "size", "reset"],
                timeout,
            )
            .await?;
            "已重設模擬器顯示解析度為預設值".to_owned()
        }
        other => anyhow::bail!("不支援的工具箱操作 `{other}`"),
    };

    log_info(
        "toolkit",
        format!("[{serial}] {} -> {message}", params.action),
    );
    Ok(ToolkitActionResult {
        ok: true,
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        action: params.action.clone(),
        message,
    })
}

// ============================================================================
// Non-TUN Alternative Proxy Solutions (Solutions 1 / 2 / 3)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum AdbRootMode {
    /// `adb shell id` already reports `uid=0` (directly or after `adb -s <serial> root`).
    DirectRoot,
    /// `<su_bin> -c '<cmd>'` (single properly quoted shell command).
    SuDashC(String),
    /// `<su_bin> 0 sh -c '<cmd>'` (single properly quoted shell command).
    SuZeroSh(String),
    /// `<su_bin> root sh -c '<cmd>'` (single properly quoted shell command).
    SuRootSh(String),
    /// `printf '%s\n' '<cmd>' | <su_bin>` (piped stdin for custom `su` binaries that reject `-c`).
    SuStdinPipe(String),
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn format_adb_root_shell_cmd(mode: &AdbRootMode, shell_cmd: &str) -> String {
    match mode {
        AdbRootMode::DirectRoot => shell_cmd.to_owned(),
        AdbRootMode::SuDashC(su) => format!("{su} -c {}", shell_single_quote(shell_cmd)),
        AdbRootMode::SuZeroSh(su) => format!("{su} 0 sh -c {}", shell_single_quote(shell_cmd)),
        AdbRootMode::SuRootSh(su) => format!("{su} root sh -c {}", shell_single_quote(shell_cmd)),
        AdbRootMode::SuStdinPipe(su) => {
            format!("printf '%s\\n' {} | {su}", shell_single_quote(shell_cmd))
        }
    }
}

async fn run_adb_root_shell(
    serial: &str,
    mode: &AdbRootMode,
    shell_cmd: &str,
    timeout: Duration,
) -> Result<String> {
    let wrapped = format_adb_root_shell_cmd(mode, shell_cmd);
    run_adb_command(None, &["-s", serial, "shell", &wrapped], timeout)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))
}

async fn detect_adb_root_mode_with_diag(
    serial: &str,
    allow_adb_root: bool,
) -> (Option<AdbRootMode>, String) {
    let timeout = Duration::from_secs(6);
    let mut notes: Vec<String> = Vec::new();

    // 1. Check if adbd shell is already running as uid=0(root).
    if let Ok(out) = run_adb_command(None, &["-s", serial, "shell", "id"], timeout).await {
        let trimmed = out.trim();
        if trimmed.contains("uid=0(") {
            return (Some(AdbRootMode::DirectRoot), "direct uid=0".into());
        }
        if !trimmed.is_empty() {
            notes.push(format!("id={trimmed}"));
        }
    }

    // 2. Discover candidate `su` binaries across standard & emulator-specific paths.
    let find_su_cmd = "for p in su /system/xbin/su /system/bin/su /sbin/su /vendor/bin/su /su/bin/su /debug_ramdisk/su; do \
        if command -v \"$p\" >/dev/null 2>&1 || [ -x \"$p\" ]; then echo \"$p\"; fi; \
    done";
    let su_out = run_adb_command(None, &["-s", serial, "shell", find_su_cmd], timeout)
        .await
        .unwrap_or_default();
    let mut su_bins: Vec<String> = Vec::new();
    for line in su_out.lines() {
        let p = line.trim();
        if !p.is_empty() && !su_bins.iter().any(|x| x == p) {
            su_bins.push(p.to_owned());
        }
    }
    if su_bins.is_empty() {
        notes.push("su_bins=none".into());
    } else {
        notes.push(format!("su_bins=[{}]", su_bins.join(",")));
    }

    // 3. Probe each discovered `su` binary across the 4 common invocation syntaxes.
    for su in su_bins.iter().take(4) {
        let candidates = [
            AdbRootMode::SuDashC(su.clone()),
            AdbRootMode::SuZeroSh(su.clone()),
            AdbRootMode::SuRootSh(su.clone()),
            AdbRootMode::SuStdinPipe(su.clone()),
        ];
        for mode in candidates {
            match run_adb_root_shell(serial, &mode, "id", timeout).await {
                Ok(out) if out.contains("uid=0(") => {
                    return (Some(mode), format!("ok via {su}"));
                }
                Ok(out) => {
                    let s = out.trim();
                    if !s.is_empty() && notes.len() < 8 {
                        notes.push(format!("{su} -> {s}"));
                    }
                }
                Err(e) => {
                    if notes.len() < 8 {
                        notes.push(format!("{su} err={e}"));
                    }
                }
            }
        }
    }

    // 4. MuMu 12 V5/V6 (`开发者选项 → Root 权限 = 开`) often requires `adb -s <serial> root`
    //    to switch adbd to uid=0 directly!
    if allow_adb_root {
        match run_adb_command(None, &["-s", serial, "root"], Duration::from_secs(8)).await {
            Ok(root_out) => {
                let r = root_out.trim().to_owned();
                if !r.is_empty() {
                    notes.push(format!("adb_root={r}"));
                }
                tokio::time::sleep(Duration::from_millis(900)).await;
                if serial.contains(':') {
                    let _ =
                        run_adb_command(None, &["connect", serial], Duration::from_secs(6)).await;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                if let Ok(out) =
                    run_adb_command(None, &["-s", serial, "shell", "id"], timeout).await
                {
                    if out.contains("uid=0(") {
                        return (
                            Some(AdbRootMode::DirectRoot),
                            format!("ok via adb root ({r})"),
                        );
                    }
                    if !out.trim().is_empty() {
                        notes.push(format!("post_adb_root_id={}", out.trim()));
                    }
                }
            }
            Err(e) => {
                notes.push(format!("adb_root_err={e}"));
            }
        }
    }

    (None, notes.join(" ; "))
}

async fn query_root_tproxy_runtime(serial: &str, mode: &AdbRootMode) -> (bool, Option<String>) {
    let probe = format!(
        "PID_OK=0; \
         if [ -f {SING_BOX_REMOTE_PID} ]; then \
           P=$(cat {SING_BOX_REMOTE_PID} 2>/dev/null); \
           if [ -n \"$P\" ] && kill -0 \"$P\" 2>/dev/null; then PID_OK=1; fi; \
         fi; \
         IPT_OK=0; \
         if iptables -t nat -S {TPROXY_IPTABLES_CHAIN} >/dev/null 2>&1; then IPT_OK=1; fi; \
         STATE=''; \
         if [ -f {SING_BOX_REMOTE_STATE} ]; then STATE=$(cat {SING_BOX_REMOTE_STATE} 2>/dev/null); fi; \
         echo \"EPH_TP_PID=$PID_OK EPH_TP_IPT=$IPT_OK STATE=$STATE\""
    );
    let out = run_adb_root_shell(serial, mode, &probe, Duration::from_secs(6))
        .await
        .unwrap_or_default();
    parse_root_tproxy_probe(&out)
}

fn parse_root_tproxy_probe(output: &str) -> (bool, Option<String>) {
    let pid_ok = output.contains("EPH_TP_PID=1");
    let ipt_ok = output.contains("EPH_TP_IPT=1");
    let state = output
        .split("STATE=")
        .nth(1)
        .map(|s| s.lines().next().unwrap_or("").trim().to_owned())
        .filter(|s| !s.is_empty());
    if pid_ok && ipt_ok {
        let detail = state.unwrap_or_else(|| "運行中（iptables + sing-box 已生效）".to_owned());
        (true, Some(detail))
    } else if pid_ok || ipt_ok {
        (
            false,
            Some("偵測到殘留狀態（建議點擊「停用並還原」後重啟）".to_owned()),
        )
    } else {
        (false, None)
    }
}

fn escape_xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn resolve_proxy_protocol(
    requested: Option<&str>,
    port: u16,
    default_proto: &'static str,
) -> &'static str {
    match requested.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("socks" | "socks5") => "socks5",
        Some("http" | "https") => "http",
        _ => match port {
            10809 | 8118 => "http",
            10808 | 1080 | 2080 => "socks5",
            _ => default_proto,
        },
    }
}

fn build_emulator_process_list(extra: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in DEFAULT_EMULATOR_PROCESSES
        .iter()
        .map(|s| (*s).to_owned())
        .chain(extra.iter().cloned())
    {
        let cleaned = raw.trim();
        if cleaned.is_empty()
            || cleaned
                .chars()
                .any(|c| matches!(c, ';' | '<' | '>' | '&' | '\r' | '\n' | '"'))
        {
            continue;
        }
        let key = cleaned.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(cleaned.to_owned());
        }
    }
    out
}

/// Renders a valid Proxifier v4 `.ppx` XML profile that routes ONLY emulator processes
/// through the local proxy while keeping all other Windows traffic `Direct` (no global TUN).
pub fn render_proxifier_profile_xml(
    host: &str,
    port: u16,
    protocol: &str,
    processes: &[String],
) -> String {
    let proxy_type = if protocol.eq_ignore_ascii_case("http") {
        "HTTPS"
    } else {
        "SOCKS5"
    };
    let apps = processes.join("; ");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<ProxifierProfile version="102" platform="Windows" product_id="0" product_minver="400">
    <Options>
        <Resolve>
            <AutoModeDetection enabled="true" />
            <ViaProxy enabled="true" />
            <ExclusionList OnlyFromListMode="false">%ComputerName%; localhost; *.local</ExclusionList>
            <DnsUdpMode>0</DnsUdpMode>
        </Resolve>
        <Encryption mode="basic" />
        <HttpProxiesSupport enabled="true" />
        <HandleDirectConnections enabled="false" />
        <ConnectionLoopDetection enabled="true" />
        <ProcessServices enabled="false" />
        <ProcessOtherUsers enabled="false" />
    </Options>
    <ProxyList>
        <Proxy id="100" type="{proxy_type}">
            <Address>{}</Address>
            <Port>{port}</Port>
            <Options>0</Options>
        </Proxy>
    </ProxyList>
    <ChainList />
    <RuleList>
        <Rule enabled="true">
            <Name>Localhost</Name>
            <Targets>localhost; 127.0.0.1; ::1; %ComputerName%</Targets>
            <Action type="Direct" />
        </Rule>
        <Rule enabled="true">
            <Name>Ephemeris Emulators (MuMu / LDPlayer / BlueStacks)</Name>
            <Applications>{}</Applications>
            <Action type="Proxy">100</Action>
        </Rule>
        <Rule enabled="true">
            <Name>Default</Name>
            <Action type="Direct" />
        </Rule>
    </RuleList>
</ProxifierProfile>
"#,
        escape_xml_text(host),
        escape_xml_text(&apps),
    )
}

/// Renders a Netch Process Mode `.txt` rule file (mode type `0`) matching MuMu 12 and
/// other Android emulator executables without creating a global Windows TUN interface.
pub fn render_netch_process_mode_txt(
    processes: &[String],
    mumu_install_dir: Option<&Path>,
) -> String {
    let mut lines = vec!["# Ephemeris MuMu 12 (Process Mode), 0, 0, 0, 0, 0, 0, 0".to_owned()];
    for proc_name in processes {
        lines.push(proc_name.clone());
    }
    if let Some(dir) = mumu_install_dir {
        let dir_str = dir.to_string_lossy();
        if !dir_str.is_empty() {
            let escaped = dir_str.replace('\\', r"\\");
            lines.push(format!("^{escaped}.*\\.exe$"));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

fn detect_host_process_proxy_exe(tool: &str) -> Option<PathBuf> {
    #[allow(unused_mut)]
    let mut candidates: Vec<PathBuf> = Vec::new();
    if tool == "proxifier" {
        for key in ["EPHEMERIS_PROXIFIER_PATH", "PROXIFIER_PATH"] {
            if let Ok(v) = std::env::var(key) {
                let p = PathBuf::from(v.trim());
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        #[cfg(windows)]
        {
            for root in [
                r"C:\Program Files (x86)\Proxifier",
                r"C:\Program Files\Proxifier",
                r"D:\Program Files (x86)\Proxifier",
                r"D:\Program Files\Proxifier",
            ] {
                candidates.push(PathBuf::from(root).join("Proxifier.exe"));
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                candidates.push(
                    PathBuf::from(&local)
                        .join("Proxifier")
                        .join("Proxifier.exe"),
                );
            }
            for reg_key in [
                r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Proxifier_is1",
                r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Proxifier_is1",
                r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Proxifier_is1",
            ] {
                if let Ok(out) = std::process::Command::new("reg")
                    .args(["query", reg_key, "/v", "InstallLocation"])
                    .output()
                {
                    if out.status.success() {
                        let s = String::from_utf8_lossy(&out.stdout);
                        for line in s.lines() {
                            if let Some((_, val)) = line.split_once("REG_SZ") {
                                let dir = val.trim().trim_matches('"');
                                if !dir.is_empty() {
                                    candidates.push(PathBuf::from(dir).join("Proxifier.exe"));
                                }
                            }
                        }
                    }
                }
            }
        }
    } else if tool == "netch" {
        for key in ["EPHEMERIS_NETCH_PATH", "NETCH_PATH"] {
            if let Ok(v) = std::env::var(key) {
                let p = PathBuf::from(v.trim());
                if p.is_file() {
                    return Some(p);
                }
                if p.is_dir() && p.join("Netch.exe").is_file() {
                    return Some(p.join("Netch.exe"));
                }
            }
        }
        #[cfg(windows)]
        {
            for root in [
                r"C:\Netch",
                r"D:\Netch",
                r"C:\Program Files\Netch",
                r"D:\Program Files\Netch",
                r"C:\Tools\Netch",
                r"D:\Tools\Netch",
            ] {
                candidates.push(PathBuf::from(root).join("Netch.exe"));
            }
            if let Ok(profile) = std::env::var("USERPROFILE") {
                candidates.push(
                    PathBuf::from(&profile)
                        .join("Desktop")
                        .join("Netch")
                        .join("Netch.exe"),
                );
                candidates.push(
                    PathBuf::from(&profile)
                        .join("Downloads")
                        .join("Netch")
                        .join("Netch.exe"),
                );
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                candidates.push(PathBuf::from(&local).join("Netch").join("Netch.exe"));
            }
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

/// Solution 1: Generates a ready-to-import Windows process-level proxy profile for
/// **Proxifier** (`.ppx`) or **Netch** (Process Mode `.txt`), routing ONLY MuMu/emulator
/// executables through the host local proxy without enabling Windows global TUN.
pub async fn setup_host_process_proxy(
    params: &ToolkitHostProcessProxyParams,
    data_root: &Path,
) -> Result<ToolkitHostProcessProxyResult> {
    let tool = params.tool.trim().to_ascii_lowercase();
    if tool != "proxifier" && tool != "netch" {
        anyhow::bail!(
            "不支援的宿主機進程代理工具 `{}`（僅支援 `proxifier` 或 `netch`）",
            params.tool
        );
    }

    let raw_proxy = params.proxy_host_port.as_deref().unwrap_or("").trim();
    let (proxy_host, proxy_port) = if !raw_proxy.is_empty() {
        let (h_opt, p) = parse_proxy_host_or_port(raw_proxy)?;
        (h_opt.unwrap_or_else(|| "127.0.0.1".to_owned()), p)
    } else {
        let detected = tokio::task::spawn_blocking(detect_host_proxies)
            .await
            .unwrap_or_default();
        if let Some(first) = detected.first() {
            let host = first
                .host_port
                .rsplit_once(':')
                .map(|(h, _)| h.to_owned())
                .unwrap_or_else(|| "127.0.0.1".to_owned());
            (host, first.port)
        } else {
            ("127.0.0.1".to_owned(), 7897)
        }
    };

    let proxy_protocol =
        resolve_proxy_protocol(params.proxy_protocol.as_deref(), proxy_port, "socks5").to_owned();
    let processes = build_emulator_process_list(&params.extra_processes);

    let profiles_dir = data_root.join("toolkit").join("profiles");
    std::fs::create_dir_all(&profiles_dir)
        .with_context(|| format!("建立配置輸出目錄失敗: {}", profiles_dir.display()))?;

    let (profile_path, content, official_download_url) = if tool == "proxifier" {
        let path = profiles_dir.join("ephemeris_mumu_proxifier.ppx");
        let xml =
            render_proxifier_profile_xml(&proxy_host, proxy_port, &proxy_protocol, &processes);
        (path, xml, "https://www.proxifier.com/download/".to_owned())
    } else {
        let mumu_dir = MuMu12Enumerator::resolve_install_dir();
        let path = profiles_dir.join("ephemeris_mumu_netch_mode.txt");
        let txt = render_netch_process_mode_txt(&processes, mumu_dir.as_deref());
        (
            path,
            txt,
            "https://github.com/netchx/netch/releases".to_owned(),
        )
    };

    std::fs::write(&profile_path, content.as_bytes())
        .with_context(|| format!("寫入設定檔失敗: {}", profile_path.display()))?;

    let installed_exe = tokio::task::spawn_blocking({
        let tool = tool.clone();
        move || detect_host_process_proxy_exe(&tool)
    })
    .await
    .unwrap_or(None);

    let mut copied_to_app_dir: Option<String> = None;
    if tool == "netch" {
        if let Some(exe) = &installed_exe {
            if let Some(parent) = exe.parent() {
                let mode_dir = parent.join("mode");
                if std::fs::create_dir_all(&mode_dir).is_ok() {
                    let target = mode_dir.join("Ephemeris_MuMu12.txt");
                    if std::fs::write(&target, content.as_bytes()).is_ok() {
                        copied_to_app_dir = Some(target.to_string_lossy().into_owned());
                    }
                }
            }
        }
    }

    #[allow(unused_mut)]
    let mut launched = false;
    #[cfg(windows)]
    if params.launch_app {
        if let Some(exe) = &installed_exe {
            let mut cmd = std::process::Command::new(exe);
            if tool == "proxifier" {
                cmd.arg(&profile_path);
            } else if let Some(parent) = exe.parent() {
                cmd.current_dir(parent);
            }
            if cmd.spawn().is_ok() {
                launched = true;
            }
        } else {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", profile_path.display()))
                .spawn();
        }
    }

    let profile_path_str = profile_path.to_string_lossy().into_owned();
    let message = match (tool.as_str(), installed_exe.as_ref(), launched) {
        ("proxifier", Some(exe), true) => format!(
            "已生成 Proxifier 專用配置 ({profile_path_str}) 並自動喚起 {} 匯入！僅 MuMu/模擬器進程走 {proxy_protocol}://{proxy_host}:{proxy_port}，其餘 Windows 流量直連（免開 TUN）。",
            exe.display()
        ),
        ("proxifier", Some(_), false) => format!(
            "已生成 Proxifier 專用配置：{profile_path_str}（代理 {proxy_protocol}://{proxy_host}:{proxy_port}，Default=Direct）。雙擊該 .ppx 或在 Proxifier → File → Import Profile 即可生效。"
        ),
        ("proxifier", None, _) => format!(
            "已生成 Proxifier 專用配置：{profile_path_str}（代理 {proxy_protocol}://{proxy_host}:{proxy_port}，僅劫持 MuMu/模擬器進程）。本機尚未偵測到 Proxifier，安裝後雙擊該 .ppx 即可一鍵匯入生效。"
        ),
        ("netch", Some(exe), true) => format!(
            "已生成 Netch 進程模式規則{}並已啟動 {}！請在 Netch 中新增本地 Socks5 伺服器 {proxy_host}:{proxy_port}，模式選「Ephemeris MuMu 12 (Process Mode)」點「啟動」即可。",
            copied_to_app_dir
                .as_ref()
                .map(|p| format!("並自動寫入 {p} "))
                .unwrap_or_else(|| format!(" ({profile_path_str}) ")),
            exe.display()
        ),
        ("netch", _, _) => format!(
            "已生成 Netch 進程模式規則：{profile_path_str}。將此檔案放入 Netch 目錄的 `mode/` 資料夾，在 Netch 新增本機 Socks5（{proxy_host}:{proxy_port}）並選用該模式點「啟動」即可，無需開啟 Windows TUN。"
        ),
        _ => unreachable!(),
    };

    log_info("toolkit", &message);
    Ok(ToolkitHostProcessProxyResult {
        ok: true,
        tool,
        profile_path: profile_path_str,
        proxy_host,
        proxy_port,
        proxy_protocol,
        installed_executable: installed_exe.map(|p| p.to_string_lossy().into_owned()),
        copied_to_app_dir,
        launched,
        official_download_url,
        processes,
        profile_preview: content,
        message,
    })
}

async fn resolve_listening_host_proxy_port(explicit_proxy: Option<&str>) -> Result<u16> {
    let raw = explicit_proxy.unwrap_or("").trim();
    let host_port = if !raw.is_empty() {
        parse_proxy_host_or_port(raw)?.1
    } else {
        let detected = tokio::task::spawn_blocking(detect_host_proxies)
            .await
            .unwrap_or_default();
        detected
            .first()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "未能自動偵測到宿主機本地代理監聽端口，請先啟動 Clash / Mihomo / v2rayN 等代理程式，或手動填入端口號（如 7897 / 7890 / 10808）"
                )
            })?
            .port
    };

    let listening = tokio::task::spawn_blocking(move || is_local_tcp_port_listening(host_port))
        .await
        .unwrap_or(false);
    if !listening {
        anyhow::bail!(
            "宿主機 127.0.0.1:{host_port} 未偵測到監聽，請確認代理軟體已啟動且代理端口為 {host_port}"
        );
    }
    Ok(host_port)
}

pub fn normalize_socksdroid_scope(raw: Option<&str>) -> &'static str {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("all") => "all",
        Some("bypass_cn") => "bypass_cn",
        _ => "mm_and_gms",
    }
}

/// Returns `(per_app, bypass_mode, app_list)` for a normalized SocksDroid scope.
pub fn socksdroid_scope_spec(scope: &str) -> (bool, bool, Vec<&'static str>) {
    match scope {
        "all" => (false, false, Vec::new()),
        "bypass_cn" => (true, true, SOCKSDROID_BYPASS_CN_PACKAGES.to_vec()),
        _ => (true, false, TPROXY_MM_GMS_PACKAGES.to_vec()),
    }
}

/// Renders an Android SharedPreferences `profile.xml` for `net.typeblog.socks` (`SocksDroid`)
/// with a dedicated `"Ephemeris"` profile (`127.0.0.1:<host_port>`, TCP DNS `8.8.8.8:53`,
/// `Connect on Boot = true`, and per-app package list per `scope`).
pub fn render_socksdroid_profile_xml(host_port: u16, scope: &str) -> String {
    let (per_app, bypass_mode, pkgs) = socksdroid_scope_spec(scope);
    let app_list_escaped = escape_xml_text(&pkgs.join("\n"));
    format!(
        "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n\
         <map>\n\
             <string name=\"profile\">Ephemeris</string>\n\
             <string name=\"last_profile\">Ephemeris</string>\n\
             <string name=\"Ephemerisserver\">127.0.0.1</string>\n\
             <int name=\"Ephemerisport\" value=\"{host_port}\" />\n\
             <string name=\"Ephemerisroute\">all</string>\n\
             <string name=\"Ephemerisdns\">8.8.8.8</string>\n\
             <int name=\"Ephemerisdns_port\" value=\"53\" />\n\
             <boolean name=\"Ephemerisperapp\" value=\"{per_app}\" />\n\
             <boolean name=\"Ephemerisappbypass\" value=\"{bypass_mode}\" />\n\
             <string name=\"Ephemerisapplist\">{app_list_escaped}</string>\n\
             <boolean name=\"Ephemerisipv6\" value=\"false\" />\n\
             <boolean name=\"Ephemerisudp\" value=\"false\" />\n\
             <boolean name=\"Ephemerisauto\" value=\"true\" />\n\
         </map>\n"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiNode {
    pub text: String,
    pub resource_id: String,
    pub class_name: String,
    pub package: String,
    pub checked: bool,
    pub enabled: bool,
    pub bounds: (i32, i32, i32, i32),
}

impl UiNode {
    pub fn center(&self) -> (i32, i32) {
        (
            (self.bounds.0 + self.bounds.2) / 2,
            (self.bounds.1 + self.bounds.3) / 2,
        )
    }
}

fn unescape_xml_attr(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#10;", "\n")
}

fn extract_xml_attr(tag: &str, attr_name: &str) -> Option<String> {
    let needle = format!("{attr_name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(unescape_xml_attr(&rest[..end]))
}

fn parse_ui_bounds(raw: &str) -> Option<(i32, i32, i32, i32)> {
    // Format: "[x1,y1][x2,y2]"
    let trimmed = raw.trim();
    let mid = trimmed.find("][")?;
    let first = trimmed.strip_prefix('[')?.get(..mid - 1)?;
    let second = trimmed.get(mid + 2..)?.strip_suffix(']')?;
    let (x1, y1) = first.split_once(',')?;
    let (x2, y2) = second.split_once(',')?;
    Some((
        x1.trim().parse().ok()?,
        y1.trim().parse().ok()?,
        x2.trim().parse().ok()?,
        y2.trim().parse().ok()?,
    ))
}

/// Parses `<node ...>` elements from Android `uiautomator dump` XML output.
pub fn parse_uiautomator_nodes(xml: &str) -> Vec<UiNode> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<node ") {
        let after = &rest[pos + 6..];
        let Some(end) = after.find('>') else {
            break;
        };
        let tag = &after[..end];
        if let Some(bounds) = extract_xml_attr(tag, "bounds").and_then(|b| parse_ui_bounds(&b)) {
            out.push(UiNode {
                text: extract_xml_attr(tag, "text").unwrap_or_default(),
                resource_id: extract_xml_attr(tag, "resource-id").unwrap_or_default(),
                class_name: extract_xml_attr(tag, "class").unwrap_or_default(),
                package: extract_xml_attr(tag, "package").unwrap_or_default(),
                checked: extract_xml_attr(tag, "checked").as_deref() == Some("true"),
                enabled: extract_xml_attr(tag, "enabled").as_deref() != Some("false"),
                bounds,
            });
        }
        rest = &after[end + 1..];
    }
    out
}

/// Finds the `android.widget.CheckBox` aligned with a preference row titled `title`.
pub fn find_checkbox_for_pref_title<'a>(nodes: &'a [UiNode], title: &str) -> Option<&'a UiNode> {
    let label = nodes.iter().find(|n| n.text == title)?;
    let label_cy = label.center().1;
    nodes
        .iter()
        .filter(|n| {
            n.class_name == "android.widget.CheckBox" && (n.center().1 - label_cy).abs() <= 90
        })
        .min_by_key(|n| (n.center().1 - label_cy).abs())
}

async fn resolve_package_display_id(serial: &str, pkg: &str) -> Option<i32> {
    let dump = run_adb_command(
        None,
        &["-s", serial, "shell", "dumpsys", "activity", "activities"],
        Duration::from_secs(6),
    )
    .await
    .ok()?;
    parse_resumed_packages(&dump)
        .into_iter()
        .find(|(_, p)| p == pkg)
        .map(|(id, _)| id)
}

async fn adb_input_on_display(
    serial: &str,
    display_id: Option<i32>,
    input_args: &[&str],
) -> Result<String> {
    let mut args: Vec<String> = vec!["-s".into(), serial.into(), "shell".into(), "input".into()];
    if let Some(d) = display_id.filter(|&id| id > 0) {
        args.push("-d".into());
        args.push(d.to_string());
    }
    for a in input_args {
        args.push((*a).to_owned());
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_adb_command(None, &arg_refs, Duration::from_secs(8))
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))
}

async fn dump_ui_nodes(serial: &str) -> Result<Vec<UiNode>> {
    let out = run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "uiautomator dump /sdcard/ephemeris_ui.xml >/dev/null 2>&1 && cat /sdcard/ephemeris_ui.xml && rm -f /sdcard/ephemeris_ui.xml",
        ],
        Duration::from_secs(12),
    )
    .await
    .map_err(|e| anyhow::anyhow!("uiautomator dump 失敗: {e}"))?;
    let nodes = parse_uiautomator_nodes(&out);
    if nodes.is_empty() {
        anyhow::bail!("uiautomator dump 未回傳任何介面節點");
    }
    Ok(nodes)
}

async fn configure_socksdroid_via_root(
    serial: &str,
    root_mode: &AdbRootMode,
    host_port: u16,
    scope: &str,
    data_root: &Path,
) -> Result<()> {
    let _ = run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "am",
            "force-stop",
            SOCKSDROID_PACKAGE,
        ],
        Duration::from_secs(8),
    )
    .await;

    let tmp_dir = data_root.join("toolkit").join("tproxy_tmp");
    std::fs::create_dir_all(&tmp_dir)?;
    let xml = render_socksdroid_profile_xml(host_port, scope);
    let xml_local = tmp_dir.join("ephemeris_socksdroid_profile.xml");
    std::fs::write(&xml_local, xml.as_bytes())?;

    let apply_script = format!(
        "#!/system/bin/sh\nset -e\n\
         PKG_DIR=/data/user/0/{SOCKSDROID_PACKAGE}\n\
         if [ ! -d \"$PKG_DIR\" ]; then PKG_DIR=/data/data/{SOCKSDROID_PACKAGE}; fi\n\
         UID_VAL=$(stat -c %u \"$PKG_DIR\" 2>/dev/null || true)\n\
         mkdir -p \"$PKG_DIR/shared_prefs\"\n\
         cp {SOCKSDROID_REMOTE_PREF_TMP} \"$PKG_DIR/shared_prefs/profile.xml\"\n\
         if [ -n \"$UID_VAL\" ]; then\n\
           chown \"$UID_VAL:$UID_VAL\" \"$PKG_DIR/shared_prefs\" \"$PKG_DIR/shared_prefs/profile.xml\"\n\
         fi\n\
         chmod 660 \"$PKG_DIR/shared_prefs/profile.xml\"\n\
         restorecon \"$PKG_DIR/shared_prefs/profile.xml\" 2>/dev/null || true\n\
         appops set {SOCKSDROID_PACKAGE} ACTIVATE_VPN allow 2>/dev/null || true\n\
         echo EPH_SD_PREF_OK\n"
    );
    let sh_local = tmp_dir.join("ephemeris_socksdroid_apply.sh");
    std::fs::write(&sh_local, apply_script.as_bytes())?;

    let xml_s = xml_local.to_string_lossy().into_owned();
    let sh_s = sh_local.to_string_lossy().into_owned();
    run_adb_command(
        None,
        &["-s", serial, "push", &xml_s, SOCKSDROID_REMOTE_PREF_TMP],
        Duration::from_secs(10),
    )
    .await
    .context("推送 SocksDroid 設定檔失敗")?;
    run_adb_command(
        None,
        &["-s", serial, "push", &sh_s, SOCKSDROID_REMOTE_APPLY_SH],
        Duration::from_secs(10),
    )
    .await
    .context("推送 SocksDroid 寫入腳本失敗")?;

    let out = run_adb_root_shell(
        serial,
        root_mode,
        &format!("sh {SOCKSDROID_REMOTE_APPLY_SH}"),
        Duration::from_secs(12),
    )
    .await?;
    if !out.contains("EPH_SD_PREF_OK") {
        anyhow::bail!(
            "寫入 SocksDroid SharedPreferences 未回報成功：{}",
            out.trim()
        );
    }
    Ok(())
}

async fn ui_edit_socksdroid_pref(
    serial: &str,
    display_id: Option<i32>,
    title: &str,
    lines: &[&str],
) -> Result<()> {
    let mut found_node = None;
    for attempt in 0..4 {
        let nodes = dump_ui_nodes(serial).await?;
        if let Some(n) = nodes.into_iter().find(|n| n.text == title) {
            found_node = Some(n);
            break;
        }
        if attempt < 3 {
            let _ = adb_input_on_display(
                serial,
                display_id,
                &["swipe", "500", "820", "500", "220", "280"],
            )
            .await;
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }
    let Some(target) = found_node else {
        anyhow::bail!("在 SocksDroid 畫面找不到 `{title}` 選項");
    };
    let (cx, cy) = target.center();
    adb_input_on_display(
        serial,
        display_id,
        &["tap", &cx.to_string(), &cy.to_string()],
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(450)).await;

    let dlg_nodes = dump_ui_nodes(serial).await?;
    let Some(edit_node) = dlg_nodes
        .iter()
        .find(|n| n.resource_id == "android:id/edit" || n.class_name == "android.widget.EditText")
    else {
        anyhow::bail!("點擊 `{title}` 後未彈出輸入對話框");
    };
    let (ex, ey) = edit_node.center();
    let _ = adb_input_on_display(
        serial,
        display_id,
        &["tap", &ex.to_string(), &ey.to_string()],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(180)).await;

    // Select all (Ctrl+A) and delete; also handle older Android builds without keycombination
    let _ = adb_input_on_display(serial, display_id, &["keycombination", "113", "29"]).await;
    let _ = adb_input_on_display(serial, display_id, &["keyevent", "67"]).await;
    tokio::time::sleep(Duration::from_millis(120)).await;

    if let Ok(check_nodes) = dump_ui_nodes(serial).await {
        if let Some(ed) = check_nodes.iter().find(|n| {
            n.resource_id == "android:id/edit" || n.class_name == "android.widget.EditText"
        }) {
            let leftover_chars = ed.text.chars().count();
            if leftover_chars > 0 && leftover_chars <= 220 {
                let _ = adb_input_on_display(serial, display_id, &["keyevent", "123"]).await;
                let dels = vec!["67"; leftover_chars.min(80)];
                let mut args = vec!["keyevent"];
                args.extend(dels);
                let _ = adb_input_on_display(serial, display_id, &args).await;
            }
        }
    }

    for (idx, line) in lines.iter().enumerate() {
        if !line.is_empty() {
            adb_input_on_display(serial, display_id, &["text", line]).await?;
        }
        if idx + 1 < lines.len() {
            adb_input_on_display(serial, display_id, &["keyevent", "66"]).await?;
        }
    }
    tokio::time::sleep(Duration::from_millis(200)).await;

    let ok_nodes = dump_ui_nodes(serial).await?;
    let Some(ok_btn) = ok_nodes
        .iter()
        .find(|n| n.resource_id == "android:id/button1")
    else {
        anyhow::bail!("找不到 `{title}` 對話框的確定按鈕");
    };
    let (ox, oy) = ok_btn.center();
    adb_input_on_display(
        serial,
        display_id,
        &["tap", &ox.to_string(), &oy.to_string()],
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(350)).await;
    Ok(())
}

async fn ui_set_socksdroid_checkbox(
    serial: &str,
    display_id: Option<i32>,
    title: &str,
    want_checked: bool,
) -> Result<()> {
    for attempt in 0..4 {
        let nodes = dump_ui_nodes(serial).await?;
        if let Some(cb) = find_checkbox_for_pref_title(&nodes, title) {
            if cb.checked != want_checked {
                let (cx, cy) = cb.center();
                adb_input_on_display(
                    serial,
                    display_id,
                    &["tap", &cx.to_string(), &cy.to_string()],
                )
                .await?;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            return Ok(());
        }
        if attempt < 3 {
            let _ = adb_input_on_display(
                serial,
                display_id,
                &["swipe", "500", "820", "500", "220", "280"],
            )
            .await;
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
    }
    anyhow::bail!("在 SocksDroid 畫面找不到 `{title}` 勾選框")
}

async fn configure_socksdroid_via_ui(serial: &str, host_port: u16, scope: &str) -> Result<()> {
    let _ = run_adb_command(
        None,
        &[
            "-s",
            serial,
            "shell",
            "am",
            "start",
            "-n",
            "net.typeblog.socks/.MainActivity",
        ],
        Duration::from_secs(10),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let display_id = resolve_package_display_id(serial, SOCKSDROID_PACKAGE).await;

    // If VPN switch is currently ON, toggle it OFF so preference edits apply cleanly on reconnect
    if let Ok(nodes) = dump_ui_nodes(serial).await {
        if let Some(sw) = nodes
            .iter()
            .find(|n| n.resource_id == "net.typeblog.socks:id/switch_action_button")
        {
            if sw.checked {
                let (sx, sy) = sw.center();
                let _ = adb_input_on_display(
                    serial,
                    display_id,
                    &["tap", &sx.to_string(), &sy.to_string()],
                )
                .await;
                tokio::time::sleep(Duration::from_millis(800)).await;
            }
        }
    }

    // Ensure scrolled to top for Connection settings
    let _ = adb_input_on_display(
        serial,
        display_id,
        &["swipe", "500", "220", "500", "880", "250"],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let port_str = host_port.to_string();
    ui_edit_socksdroid_pref(serial, display_id, "Server IP", &["127.0.0.1"]).await?;
    ui_edit_socksdroid_pref(serial, display_id, "Server Port", &[&port_str]).await?;

    // Scroll to Advanced settings
    let _ = adb_input_on_display(
        serial,
        display_id,
        &["swipe", "500", "850", "500", "180", "300"],
    )
    .await;
    tokio::time::sleep(Duration::from_millis(350)).await;

    let (per_app, bypass_mode, pkgs) = socksdroid_scope_spec(scope);
    let _ = ui_set_socksdroid_checkbox(serial, display_id, "Connect on Boot", true).await;
    ui_set_socksdroid_checkbox(serial, display_id, "Per-app Proxy", per_app).await?;
    if per_app {
        ui_set_socksdroid_checkbox(serial, display_id, "Bypass Mode", bypass_mode).await?;
        ui_edit_socksdroid_pref(serial, display_id, "App List", &pkgs).await?;
    }
    Ok(())
}

async fn auto_toggle_socksdroid_vpn(serial: &str) -> bool {
    let display_id = resolve_package_display_id(serial, SOCKSDROID_PACKAGE).await;
    for _ in 0..6 {
        if let Ok(nodes) = dump_ui_nodes(serial).await {
            if let Some(sw) = nodes
                .iter()
                .find(|n| n.resource_id == "net.typeblog.socks:id/switch_action_button")
            {
                if sw.checked {
                    return true;
                }
                if sw.enabled {
                    let (sx, sy) = sw.center();
                    let _ = adb_input_on_display(
                        serial,
                        display_id,
                        &["tap", &sx.to_string(), &sy.to_string()],
                    )
                    .await;
                    tokio::time::sleep(Duration::from_millis(950)).await;

                    // Auto-confirm Android's system VPN consent dialog if shown
                    if let Ok(consent_nodes) = dump_ui_nodes(serial).await {
                        if let Some(ok_btn) = consent_nodes.iter().find(|n| {
                            n.resource_id == "android:id/button1"
                                && (n.package.contains("vpndialog") || n.package == "android")
                        }) {
                            let (ox, oy) = ok_btn.center();
                            let _ = adb_input_on_display(
                                serial,
                                display_id,
                                &["tap", &ox.to_string(), &oy.to_string()],
                            )
                            .await;
                            tokio::time::sleep(Duration::from_millis(1000)).await;
                        }
                    }

                    if let Ok(after_nodes) = dump_ui_nodes(serial).await {
                        if after_nodes.iter().any(|n| {
                            n.resource_id == "net.typeblog.socks:id/switch_action_button"
                                && n.checked
                        }) {
                            return true;
                        }
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    false
}

/// Solution 2: One-click setup combining `adb reverse` + lightweight in-emulator VPN app
/// (`SocksDroid` / `SuperProxy`), with automatic SocksDroid profile configuration (Root fast-path
/// or non-root UI automation) and automatic VPN switch toggle.
pub async fn setup_vpn_app_proxy_with_progress(
    params: &ToolkitVpnAppProxyParams,
    data_root: &Path,
    events_tx: Option<&broadcast::Sender<RpcNotification>>,
) -> Result<ToolkitVpnAppProxyResult> {
    let scope = normalize_socksdroid_scope(params.scope.as_deref()).to_owned();
    let mut reporter = ToolkitProgressReporter::new(
        events_tx,
        "方案二：ADB 反向隧道 + SocksDroid 全自動配置",
        &params.device_uri,
        vec![
            ("connect", "連接與偵測代理"),
            ("reverse", "建立反向隧道"),
            ("app", "檢查/安裝代理工具"),
            ("configure", "自動寫入配置"),
            ("launch", "啟動並開啟 VPN"),
        ],
    );

    reporter.stage(
        "connect",
        0.08,
        None,
        format!("正在連接 {} 並核對宿主機代理端口...", params.device_uri),
        None,
    );
    let serial = match resolve_device_adb_serial(&params.device_uri).await {
        Ok(s) => s,
        Err(e) => {
            let msg = format!("無法解析裝置 ADB 序號: {} ({e})", params.device_uri);
            reporter.failed(&msg);
            anyhow::bail!(msg);
        }
    };

    let host_port = match resolve_listening_host_proxy_port(params.proxy_host_port.as_deref()).await
    {
        Ok(p) => p,
        Err(e) => {
            reporter.failed(e.to_string());
            return Err(e);
        }
    };

    // Probe Root BEFORE establishing `adb reverse` so an `adb root` adbd restart cannot drop the tunnel.
    let pre_root_mode = if params.auto_configure {
        detect_adb_root_mode_with_diag(&serial, true).await.0
    } else {
        None
    };

    reporter.stage(
        "reverse",
        0.22,
        None,
        format!("正在建立 ADB 反向隧道 tcp:{host_port} -> 宿主機 127.0.0.1:{host_port}..."),
        None,
    );
    let tcp_spec = format!("tcp:{host_port}");
    if let Err(e) = run_adb_command(
        None,
        &["-s", &serial, "reverse", &tcp_spec, &tcp_spec],
        Duration::from_secs(10),
    )
    .await
    {
        let msg = format!("建立 adb reverse {tcp_spec} 失敗：{e}");
        reporter.failed(&msg);
        anyhow::bail!(msg);
    }

    reporter.stage(
        "app",
        0.38,
        None,
        "正在檢查模擬器是否已安裝 SocksDroid / SuperProxy...",
        None,
    );
    let pkgs_raw = run_adb_command(
        None,
        &["-s", &serial, "shell", "pm", "list", "packages"],
        Duration::from_secs(10),
    )
    .await
    .unwrap_or_default();
    let installed = parse_installed_packages(&pkgs_raw);

    let (app_pkg, app_name, installed_now) = if installed.contains(SOCKSDROID_PACKAGE) {
        (
            SOCKSDROID_PACKAGE.to_owned(),
            "SocksDroid".to_owned(),
            false,
        )
    } else if installed.contains(SUPERPROXY_PACKAGE) {
        (
            SUPERPROXY_PACKAGE.to_owned(),
            "SuperProxy".to_owned(),
            false,
        )
    } else if params.auto_install {
        let dl_proxy = params
            .download_proxy_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| Some(format!("http://127.0.0.1:{host_port}")));
        reporter.stage(
            "app",
            0.46,
            None,
            "模擬器尚未安裝輕量代理 App，正在自動下載並安裝開源 SocksDroid (~790KB)...",
            None,
        );
        install_preset_with_progress(
            &ToolkitInstallPresetParams {
                device_uri: params.device_uri.clone(),
                preset_id: "socksdroid".into(),
                proxy_url: dl_proxy,
                auto_launch: false,
            },
            data_root,
            events_tx,
        )
        .await
        .context("自動安裝 SocksDroid 失敗（可先於瀏覽器下載 APK 後在下方本地安裝器裝入）")?;
        (SOCKSDROID_PACKAGE.to_owned(), "SocksDroid".to_owned(), true)
    } else {
        let msg = "模擬器尚未安裝 SocksDroid 或 SuperProxy；請勾選自動安裝，或點擊下方預設先安裝 SocksDroid。";
        reporter.failed(msg);
        anyhow::bail!(msg);
    };

    let mut configured = false;
    let mut config_method = "manual".to_owned();
    let mut config_note = String::new();

    if app_pkg == SOCKSDROID_PACKAGE && params.auto_configure {
        if let Some(ref mode) = pre_root_mode {
            reporter.stage(
                "configure",
                0.68,
                None,
                format!("偵測到模擬器 Root 權限，正在直接寫入 SocksDroid 配置（127.0.0.1:{host_port}）..."),
                None,
            );
            match configure_socksdroid_via_root(&serial, mode, host_port, &scope, data_root).await {
                Ok(()) => {
                    configured = true;
                    config_method = "root_prefs".to_owned();
                }
                Err(e) => {
                    log_warn(
                        "toolkit",
                        format!("Root 寫入 SocksDroid 失敗，回退 UI 自動填表：{e}"),
                    );
                }
            }
        }
        if !configured {
            reporter.stage(
                "configure",
                0.70,
                None,
                format!("正在透過無障礙 UI 自動填入 SocksDroid 設定（127.0.0.1:{host_port} + 分應用包名）..."),
                None,
            );
            match configure_socksdroid_via_ui(&serial, host_port, &scope).await {
                Ok(()) => {
                    configured = true;
                    config_method = "ui_auto".to_owned();
                }
                Err(e) => {
                    log_warn("toolkit", format!("SocksDroid UI 自動填表未完成：{e}"));
                    config_note = format!("（自動填表未完整：{e}，請手動核對 Server IP=127.0.0.1 / Port={host_port}）");
                }
            }
        }
    }

    reporter.stage(
        "launch",
        0.88,
        None,
        format!("正在啟動 {app_name} 並嘗試開啟 VPN 開關..."),
        None,
    );
    if app_pkg == SOCKSDROID_PACKAGE {
        let _ = run_adb_command(
            None,
            &[
                "-s",
                &serial,
                "shell",
                "am",
                "start",
                "-n",
                "net.typeblog.socks/.MainActivity",
            ],
            Duration::from_secs(10),
        )
        .await;
    } else {
        let _ = launch_package_by_monkey(&serial, &app_pkg).await;
    }

    let mut vpn_connected = false;
    if app_pkg == SOCKSDROID_PACKAGE && params.auto_connect {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        vpn_connected = auto_toggle_socksdroid_vpn(&serial).await;
    }

    let scope_label = match scope.as_str() {
        "all" => "全模擬器流量",
        "bypass_cn" => "全模擬器（繞過 FGO 國服）",
        _ => "僅代理 MM + Google/市場",
    };

    let msg = if configured && vpn_connected {
        format!(
            "方案二已全自動配置並開啟 VPN！已透過{}寫入 127.0.0.1:{host_port}（DNS 8.8.8.8:53 · {scope_label} · 開機自動連線）並已撥開開關{}，現在可直接登入 MementoMori！",
            if config_method == "root_prefs" {
                " Root 快速寫入"
            } else {
                "免 Root 自動填表"
            },
            if installed_now { "（本次已自動安裝 SocksDroid）" } else { "" }
        )
    } else if configured {
        format!(
            "方案二已完成一鍵配置！已寫入 127.0.0.1:{host_port}（DNS 8.8.8.8:53 · {scope_label}）並拉起 {app_name}{}。請在模擬器點一下右上角開關（首次需確認一次系統 VPN 授權）即可登入 MementoMori！",
            if installed_now { "（本次已自動安裝）" } else { "" }
        )
    } else {
        format!(
            "已建立 ADB 反向隧道 127.0.0.1:{host_port} 並拉起 {app_name}{}{}。請於 {app_name} 確認 Server IP = 127.0.0.1、Port = {host_port} 後點開開關即可。",
            if installed_now { "（本次已自動安裝）" } else { "" },
            config_note
        )
    };
    reporter.done(&msg);
    log_info("toolkit", &msg);

    Ok(ToolkitVpnAppProxyResult {
        ok: true,
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        app_package: app_pkg,
        app_name,
        installed_now,
        reverse_port: host_port,
        server_address: "127.0.0.1".into(),
        configured,
        config_method,
        vpn_connected,
        scope,
        message: msg,
    })
}

/// Maps Android `ro.product.cpu.abi` to the official `SagerNet/sing-box` Android release arch name.
pub fn map_android_abi_to_singbox_arch(cpu_abi: &str) -> Result<&'static str> {
    let norm = cpu_abi.trim().to_ascii_lowercase();
    match norm.as_str() {
        "x86_64" | "amd64" => Ok("amd64"),
        "arm64-v8a" | "aarch64" | "arm64" => Ok("arm64"),
        "armeabi-v7a" | "armeabi" | "arm" => Ok("arm"),
        "x86" | "i686" | "386" => Ok("386"),
        other => anyhow::bail!(
            "不支援的模擬器 CPU 架構 `{other}`（支援 x86_64 / arm64-v8a / armeabi-v7a / x86）"
        ),
    }
}

pub fn singbox_android_download_url(arch: &str) -> String {
    format!(
        "https://github.com/SagerNet/sing-box/releases/download/v{SING_BOX_VERSION}/sing-box-{SING_BOX_VERSION}-android-{arch}.tar.gz"
    )
}

/// Generates a `sing-box` v1.14-compatible transparent redirect + optional DNS hijack JSON config
/// forwarding traffic over `adb reverse` (`127.0.0.1:<host_port>`).
pub fn render_singbox_tproxy_config(host_port: u16, protocol: &str, hijack_dns: bool) -> String {
    let outbound =
        if protocol.eq_ignore_ascii_case("socks") || protocol.eq_ignore_ascii_case("socks5") {
            serde_json::json!({
                "type": "socks",
                "tag": "proxy",
                "server": "127.0.0.1",
                "server_port": host_port,
                "version": "5"
            })
        } else {
            serde_json::json!({
                "type": "http",
                "tag": "proxy",
                "server": "127.0.0.1",
                "server_port": host_port
            })
        };

    let mut inbounds = vec![serde_json::json!({
        "type": "redirect",
        "tag": "redirect-in",
        "listen": "0.0.0.0",
        "listen_port": TPROXY_REDIRECT_PORT
    })];
    let mut rules = vec![serde_json::json!({
        "action": "sniff",
        "sniffer": ["dns", "tls", "http"],
        "timeout": "300ms"
    })];

    let cfg = if hijack_dns {
        inbounds.push(serde_json::json!({
            "type": "direct",
            "tag": "dns-in",
            "listen": "0.0.0.0",
            "listen_port": TPROXY_DNS_PORT,
            "override_address": "8.8.8.8",
            "override_port": 53
        }));
        rules.push(serde_json::json!({
            "protocol": "dns",
            "action": "hijack-dns"
        }));
        serde_json::json!({
            "log": { "level": "info", "timestamp": true },
            "dns": {
                "servers": [
                    {
                        "tag": "remote-dns",
                        "type": "tcp",
                        "server": "8.8.8.8",
                        "server_port": 53,
                        "detour": "proxy"
                    }
                ],
                "final": "remote-dns"
            },
            "inbounds": inbounds,
            "outbounds": [
                outbound,
                { "type": "direct", "tag": "direct" }
            ],
            "route": {
                "rules": rules,
                "final": "proxy"
            }
        })
    } else {
        serde_json::json!({
            "log": { "level": "info", "timestamp": true },
            "inbounds": inbounds,
            "outbounds": [
                outbound,
                { "type": "direct", "tag": "direct" }
            ],
            "route": {
                "rules": rules,
                "final": "proxy"
            }
        })
    };

    serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| "{}".to_owned())
}

/// Parses `adb shell pm list packages -U` output (`package:<pkg> uid:<uid>`) for target packages.
pub fn parse_android_package_uids(pm_output: &str, target_packages: &[&str]) -> Vec<(String, u32)> {
    let target_set: HashSet<&str> = target_packages.iter().copied().collect();
    let mut seen_uids = HashSet::new();
    let mut out = Vec::new();
    for line in pm_output.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("package:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(pkg) = parts.next() else {
            continue;
        };
        if !target_set.contains(pkg) {
            continue;
        }
        for tok in parts {
            if let Some(uid_raw) = tok.strip_prefix("uid:") {
                let first_uid = uid_raw.split(',').next().unwrap_or("");
                if let Ok(uid) = first_uid.parse::<u32>() {
                    if uid > 0 && seen_uids.insert(uid) {
                        out.push((pkg.to_owned(), uid));
                    }
                }
            }
        }
    }
    out
}

/// Builds an idempotent cleanup shell script for the root transparent proxy inside Android.
pub fn build_tproxy_down_script() -> String {
    format!(
        "#!/system/bin/sh\n\
         while iptables -t nat -D OUTPUT -j {TPROXY_IPTABLES_CHAIN} 2>/dev/null; do :; done\n\
         iptables -t nat -F {TPROXY_IPTABLES_CHAIN} 2>/dev/null || true\n\
         iptables -t nat -X {TPROXY_IPTABLES_CHAIN} 2>/dev/null || true\n\
         if [ -f {SING_BOX_REMOTE_PID} ]; then\n\
           OLD_PID=$(cat {SING_BOX_REMOTE_PID} 2>/dev/null)\n\
           if [ -n \"$OLD_PID\" ]; then kill \"$OLD_PID\" 2>/dev/null || true; fi\n\
           rm -f {SING_BOX_REMOTE_PID}\n\
         fi\n\
         pkill -f '{SING_BOX_REMOTE_BIN}' 2>/dev/null || true\n\
         rm -f {SING_BOX_REMOTE_STATE}\n\
         echo EPH_TPROXY_STOPPED\n"
    )
}

/// Builds an atomic startup + iptables apply shell script for the root transparent proxy inside Android.
pub fn build_tproxy_up_script(uids: &[u32], scope_all: bool, hijack_dns: bool) -> String {
    let mut s = String::new();
    s.push_str("#!/system/bin/sh\nset -e\n");
    s.push_str(&format!(
        "chmod 755 {SING_BOX_REMOTE_BIN}\n\
         {SING_BOX_REMOTE_BIN} check -c {SING_BOX_REMOTE_CFG}\n\
         while iptables -t nat -D OUTPUT -j {TPROXY_IPTABLES_CHAIN} 2>/dev/null; do :; done\n\
         iptables -t nat -F {TPROXY_IPTABLES_CHAIN} 2>/dev/null || true\n\
         iptables -t nat -X {TPROXY_IPTABLES_CHAIN} 2>/dev/null || true\n\
         if [ -f {SING_BOX_REMOTE_PID} ]; then\n\
           OLD_PID=$(cat {SING_BOX_REMOTE_PID} 2>/dev/null)\n\
           if [ -n \"$OLD_PID\" ]; then kill \"$OLD_PID\" 2>/dev/null || true; fi\n\
         fi\n\
         pkill -f '{SING_BOX_REMOTE_BIN}' 2>/dev/null || true\n\
         sleep 1\n\
         nohup {SING_BOX_REMOTE_BIN} run -c {SING_BOX_REMOTE_CFG} </dev/null >{SING_BOX_REMOTE_LOG} 2>&1 &\n\
         SB_PID=$!\n\
         echo \"$SB_PID\" > {SING_BOX_REMOTE_PID}\n\
         sleep 1\n\
         if ! kill -0 \"$SB_PID\" 2>/dev/null; then\n\
           echo 'EPH_SINGBOX_DIED'\n\
           tail -n 30 {SING_BOX_REMOTE_LOG} 2>/dev/null || true\n\
           exit 1\n\
         fi\n\
         iptables -t nat -N {TPROXY_IPTABLES_CHAIN}\n\
         iptables -t nat -A {TPROXY_IPTABLES_CHAIN} -d 127.0.0.0/8 -j RETURN\n"
    ));

    if hijack_dns {
        s.push_str(&format!(
            "iptables -t nat -A {TPROXY_IPTABLES_CHAIN} -p udp --dport 53 -j REDIRECT --to-ports {TPROXY_DNS_PORT}\n"
        ));
    }

    for cidr in [
        "0.0.0.0/8",
        "10.0.0.0/8",
        "100.64.0.0/10",
        "169.254.0.0/16",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "224.0.0.0/4",
        "240.0.0.0/4",
    ] {
        s.push_str(&format!(
            "iptables -t nat -A {TPROXY_IPTABLES_CHAIN} -d {cidr} -j RETURN\n"
        ));
    }

    if scope_all {
        s.push_str(&format!(
            "iptables -t nat -A {TPROXY_IPTABLES_CHAIN} -p tcp -j REDIRECT --to-ports {TPROXY_REDIRECT_PORT}\n"
        ));
    } else {
        for &uid in uids {
            s.push_str(&format!(
                "iptables -t nat -A {TPROXY_IPTABLES_CHAIN} -m owner --uid-owner {uid} -p tcp -j REDIRECT --to-ports {TPROXY_REDIRECT_PORT}\n"
            ));
        }
    }

    s.push_str(&format!(
        "iptables -t nat -I OUTPUT 1 -j {TPROXY_IPTABLES_CHAIN}\n\
         echo EPH_TPROXY_STARTED\n"
    ));
    s
}

/// Extracts the `sing-box` ELF binary from a `.tar.gz` release archive and verifies ELF magic.
pub fn extract_singbox_binary_from_targz(archive_path: &Path, out_path: &Path) -> Result<()> {
    let file = std::fs::File::open(archive_path)
        .with_context(|| format!("無法讀取壓縮檔: {}", archive_path.display()))?;
    let gz = GzDecoder::new(file);
    let mut archive = tar::Archive::new(gz);

    let tmp_out = out_path.with_extension("tmp");
    let mut extracted = false;
    for entry_res in archive.entries()? {
        let mut entry = entry_res?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?;
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if fname == "sing-box" {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out_file = std::fs::File::create(&tmp_out)?;
            std::io::copy(&mut entry, &mut out_file)?;
            extracted = true;
            break;
        }
    }

    if !extracted {
        let _ = std::fs::remove_file(&tmp_out);
        anyhow::bail!("壓縮檔中未找到 `sing-box` 執行檔");
    }

    let mut head = [0u8; 4];
    {
        let mut f = std::fs::File::open(&tmp_out)?;
        f.read_exact(&mut head)
            .context("解壓出的 sing-box 檔案過小")?;
    }
    if &head != ELF_MAGIC {
        let _ = std::fs::remove_file(&tmp_out);
        anyhow::bail!("解壓出的 sing-box 不是有效的 Android/Linux ELF 執行檔");
    }

    if out_path.exists() {
        let _ = std::fs::remove_file(out_path);
    }
    std::fs::rename(&tmp_out, out_path)?;
    Ok(())
}

async fn download_gzip_archive_to_cache(
    url: &str,
    proxy_url: Option<&str>,
    downloads_dir: &Path,
    filename_hint: &str,
    reporter: &mut ToolkitProgressReporter<'_>,
) -> Result<PathBuf> {
    use std::io::Write;

    std::fs::create_dir_all(downloads_dir)?;
    let mut client_builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(900))
        .user_agent("EphemerisToolkit/1.0");
    if let Some(proxy_raw) = proxy_url.map(str::trim).filter(|s| !s.is_empty()) {
        let proxy = reqwest::Proxy::all(proxy_raw)
            .with_context(|| format!("無效的下載代理地址：{proxy_raw}"))?;
        client_builder = client_builder.proxy(proxy);
    }
    let client = client_builder.build()?;

    reporter.stage(
        "binary",
        0.30,
        Some(0.0),
        format!("首次啟用需下載官方 sing-box Android 核心：{url}"),
        None,
    );
    let mut resp = client
        .get(url)
        .send()
        .await
        .with_context(|| format!("下載 sing-box 失敗：{url}"))?;
    if !resp.status().is_success() {
        anyhow::bail!("下載 sing-box 回應 HTTP {}", resp.status().as_u16());
    }
    let total_len = resp.content_length();
    let out_path = downloads_dir.join(filename_hint);
    let part_path = downloads_dir.join(format!("{filename_hint}.part"));
    let started = Instant::now();

    let res: Result<u64> = async {
        let file = std::fs::File::create(&part_path)?;
        let mut writer = std::io::BufWriter::with_capacity(256 * 1024, file);
        let mut magic_buf = Vec::with_capacity(2);
        let mut magic_checked = false;
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now() - Duration::from_secs(1);

        while let Some(chunk) = resp.chunk().await? {
            if !magic_checked {
                let take = (2 - magic_buf.len()).min(chunk.len());
                magic_buf.extend_from_slice(&chunk[..take]);
                if magic_buf.len() == 2 {
                    if magic_buf.as_slice() != GZIP_MAGIC {
                        anyhow::bail!("下載的 sing-box 檔案不是有效的 .tar.gz 壓縮檔");
                    }
                    magic_checked = true;
                }
            }
            writer.write_all(&chunk)?;
            downloaded += chunk.len() as u64;
            if last_emit.elapsed() >= Duration::from_millis(250) {
                last_emit = Instant::now();
                let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                let speed = dl_mb / started.elapsed().as_secs_f64().max(0.05);
                if let Some(total) = total_len.filter(|&t| t > 0) {
                    let frac = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
                    let total_mb = total as f64 / (1024.0 * 1024.0);
                    reporter.stage(
                        "binary",
                        0.30 + frac * 0.35,
                        Some(frac),
                        format!(
                            "正在下載 sing-box Android 核心：{dl_mb:.1} / {total_mb:.1} MB ({:.0}%) · {speed:.1} MB/s",
                            frac * 100.0
                        ),
                        Some((downloaded, Some(total))),
                    );
                } else {
                    reporter.stage(
                        "binary",
                        0.45,
                        None,
                        format!("正在下載 sing-box Android 核心：{dl_mb:.1} MB · {speed:.1} MB/s"),
                        Some((downloaded, None)),
                    );
                }
            }
        }
        if !magic_checked {
            anyhow::bail!("下載的 sing-box 檔案為空或已損毀");
        }
        writer.flush()?;
        Ok(downloaded)
    }
    .await;

    match res {
        Ok(_) => {
            if out_path.exists() {
                let _ = std::fs::remove_file(&out_path);
            }
            std::fs::rename(&part_path, &out_path)?;
            Ok(out_path)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part_path);
            Err(e)
        }
    }
}

async fn ensure_local_singbox_binary(
    arch: &str,
    local_override: Option<&str>,
    download_proxy_url: Option<&str>,
    data_root: &Path,
    reporter: &mut ToolkitProgressReporter<'_>,
) -> Result<PathBuf> {
    let bin_dir = data_root.join("toolkit").join("bin");
    std::fs::create_dir_all(&bin_dir)?;
    let cached_bin = bin_dir.join(format!("sing-box-{SING_BOX_VERSION}-android-{arch}"));

    if let Some(local_raw) = local_override.map(str::trim).filter(|s| !s.is_empty()) {
        let local_path = PathBuf::from(local_raw.trim_matches('"'));
        if !local_path.is_file() {
            anyhow::bail!("指定的本地 sing-box 檔案不存在：{}", local_path.display());
        }
        let mut head = [0u8; 4];
        {
            let mut f = std::fs::File::open(&local_path)?;
            let _ = f.read(&mut head)?;
        }
        if &head == ELF_MAGIC {
            return Ok(local_path);
        }
        if &head[..2] == GZIP_MAGIC {
            extract_singbox_binary_from_targz(&local_path, &cached_bin)?;
            return Ok(cached_bin);
        }
        anyhow::bail!(
            "本地檔案既不是 ELF 執行檔也不是 .tar.gz 壓縮檔：{}",
            local_path.display()
        );
    }

    if cached_bin.is_file() {
        let mut head = [0u8; 4];
        if let Ok(mut f) = std::fs::File::open(&cached_bin) {
            if f.read_exact(&mut head).is_ok() && &head == ELF_MAGIC {
                reporter.stage(
                    "binary",
                    0.55,
                    Some(1.0),
                    format!("已命中本機 sing-box ({arch}) 快取，跳過下載"),
                    None,
                );
                return Ok(cached_bin);
            }
        }
    }

    let url = singbox_android_download_url(arch);
    let downloads_dir = data_root.join("toolkit").join("downloads");
    let fname = format!("sing-box-{SING_BOX_VERSION}-android-{arch}.tar.gz");
    let tgz_path =
        download_gzip_archive_to_cache(&url, download_proxy_url, &downloads_dir, &fname, reporter)
            .await?;

    reporter.stage(
        "binary",
        0.66,
        None,
        "正在解壓 sing-box Android ELF 核心...",
        None,
    );
    let cached_clone = cached_bin.clone();
    tokio::task::spawn_blocking(move || {
        extract_singbox_binary_from_targz(&tgz_path, &cached_clone)
    })
    .await
    .map_err(|e| anyhow::anyhow!("解壓執行緒異常: {e}"))??;

    Ok(cached_bin)
}

/// Solution 3: Manages an atomic, zero-VPN-prompt, in-emulator Root transparent proxy
/// (`adb reverse` + `sing-box` redirect/DNS hijack + `iptables -t nat EPHEMERIS_TPROXY`),
/// keeping the Windows host completely off TUN mode.
pub async fn manage_root_tproxy_with_progress(
    params: &ToolkitRootTproxyParams,
    data_root: &Path,
    events_tx: Option<&broadcast::Sender<RpcNotification>>,
) -> Result<ToolkitRootTproxyResult> {
    let action = params.action.trim().to_ascii_lowercase();
    if !matches!(action.as_str(), "enable" | "disable" | "status") {
        anyhow::bail!(
            "不支援的 Root 透明代理動作 `{}`（僅支援 enable / disable / status）",
            params.action
        );
    }

    let serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;
    let cpu_abi = run_adb_command(
        None,
        &["-s", &serial, "shell", "getprop", "ro.product.cpu.abi"],
        Duration::from_secs(6),
    )
    .await
    .map(|s| s.trim().to_owned())
    .unwrap_or_else(|_| "unknown".into());

    let (root_mode, root_diag) = detect_adb_root_mode_with_diag(&serial, true).await;
    let scope = match params
        .scope
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("all") => "all".to_owned(),
        _ => "mm_and_gms".to_owned(),
    };

    if action == "status" {
        let Some(ref mode) = root_mode else {
            return Ok(ToolkitRootTproxyResult {
                ok: true,
                active: false,
                root_available: false,
                device_uri: params.device_uri.clone(),
                adb_serial: serial,
                cpu_abi,
                proxy_port: None,
                proxy_protocol: "http".into(),
                scope,
                hijack_dns: params.hijack_dns,
                matched_uids: Vec::new(),
                message: format!(
                    "未偵測到模擬器 Root 權限（探測細節：{root_diag}）。若已在 MuMu 12「開發者選項 → Root 權限」開啟，請確認模擬器畫面是否彈出 Root 授權確認視窗並點允許，或重啟模擬器後重試。"
                ),
            });
        };
        let (active, detail) = query_root_tproxy_runtime(&serial, mode).await;
        return Ok(ToolkitRootTproxyResult {
            ok: true,
            active,
            root_available: true,
            device_uri: params.device_uri.clone(),
            adb_serial: serial,
            cpu_abi,
            proxy_port: None,
            proxy_protocol: "http".into(),
            scope,
            hijack_dns: params.hijack_dns,
            matched_uids: Vec::new(),
            message: detail
                .unwrap_or_else(|| format!("Root 權限已就緒（{root_diag}），目前透明代理未啟用。")),
        });
    }

    let Some(ref mode) = root_mode else {
        anyhow::bail!(
            "未偵測到模擬器 Root 權限（探測細節：{root_diag}）。若已在 MuMu 12「開發者選項 → Root 權限」開啟，請查看模擬器畫面是否彈出 Root 授權確認視窗並點允許，或重啟模擬器後重試；也可直接使用已驗證可行的方案二（SocksDroid 一鍵自動配置）。"
        );
    };

    let tmp_dir = data_root.join("toolkit").join("tproxy_tmp");
    std::fs::create_dir_all(&tmp_dir)?;

    if action == "disable" {
        let down_local = tmp_dir.join("ephemeris_tproxy_down.sh");
        std::fs::write(&down_local, build_tproxy_down_script().as_bytes())?;
        let down_str = down_local.to_string_lossy().into_owned();
        run_adb_command(
            None,
            &["-s", &serial, "push", &down_str, TPROXY_REMOTE_DOWN_SH],
            Duration::from_secs(10),
        )
        .await
        .context("推送還原腳本至模擬器失敗")?;
        let _ = run_adb_root_shell(
            &serial,
            mode,
            &format!("sh {TPROXY_REMOTE_DOWN_SH}"),
            Duration::from_secs(15),
        )
        .await?;

        let msg = format!(
            "已徹底停用並還原 {serial} 的 Root 透明代理（已移除 iptables {TPROXY_IPTABLES_CHAIN} 鏈並停止 sing-box 核心）。"
        );
        log_info("toolkit", &msg);
        return Ok(ToolkitRootTproxyResult {
            ok: true,
            active: false,
            root_available: true,
            device_uri: params.device_uri.clone(),
            adb_serial: serial,
            cpu_abi,
            proxy_port: None,
            proxy_protocol: "http".into(),
            scope,
            hijack_dns: params.hijack_dns,
            matched_uids: Vec::new(),
            message: msg,
        });
    }

    // `enable` flow with live staged progress
    let mut reporter = ToolkitProgressReporter::new(
        events_tx,
        "方案三：MuMu Root 一鍵透明代理",
        &params.device_uri,
        vec![
            ("connect", "核對 Root 與代理"),
            ("reverse", "建立反向隧道"),
            ("binary", "準備 sing-box 核心"),
            ("push", "推送核心與設定"),
            ("apply", "啟動核心並寫入 iptables"),
        ],
    );

    reporter.stage(
        "connect",
        0.08,
        None,
        format!("已確認 {serial} 具備 Root 權限（架構 {cpu_abi}），正在偵測宿主機代理端口..."),
        None,
    );
    let arch = match map_android_abi_to_singbox_arch(&cpu_abi) {
        Ok(a) => a,
        Err(e) => {
            reporter.failed(e.to_string());
            return Err(e);
        }
    };
    let host_port = match resolve_listening_host_proxy_port(params.proxy_host_port.as_deref()).await
    {
        Ok(p) => p,
        Err(e) => {
            reporter.failed(e.to_string());
            return Err(e);
        }
    };
    // Default to `http` for sing-box (works on Clash Mixed/HTTP, v2rayN 10809, Privoxy); auto-picks `socks` for 10808/1080/2080.
    let proxy_protocol =
        resolve_proxy_protocol(params.proxy_protocol.as_deref(), host_port, "http").to_owned();

    reporter.stage(
        "reverse",
        0.18,
        None,
        format!("正在建立 ADB 反向隧道 tcp:{host_port} -> 宿主機 127.0.0.1:{host_port}..."),
        None,
    );
    let tcp_spec = format!("tcp:{host_port}");
    if let Err(e) = run_adb_command(
        None,
        &["-s", &serial, "reverse", &tcp_spec, &tcp_spec],
        Duration::from_secs(10),
    )
    .await
    {
        let msg = format!("建立 adb reverse {tcp_spec} 失敗：{e}");
        reporter.failed(&msg);
        anyhow::bail!(msg);
    }

    let dl_proxy = params
        .download_proxy_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| Some(format!("http://127.0.0.1:{host_port}")));

    let local_bin = match ensure_local_singbox_binary(
        arch,
        params.local_singbox_path.as_deref(),
        dl_proxy.as_deref(),
        data_root,
        &mut reporter,
    )
    .await
    {
        Ok(p) => p,
        Err(e) => {
            reporter.failed(e.to_string());
            return Err(e);
        }
    };

    reporter.stage(
        "push",
        0.72,
        None,
        "正在同步 sing-box 核心與設定檔至模擬器 /data/local/tmp/...",
        None,
    );

    let local_size = std::fs::metadata(&local_bin).map(|m| m.len()).unwrap_or(0);
    let remote_size = run_adb_command(
        None,
        &[
            "-s",
            &serial,
            "shell",
            &format!("wc -c < {SING_BOX_REMOTE_BIN} 2>/dev/null || echo 0"),
        ],
        Duration::from_secs(6),
    )
    .await
    .ok()
    .and_then(|s| s.trim().parse::<u64>().ok())
    .unwrap_or(0);

    if remote_size != local_size || local_size == 0 {
        let local_bin_str = local_bin.to_string_lossy().into_owned();
        if let Err(e) = run_adb_command(
            None,
            &["-s", &serial, "push", &local_bin_str, SING_BOX_REMOTE_BIN],
            Duration::from_secs(90),
        )
        .await
        {
            let msg = format!("推送 sing-box 至模擬器失敗：{e}");
            reporter.failed(&msg);
            anyhow::bail!(msg);
        }
    }

    let scope_all = scope == "all";
    let mut matched_pairs: Vec<(String, u32)> = Vec::new();
    if !scope_all {
        let pm_u = run_adb_command(
            None,
            &["-s", &serial, "shell", "pm", "list", "packages", "-U"],
            Duration::from_secs(10),
        )
        .await
        .unwrap_or_default();
        matched_pairs = parse_android_package_uids(&pm_u, TPROXY_MM_GMS_PACKAGES);
        if matched_pairs.is_empty() {
            let msg = "未在模擬器內找到 MementoMori / GMS 套件 UID（尚未安裝遊戲與谷歌框架？），請先安裝遊戲或將範圍切換為「整個模擬器全部 App」。";
            reporter.failed(msg);
            anyhow::bail!(msg);
        }
    }

    let uids: Vec<u32> = matched_pairs.iter().map(|(_, u)| *u).collect();
    let matched_uid_labels: Vec<String> = matched_pairs
        .iter()
        .map(|(pkg, uid)| format!("{pkg} (uid={uid})"))
        .collect();

    let cfg_json = render_singbox_tproxy_config(host_port, &proxy_protocol, params.hijack_dns);
    let up_sh = build_tproxy_up_script(&uids, scope_all, params.hijack_dns);
    let down_sh = build_tproxy_down_script();
    let state_line = format!(
        "端口 {host_port} ({proxy_protocol}) · {} · DNS劫持{}",
        if scope_all {
            "全模擬器流量".to_owned()
        } else {
            format!("僅 MM/GMS ({} 個套件)", matched_pairs.len())
        },
        if params.hijack_dns { "開" } else { "關" }
    );

    let cfg_local = tmp_dir.join("ephemeris_tproxy.json");
    let up_local = tmp_dir.join("ephemeris_tproxy_up.sh");
    let down_local = tmp_dir.join("ephemeris_tproxy_down.sh");
    let state_local = tmp_dir.join("ephemeris_tproxy.state");
    std::fs::write(&cfg_local, cfg_json.as_bytes())?;
    std::fs::write(&up_local, up_sh.as_bytes())?;
    std::fs::write(&down_local, down_sh.as_bytes())?;
    std::fs::write(&state_local, state_line.as_bytes())?;

    for (local, remote) in [
        (&cfg_local, SING_BOX_REMOTE_CFG),
        (&up_local, TPROXY_REMOTE_UP_SH),
        (&down_local, TPROXY_REMOTE_DOWN_SH),
        (&state_local, SING_BOX_REMOTE_STATE),
    ] {
        let local_s = local.to_string_lossy().into_owned();
        if let Err(e) = run_adb_command(
            None,
            &["-s", &serial, "push", &local_s, remote],
            Duration::from_secs(15),
        )
        .await
        {
            let msg = format!("推送 {remote} 失敗：{e}");
            reporter.failed(&msg);
            anyhow::bail!(msg);
        }
    }

    reporter.stage(
        "apply",
        0.88,
        None,
        "正在以 Root 啟動 sing-box 並寫入原子 iptables 透明轉發規則...",
        None,
    );
    let apply_out = match run_adb_root_shell(
        &serial,
        mode,
        &format!("sh {TPROXY_REMOTE_UP_SH}"),
        Duration::from_secs(20),
    )
    .await
    {
        Ok(o) => o,
        Err(e) => {
            let msg = format!("啟動 Root 透明代理失敗：{e}");
            reporter.failed(&msg);
            anyhow::bail!(msg);
        }
    };
    if !apply_out.contains("EPH_TPROXY_STARTED") {
        let msg = format!("Root 透明代理未回報成功訊號，輸出：{}", apply_out.trim());
        reporter.failed(&msg);
        anyhow::bail!(msg);
    }

    let (active, detail) = query_root_tproxy_runtime(&serial, mode).await;
    if !active {
        let msg = format!(
            "啟動腳本已執行但驗證未通過（{}）",
            detail.unwrap_or_else(|| "進程或規則未生效".into())
        );
        reporter.failed(&msg);
        anyhow::bail!(msg);
    }

    let msg = format!(
        "方案三（Root 透明代理）已生效！{state_line}。宿主機無需開 TUN、模擬器內零 VPN 彈窗，現在可直接登入 MementoMori（不需要時隨時點「停用並還原」）。"
    );
    reporter.done(&msg);
    log_info("toolkit", &msg);

    Ok(ToolkitRootTproxyResult {
        ok: true,
        active: true,
        root_available: true,
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        cpu_abi,
        proxy_port: Some(host_port),
        proxy_protocol,
        scope,
        hijack_dns: params.hijack_dns,
        matched_uids: matched_uid_labels,
        message: msg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    #[test]
    fn parses_pm_packages_and_dumpsys_version_name() {
        let pm = "package:com.google.android.gms\npackage:jp.boi.mementomori.android\n";
        let set = parse_installed_packages(pm);
        assert!(set.contains("com.google.android.gms"));
        assert!(set.contains("jp.boi.mementomori.android"));
        assert!(!set.contains("com.bilibili.fgo"));

        let dumpsys = "    versionCode=10240 minSdk=24\n    versionName=2.18.0\n";
        assert_eq!(
            parse_dumpsys_version_name(dumpsys).as_deref(),
            Some("2.18.0")
        );
    }

    #[test]
    fn validates_proxy_addresses_and_rejects_shell_injection() {
        assert_eq!(
            validate_proxy_host_port("http://192.168.1.50:7890/").unwrap(),
            "192.168.1.50:7890"
        );
        assert_eq!(
            validate_proxy_host_port("10.0.2.2:7897").unwrap(),
            "10.0.2.2:7897"
        );
        assert!(validate_proxy_host_port("192.168.1.50;rm -rf /:7890").is_err());
        assert!(validate_proxy_host_port("no-port").is_err());
    }

    #[test]
    fn extracts_xapk_splits_and_obb_and_blocks_zip_slip() {
        let tmp = std::env::temp_dir().join(format!("eph-xapk-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let xapk_path = tmp.join("mementomori.xapk");
        {
            let f = std::fs::File::create(&xapk_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = SimpleFileOptions::default();
            zw.start_file("config.arm64_v8a.apk", opts).unwrap();
            zw.write_all(b"PK\x03\x04split").unwrap();
            zw.start_file("base.apk", opts).unwrap();
            zw.write_all(b"PK\x03\x04base").unwrap();
            zw.start_file("Android/obb/jp.boi.mementomori.android/main.1.obb", opts)
                .unwrap();
            zw.write_all(b"OBB_DATA").unwrap();
            zw.start_file("manifest.json", opts).unwrap();
            zw.write_all(b"{}").unwrap();
            zw.finish().unwrap();
        }

        let sha = verify_zip_magic_and_sha256(&xapk_path).unwrap();
        assert_eq!(sha.len(), 64);
        assert!(looks_like_split_bundle(&xapk_path));

        let out_dir = tmp.join("extracted");
        let bundle = extract_split_apk_bundle(&xapk_path, &out_dir).unwrap();
        assert_eq!(bundle.apk_paths.len(), 2);
        // base.apk must be sorted first
        assert_eq!(
            bundle.apk_paths[0].file_name().unwrap().to_str().unwrap(),
            "base.apk"
        );
        assert_eq!(bundle.obb_files.len(), 1);
        assert_eq!(
            bundle.obb_files[0].1,
            "/sdcard/Android/obb/jp.boi.mementomori.android"
        );

        // Verify HTML file is rejected by ZIP magic check
        let html_path = tmp.join("blocked.apk");
        std::fs::write(&html_path, b"<!DOCTYPE html><html>Cloudflare</html>").unwrap();
        assert!(verify_zip_magic_and_sha256(&html_path).is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn qooapp_preset_uses_direct_apk_redirect_endpoint() {
        let presets = list_toolkit_presets();
        let qoo = presets.iter().find(|p| p.id == "qooapp").unwrap();
        assert_eq!(
            qoo.download_url.as_deref(),
            Some("https://d.qoo-apk.com/QooApp.apk")
        );
        assert_eq!(
            qoo.official_page_url.as_deref(),
            Some("https://apps.qoo-app.com/dl")
        );
        // Legacy Go Google Installer crashes on MuMu 12 Android 12 and must not be offered.
        assert!(presets.iter().all(|p| p.id != "go_google_installer_apk"));
        assert!(presets.iter().any(|p| p.id == "mumu_google_installer"));
    }

    #[test]
    fn official_google_installer_finder_excludes_legacy_go_installer() {
        let mut pkgs = HashSet::new();
        pkgs.insert("com.goplaycn.googleinstall".to_owned());
        assert_eq!(find_official_google_installer_pkg(&pkgs), None);

        pkgs.insert("com.netease.mumu.googleinstaller".to_owned());
        assert_eq!(
            find_official_google_installer_pkg(&pkgs).as_deref(),
            Some("com.netease.mumu.googleinstaller")
        );
    }

    #[test]
    fn progress_reporter_emits_stage_transitions_and_done_or_failed() {
        let (tx, mut rx) = broadcast::channel::<RpcNotification>(16);
        let mut rep = ToolkitProgressReporter::new(
            Some(&tx),
            "一鍵安裝 QooApp",
            "mumu12://0",
            vec![
                ("connect", "連接模擬器"),
                ("download", "下載安裝包"),
                ("install", "寫入模擬器"),
            ],
        );
        rep.stage("connect", 0.05, None, "連接中", None);
        rep.stage(
            "download",
            0.35,
            Some(0.5),
            "下載 50%",
            Some((50_000_000, Some(100_000_000))),
        );
        rep.done("全部完成");

        let e1: ToolkitProgressEvent =
            serde_json::from_value(rx.try_recv().unwrap().params).unwrap();
        assert_eq!(e1.stage, "connect");
        assert_eq!(e1.stage_index, 1);
        assert_eq!(e1.steps[0].state, "active");
        assert_eq!(e1.steps[1].state, "pending");

        let e2: ToolkitProgressEvent =
            serde_json::from_value(rx.try_recv().unwrap().params).unwrap();
        assert_eq!(e2.stage, "download");
        assert_eq!(e2.stage_index, 2);
        assert_eq!(e2.steps[0].state, "done");
        assert_eq!(e2.steps[1].state, "active");
        assert_eq!(e2.bytes_downloaded, Some(50_000_000));
        assert_eq!(e2.bytes_total, Some(100_000_000));

        let e3: ToolkitProgressEvent =
            serde_json::from_value(rx.try_recv().unwrap().params).unwrap();
        assert_eq!(e3.status, "done");
        assert!((e3.overall_progress - 1.0).abs() < f32::EPSILON);
        assert!(e3.steps.iter().all(|s| s.state == "done"));
    }

    #[test]
    fn emulator_detection_and_network_parsers_cover_multiple_emulators() {
        assert_eq!(
            detect_emulator_kind("mumu12://0", "Netease", "MuMu", "MuMu", "x86").0,
            "mumu12"
        );
        assert_eq!(
            detect_emulator_kind("ldplayer9://0", "Changzhi", "LDPlayer", "LD", "x86").0,
            "ldplayer9"
        );
        assert_eq!(
            detect_emulator_kind("adb://127.0.0.1:5555", "BlueStacks", "HD-Player", "", "").0,
            "bluestacks"
        );
        assert_eq!(
            detect_emulator_kind("adb://127.0.0.1:62001", "BigNox", "NOX", "", "").0,
            "nox"
        );
        assert_eq!(
            detect_emulator_kind("adb://127.0.0.1:21503", "Microvirt", "MEmu", "", "").0,
            "memu"
        );
        assert_eq!(
            detect_emulator_kind(
                "adb://emulator-5554",
                "Google",
                "sdk_gphone64",
                "google",
                "ranchu"
            )
            .0,
            "avd"
        );
        assert_eq!(
            detect_emulator_kind("adb://ABC123", "Xiaomi", "23116PN5BC", "Xiaomi", "qcom").0,
            "physical_android"
        );

        assert_eq!(
            parse_android_default_gateway(
                "default via 10.0.2.2 dev eth0 proto static\n10.0.2.0/24 dev eth0"
            )
            .as_deref(),
            Some("10.0.2.2")
        );
        assert_eq!(
            parse_adb_reverse_list("UsbFfs tcp:7897 tcp:7897\nhost-1 tcp:7890 tcp:7890\n"),
            vec!["tcp:7897 -> tcp:7897", "tcp:7890 -> tcp:7890"]
        );
        assert_eq!(parse_proxy_host_or_port("7897").unwrap(), (None, 7897));
        assert_eq!(
            parse_proxy_host_or_port("http://127.0.0.1:7890/").unwrap(),
            (Some("127.0.0.1".into()), 7890)
        );

        let reg_enabled = r#"
HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Internet Settings
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    127.0.0.1:7897
"#;
        assert_eq!(
            parse_windows_registry_proxy(reg_enabled),
            Some(("127.0.0.1".into(), 7897))
        );
        let reg_kv = r#"
    ProxyEnable    REG_DWORD    0x1
    ProxyServer    REG_SZ    http=127.0.0.1:10809;https=127.0.0.1:10809
"#;
        assert_eq!(
            parse_windows_registry_proxy(reg_kv),
            Some(("127.0.0.1".into(), 10809))
        );
        let reg_disabled = r#"
    ProxyEnable    REG_DWORD    0x0
    ProxyServer    REG_SZ    127.0.0.1:7897
"#;
        assert_eq!(parse_windows_registry_proxy(reg_disabled), None);
    }

    #[tokio::test]
    async fn host_process_proxy_generates_proxifier_ppx_and_netch_mode() {
        let tmp = std::env::temp_dir().join(format!("eph-host-proc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let ppx = setup_host_process_proxy(
            &ToolkitHostProcessProxyParams {
                tool: "proxifier".into(),
                proxy_host_port: Some("127.0.0.1:7897".into()),
                proxy_protocol: Some("auto".into()),
                extra_processes: vec!["CustomEmu.exe".into(), "bad;inject.exe".into()],
                launch_app: false,
            },
            &tmp,
        )
        .await
        .unwrap();
        assert!(ppx.ok);
        assert_eq!(ppx.proxy_port, 7897);
        assert_eq!(ppx.proxy_protocol, "socks5");
        assert!(Path::new(&ppx.profile_path).is_file());
        let xml = std::fs::read_to_string(&ppx.profile_path).unwrap();
        assert!(xml.contains(r#"<Proxy id="100" type="SOCKS5">"#));
        assert!(xml.contains("MuMuVMMHeadless.exe"));
        assert!(xml.contains("CustomEmu.exe"));
        assert!(!xml.contains("bad;inject.exe"));
        assert!(xml.contains(r#"<Name>Default</Name>"#));
        assert!(xml.contains(r#"<Action type="Direct" />"#));

        let netch = setup_host_process_proxy(
            &ToolkitHostProcessProxyParams {
                tool: "netch".into(),
                proxy_host_port: Some("10809".into()),
                proxy_protocol: Some("auto".into()),
                extra_processes: vec![],
                launch_app: false,
            },
            &tmp,
        )
        .await
        .unwrap();
        assert!(netch.ok);
        assert_eq!(netch.proxy_port, 10809);
        assert_eq!(netch.proxy_protocol, "http");
        let txt = std::fs::read_to_string(&netch.profile_path).unwrap();
        assert!(txt.starts_with("# Ephemeris MuMu 12 (Process Mode), 0, 0, 0, 0, 0, 0, 0\n"));
        assert!(txt.contains("MuMuNxDevice.exe"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn socksdroid_preset_and_singbox_config_helpers_work() {
        let presets = list_toolkit_presets();
        let sd = presets.iter().find(|p| p.id == "socksdroid").unwrap();
        assert_eq!(sd.package_name, SOCKSDROID_PACKAGE);
        assert!(sd
            .download_url
            .as_deref()
            .unwrap()
            .ends_with("socksdroid-1.0.4.apk"));

        assert_eq!(map_android_abi_to_singbox_arch("x86_64").unwrap(), "amd64");
        assert_eq!(
            map_android_abi_to_singbox_arch("arm64-v8a").unwrap(),
            "arm64"
        );
        assert_eq!(
            map_android_abi_to_singbox_arch("armeabi-v7a").unwrap(),
            "arm"
        );
        assert_eq!(map_android_abi_to_singbox_arch("x86").unwrap(), "386");
        assert!(map_android_abi_to_singbox_arch("mips64").is_err());

        let cfg_http: serde_json::Value =
            serde_json::from_str(&render_singbox_tproxy_config(7897, "http", true)).unwrap();
        assert_eq!(cfg_http["outbounds"][0]["type"], "http");
        assert_eq!(cfg_http["outbounds"][0]["server_port"], 7897);
        assert_eq!(cfg_http["dns"]["servers"][0]["detour"], "proxy");
        assert_eq!(cfg_http["inbounds"][0]["type"], "redirect");
        assert_eq!(cfg_http["inbounds"][1]["type"], "direct");
        assert_eq!(cfg_http["route"]["rules"][0]["action"], "sniff");
        assert_eq!(cfg_http["route"]["rules"][1]["action"], "hijack-dns");

        let cfg_socks: serde_json::Value =
            serde_json::from_str(&render_singbox_tproxy_config(10808, "socks5", false)).unwrap();
        assert_eq!(cfg_socks["outbounds"][0]["type"], "socks");
        assert_eq!(cfg_socks["outbounds"][0]["version"], "5");
        assert!(cfg_socks.get("dns").is_none());
    }

    #[test]
    fn parses_uids_and_orders_iptables_rules_without_loop() {
        let pm_u = "\
package:com.android.systemui uid:10025
package:jp.boi.mementomori.android uid:10142
package:com.google.android.gms uid:10099,10099
package:com.bilibili.fgo uid:10188
";
        let matched = parse_android_package_uids(pm_u, TPROXY_MM_GMS_PACKAGES);
        assert_eq!(
            matched,
            vec![
                ("jp.boi.mementomori.android".to_owned(), 10142),
                ("com.google.android.gms".to_owned(), 10099),
            ]
        );

        let up = build_tproxy_up_script(&[10142, 10099], false, true);
        let pos_loopback = up.find("-d 127.0.0.0/8 -j RETURN").unwrap();
        let pos_dns = up
            .find("-p udp --dport 53 -j REDIRECT --to-ports 1053")
            .unwrap();
        let pos_rfc1918 = up.find("-d 10.0.0.0/8 -j RETURN").unwrap();
        let pos_uid = up
            .find("-m owner --uid-owner 10142 -p tcp -j REDIRECT --to-ports 12345")
            .unwrap();
        assert!(pos_loopback < pos_dns);
        assert!(pos_dns < pos_rfc1918);
        assert!(pos_rfc1918 < pos_uid);

        let down = build_tproxy_down_script();
        assert!(down.contains("iptables -t nat -D OUTPUT -j EPHEMERIS_TPROXY"));
        assert!(down.contains("iptables -t nat -X EPHEMERIS_TPROXY"));

        assert_eq!(
            parse_root_tproxy_probe("EPH_TP_PID=1 EPH_TP_IPT=1 STATE=端口 7897"),
            (true, Some("端口 7897".to_owned()))
        );
        assert_eq!(
            parse_root_tproxy_probe("EPH_TP_PID=0 EPH_TP_IPT=0 STATE="),
            (false, None)
        );
    }

    #[test]
    fn extracts_singbox_elf_from_targz_and_rejects_non_elf() {
        use flate2::write::GzEncoder;
        use flate2::Compression;

        let tmp = std::env::temp_dir().join(format!("eph-sb-tar-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let make_tgz = |name: &str, payload: &[u8]| -> PathBuf {
            let tgz = tmp.join(name);
            let f = std::fs::File::create(&tgz).unwrap();
            let enc = GzEncoder::new(f, Compression::fast());
            let mut tar = tar::Builder::new(enc);
            let mut header = tar::Header::new_gnu();
            header.set_size(payload.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(
                &mut header,
                "sing-box-1.14.11-android-amd64/sing-box",
                payload,
            )
            .unwrap();
            tar.finish().unwrap();
            tgz
        };

        let valid_tgz = make_tgz("valid.tar.gz", b"\x7fELFfake-singbox-binary");
        let out_bin = tmp.join("sing-box");
        extract_singbox_binary_from_targz(&valid_tgz, &out_bin).unwrap();
        assert_eq!(
            std::fs::read(&out_bin).unwrap(),
            b"\x7fELFfake-singbox-binary"
        );

        let bad_tgz = make_tgz("bad.tar.gz", b"<html>not elf</html>");
        let bad_out = tmp.join("sing-box-bad");
        assert!(extract_singbox_binary_from_targz(&bad_tgz, &bad_out).is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn renders_socksdroid_profile_xml_and_parses_uiautomator_nodes() {
        let xml_mm = render_socksdroid_profile_xml(2080, "mm_and_gms");
        assert!(xml_mm.contains(r#"<string name="profile">Ephemeris</string>"#));
        assert!(xml_mm.contains(r#"<string name="last_profile">Ephemeris</string>"#));
        assert!(xml_mm.contains(r#"<string name="Ephemerisserver">127.0.0.1</string>"#));
        assert!(xml_mm.contains(r#"<int name="Ephemerisport" value="2080" />"#));
        assert!(xml_mm.contains(r#"<boolean name="Ephemerisperapp" value="true" />"#));
        assert!(xml_mm.contains(r#"<boolean name="Ephemerisappbypass" value="false" />"#));
        assert!(xml_mm.contains("jp.boi.mementomori.android"));
        assert!(xml_mm.contains(r#"<boolean name="Ephemerisauto" value="true" />"#));

        let xml_bypass = render_socksdroid_profile_xml(7897, "bypass_cn");
        assert!(xml_bypass.contains(r#"<boolean name="Ephemerisperapp" value="true" />"#));
        assert!(xml_bypass.contains(r#"<boolean name="Ephemerisappbypass" value="true" />"#));
        assert!(xml_bypass.contains("com.bilibili.fgo"));

        let xml_all = render_socksdroid_profile_xml(7897, "all");
        assert!(xml_all.contains(r#"<boolean name="Ephemerisperapp" value="false" />"#));

        let ui_dump = r#"
<hierarchy rotation="0">
  <node text="" resource-id="net.typeblog.socks:id/switch_action_button" class="android.widget.Switch" package="net.typeblog.socks" checked="false" enabled="true" bounds="[1750,30][1860,96]" />
  <node text="Per-app Proxy" resource-id="android:id/title" class="android.widget.TextView" package="net.typeblog.socks" checked="false" enabled="true" bounds="[48,540][360,590]" />
  <node text="" resource-id="android:id/checkbox" class="android.widget.CheckBox" package="net.typeblog.socks" checked="true" enabled="true" bounds="[1800,530][1872,602]" />
  <node text="Bypass Mode" resource-id="android:id/title" class="android.widget.TextView" package="net.typeblog.socks" checked="false" enabled="true" bounds="[48,710][360,760]" />
  <node text="" resource-id="android:id/checkbox" class="android.widget.CheckBox" package="net.typeblog.socks" checked="false" enabled="true" bounds="[1800,700][1872,772]" />
</hierarchy>
"#;
        let nodes = parse_uiautomator_nodes(ui_dump);
        assert_eq!(nodes.len(), 5);
        assert_eq!(nodes[0].center(), (1805, 63));
        let cb_perapp = find_checkbox_for_pref_title(&nodes, "Per-app Proxy").unwrap();
        assert!(cb_perapp.checked);
        assert_eq!(cb_perapp.center(), (1836, 566));
        let cb_bypass = find_checkbox_for_pref_title(&nodes, "Bypass Mode").unwrap();
        assert!(!cb_bypass.checked);
        assert_eq!(cb_bypass.center(), (1836, 736));
    }

    #[test]
    fn formats_quoted_root_shell_commands_across_all_su_variants() {
        assert_eq!(
            format_adb_root_shell_cmd(&AdbRootMode::DirectRoot, "sh /data/local/tmp/up.sh"),
            "sh /data/local/tmp/up.sh"
        );
        assert_eq!(
            format_adb_root_shell_cmd(
                &AdbRootMode::SuDashC("/system/xbin/su".into()),
                "sh /data/local/tmp/up.sh"
            ),
            "/system/xbin/su -c 'sh /data/local/tmp/up.sh'"
        );
        assert_eq!(
            format_adb_root_shell_cmd(&AdbRootMode::SuZeroSh("su".into()), "echo 'hi'"),
            "su 0 sh -c 'echo '\\''hi'\\'''"
        );
        assert_eq!(
            format_adb_root_shell_cmd(&AdbRootMode::SuStdinPipe("su".into()), "id"),
            "printf '%s\\n' 'id' | su"
        );
    }
}
