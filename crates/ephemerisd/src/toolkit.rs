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
use core_hal::{resolve_device_adb_serial, run_adb_command};
use core_ipc::{
    RpcNotification, ToolkitActionParams, ToolkitActionResult, ToolkitAppStatusDto,
    ToolkitDeviceParams, ToolkitEnvStatusResult, ToolkitInstallPackageParams,
    ToolkitInstallPresetParams, ToolkitInstallResult, ToolkitPresetDto, ToolkitProgressEvent,
    ToolkitProxyParams, ToolkitStageStepDto,
};
use core_ledger::now_epoch_ms;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::Read;
use std::net::UdpSocket;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";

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
        .trim_end_matches('/');
    let Some((host, port_str)) = trimmed.rsplit_once(':') else {
        anyhow::bail!("代理格式應為 `主機:端口`（例如 192.168.1.10:7890 或 10.0.2.2:7890）");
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

    Ok(ToolkitEnvStatusResult {
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        android_version,
        cpu_abi,
        display_size,
        system_locale,
        current_http_proxy,
        suggested_host_lan_ip: detect_host_lan_ip(),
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

/// Sets or clears the Android global HTTP proxy on the target emulator/phone.
pub async fn set_device_proxy(params: &ToolkitProxyParams) -> Result<ToolkitActionResult> {
    let serial = resolve_device_adb_serial(&params.device_uri)
        .await
        .with_context(|| format!("無法解析裝置 ADB 序號: {}", params.device_uri))?;

    let raw = params.proxy_host_port.as_deref().unwrap_or("").trim();
    if raw.is_empty() || raw == ":0" || raw.eq_ignore_ascii_case("clear") {
        run_adb_command(
            None,
            &[
                "-s",
                &serial,
                "shell",
                "settings",
                "put",
                "global",
                "http_proxy",
                ":0",
            ],
            Duration::from_secs(10),
        )
        .await?;
        let msg = format!("已清除 {serial} 的系統 HTTP 代理");
        log_info("toolkit", &msg);
        return Ok(ToolkitActionResult {
            ok: true,
            device_uri: params.device_uri.clone(),
            adb_serial: serial,
            action: "clear_proxy".into(),
            message: msg,
        });
    }

    let validated = validate_proxy_host_port(raw)?;
    run_adb_command(
        None,
        &[
            "-s",
            &serial,
            "shell",
            "settings",
            "put",
            "global",
            "http_proxy",
            &validated,
        ],
        Duration::from_secs(10),
    )
    .await?;
    let msg = format!("已將 {serial} 系統 HTTP 代理設為 {validated}");
    log_info("toolkit", &msg);
    Ok(ToolkitActionResult {
        ok: true,
        device_uri: params.device_uri.clone(),
        adb_serial: serial,
        action: "set_proxy".into(),
        message: msg,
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
}
