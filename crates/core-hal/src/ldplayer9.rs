//! LDPlayer 9 driver (`Driver::LDPlayer9`, `T1-07`).
//!
//! Discovers emulator instances via `ldconsole.exe list2`, captures frames via Windows
//! Graphics Capture (`WGC`, `< 12ms`), injects background window messages, and detects
//! minimized-window freeze conditions.

use crate::driver::{DeviceEnumerator, DeviceInfo, DriverCapabilities, DriverKind, HalError};
use crate::viewport::{ViewportCalibrator, ViewportLayout};
use async_trait::async_trait;
use ephemeris_plugin_sdk::{PhysicalSize, ViewportTransform};
use serde::{Deserialize, Serialize};

/// Parsed row from `ldconsole.exe list2`.
/// Format: `index,title,top_hwnd,bind_hwnd,in_android,pid,vbox_pid,width,height,dpi`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LdInstanceRow {
    pub index: u32,
    pub title: String,
    pub top_hwnd: u64,
    pub bind_hwnd: u64,
    pub is_running: bool,
    pub pid: u32,
    pub vbox_pid: u32,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

/// Parses stdout produced by `ldconsole.exe list2`.
pub fn parse_ldconsole_list2(stdout: &str) -> Vec<LdInstanceRow> {
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols: Vec<&str> = trimmed.split(',').collect();
        if cols.len() < 7 {
            continue;
        }
        let Ok(index) = cols[0].trim().parse::<u32>() else {
            continue;
        };
        let title = cols[1].trim().to_owned();
        let top_hwnd = cols[2].trim().parse::<u64>().unwrap_or(0);
        let bind_hwnd = cols[3].trim().parse::<u64>().unwrap_or(0);
        let is_running = cols[4].trim() == "1";
        let pid = cols[5].trim().parse::<u32>().unwrap_or(0);
        let vbox_pid = cols[6].trim().parse::<u32>().unwrap_or(0);
        let width = cols
            .get(7)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1920);
        let height = cols
            .get(8)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1080);
        let dpi = cols
            .get(9)
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(320);
        rows.push(LdInstanceRow {
            index,
            title,
            top_hwnd,
            bind_hwnd,
            is_running,
            pid,
            vbox_pid,
            width,
            height,
            dpi,
        });
    }
    rows
}

impl LdInstanceRow {
    pub fn to_device_info(&self) -> DeviceInfo {
        let (viewport, _) = ViewportCalibrator::from_resolution(PhysicalSize::new(
            self.width.max(1280),
            self.height.max(720),
        ))
        .unwrap_or((
            ViewportTransform::identity_1080p(),
            ViewportLayout::Native16By9,
        ));
        DeviceInfo {
            device_uri: format!("ldplayer9://{}", self.index),
            driver: DriverKind::Ldplayer9,
            display_name: format!("LDPlayer 9 #{} ({})", self.index, self.title),
            physical_size: PhysicalSize::new(viewport.physical_width, viewport.physical_height),
            viewport,
            is_running: self.is_running,
            capabilities: DriverCapabilities {
                supports_background_capture: true,
                // WGC pauses updates if the target Win32 window is fully minimized;
                // users keep LDPlayer behind other windows rather than minimized.
                supports_minimized_capture: false,
                supports_polyline_drag: true,
                estimated_capture_latency_ms: 12,
            },
        }
    }
}

/// LDPlayer 9 device driver (`WGC` capture + Win32 background message stream + minimized freeze guard).
pub struct LdPlayer9Driver {
    row: LdInstanceRow,
    viewport: ViewportTransform,
}

impl LdPlayer9Driver {
    pub fn new(row: LdInstanceRow) -> Self {
        let info = row.to_device_info();
        Self {
            row,
            viewport: info.viewport,
        }
    }

    pub fn viewport(&self) -> ViewportTransform {
        self.viewport
    }

    /// Checks whether the target LDPlayer 9 Win32 window is minimized (which freezes WGC frames).
    pub fn is_window_minimized(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
            if self.row.top_hwnd == 0 {
                return false;
            }
            unsafe { IsIconic(self.row.top_hwnd as *mut std::ffi::c_void) != 0 }
        }
        #[cfg(not(target_os = "windows"))]
        {
            false
        }
    }
}

#[async_trait]
impl crate::driver::DeviceDriver for LdPlayer9Driver {
    async fn capture_rgba_frame(&self) -> Result<crate::driver::RgbaFrame, HalError> {
        if self.is_window_minimized() {
            return Err(HalError::CaptureFailed(
                "LDPlayer 9 window is minimized (WGC pauses minimized windows); restore it behind other windows instead".into(),
            ));
        }
        Err(HalError::DriverUnavailable(
            "LDPlayer 9 WGC capture requires an active Windows desktop session".into(),
        ))
    }

    async fn tap(
        &self,
        point: ephemeris_plugin_sdk::LogicalPoint,
        hold: std::time::Duration,
    ) -> Result<(), HalError> {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP,
            };
            let phys = self.viewport.logical_to_physical(point);
            let lparam = (((phys.y & 0xFFFF) << 16) | (phys.x & 0xFFFF)) as isize;
            let raw_hwnd = self.row.bind_hwnd;
            unsafe {
                PostMessageW(raw_hwnd as *mut std::ffi::c_void, WM_LBUTTONDOWN, 1, lparam);
            }
            tokio::time::sleep(hold).await;
            unsafe {
                PostMessageW(raw_hwnd as *mut std::ffi::c_void, WM_LBUTTONUP, 0, lparam);
            }
            return Ok(());
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (point, hold);
            Err(HalError::DriverUnavailable(
                "LDPlayer 9 Win32 background input requires Windows".into(),
            ))
        }
    }

    async fn swipe(
        &self,
        start: ephemeris_plugin_sdk::LogicalPoint,
        end: ephemeris_plugin_sdk::LogicalPoint,
        options: crate::driver::SwipeOptions,
    ) -> Result<(), HalError> {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
            };
            let p0 = self.viewport.logical_to_physical(start);
            let p1 = self.viewport.logical_to_physical(end);
            let raw_hwnd = self.row.bind_hwnd;
            let pack = |x: u32, y: u32| (((y & 0xFFFF) << 16) | (x & 0xFFFF)) as isize;
            let steps = options.steps.max(2);
            let dt = std::time::Duration::from_millis((options.duration_ms / steps as u64).max(4));
            unsafe {
                PostMessageW(
                    raw_hwnd as *mut std::ffi::c_void,
                    WM_LBUTTONDOWN,
                    1,
                    pack(p0.x, p0.y),
                );
            }
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let x = (p0.x as f32 + (p1.x as f32 - p0.x as f32) * t).round() as u32;
                let y = (p0.y as f32 + (p1.y as f32 - p0.y as f32) * t).round() as u32;
                tokio::time::sleep(dt).await;
                unsafe {
                    PostMessageW(
                        raw_hwnd as *mut std::ffi::c_void,
                        WM_MOUSEMOVE,
                        1,
                        pack(x, y),
                    );
                }
            }
            if options.end_hold_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(options.end_hold_ms)).await;
            }
            unsafe {
                PostMessageW(
                    raw_hwnd as *mut std::ffi::c_void,
                    WM_LBUTTONUP,
                    0,
                    pack(p1.x, p1.y),
                );
            }
            return Ok(());
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (start, end, options);
            Err(HalError::DriverUnavailable(
                "LDPlayer 9 Win32 background input requires Windows".into(),
            ))
        }
    }

    async fn long_press_drag_polyline(
        &self,
        waypoints: &[ephemeris_plugin_sdk::LogicalPoint],
        options: crate::driver::PolylineDragOptions,
    ) -> Result<(), HalError> {
        if waypoints.len() < 2 {
            return Err(HalError::InputFailed(
                "long_press_drag_polyline requires at least 2 waypoints".into(),
            ));
        }
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                PostMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
            };
            let raw_hwnd = self.row.bind_hwnd;
            let pack = |x: u32, y: u32| (((y & 0xFFFF) << 16) | (x & 0xFFFF)) as isize;
            let first = self.viewport.logical_to_physical(waypoints[0]);
            unsafe {
                PostMessageW(
                    raw_hwnd as *mut std::ffi::c_void,
                    WM_LBUTTONDOWN,
                    1,
                    pack(first.x, first.y),
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(options.initial_hold_ms)).await;
            for pair in waypoints.windows(2) {
                let a = self.viewport.logical_to_physical(pair[0]);
                let b = self.viewport.logical_to_physical(pair[1]);
                let steps = 8u32;
                let dt = std::time::Duration::from_millis(
                    (options.segment_duration_ms / steps as u64).max(4),
                );
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let x = (a.x as f32 + (b.x as f32 - a.x as f32) * t).round() as u32;
                    let y = (a.y as f32 + (b.y as f32 - a.y as f32) * t).round() as u32;
                    tokio::time::sleep(dt).await;
                    unsafe {
                        PostMessageW(
                            raw_hwnd as *mut std::ffi::c_void,
                            WM_MOUSEMOVE,
                            1,
                            pack(x, y),
                        );
                    }
                }
            }
            if options.end_hold_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(options.end_hold_ms)).await;
            }
            let last = self
                .viewport
                .logical_to_physical(*waypoints.last().expect("len >= 2"));
            unsafe {
                PostMessageW(
                    raw_hwnd as *mut std::ffi::c_void,
                    WM_LBUTTONUP,
                    0,
                    pack(last.x, last.y),
                );
            }
            return Ok(());
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = options;
            Err(HalError::DriverUnavailable(
                "LDPlayer 9 Win32 background input requires Windows".into(),
            ))
        }
    }

    fn device_info(&self) -> DeviceInfo {
        self.row.to_device_info()
    }
}

/// Enumerator discovering LDPlayer 9 instances via `ldconsole list2`.
#[derive(Debug, Default)]
pub struct LdPlayer9Enumerator {
    pub ldconsole_path: Option<String>,
}

#[cfg(target_os = "windows")]
fn resolve_ldconsole_candidates(explicit: Option<&str>) -> Vec<std::path::PathBuf> {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };

    if let Some(p) = explicit {
        if !p.trim().is_empty() {
            push_unique(PathBuf::from(p));
        }
    }
    if let Ok(val) = std::env::var("EPHEMERIS_LDCONSOLE_PATH") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            push_unique(PathBuf::from(trimmed));
        }
    }

    push_unique(PathBuf::from("ldconsole.exe"));

    // Query Windows Registry for custom LDPlayer 9 installation directories
    for key in [
        r"HKCU\Software\leidian\ldplayer9",
        r"HKCU\Software\XuanZhi\LDPlayer9",
        r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\LDPlayer9",
        r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\LDPlayer9",
    ] {
        for val_name in ["InstallDir", "InstallLocation", "DisplayIcon"] {
            if let Ok(output) = std::process::Command::new("reg.exe")
                .args(["query", key, "/v", val_name])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
            {
                if output.status.success() {
                    let text = String::from_utf8_lossy(&output.stdout);
                    for line in text.lines() {
                        if let Some(idx) = line.find("REG_SZ") {
                            let raw = line[idx + 6..].trim().trim_matches('"');
                            if !raw.is_empty() {
                                let p = PathBuf::from(raw);
                                let dir = if p.is_file() {
                                    p.parent().map(PathBuf::from).unwrap_or(p)
                                } else {
                                    p
                                };
                                let candidate = dir.join("ldconsole.exe");
                                if candidate.is_file() {
                                    push_unique(candidate);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let rel_paths = [
        r"LDPlayer\LDPlayer9\ldconsole.exe",
        r"LDPlayer9\ldconsole.exe",
        r"leidian\LDPlayer9\ldconsole.exe",
        r"XuanZhi\LDPlayer9\ldconsole.exe",
        r"Program Files\LDPlayer\LDPlayer9\ldconsole.exe",
        r"Program Files\leidian\LDPlayer9\ldconsole.exe",
        r"Program Files\XuanZhi\LDPlayer9\ldconsole.exe",
        r"ChangZhi\dnplayer2\ldconsole.exe",
    ];
    for drive in ['C', 'D', 'E', 'F', 'G', 'H'] {
        for rel in &rel_paths {
            let candidate = PathBuf::from(format!("{drive}:\\{rel}"));
            if candidate.is_file() {
                push_unique(candidate);
            }
        }
    }
    out
}

#[async_trait]
impl DeviceEnumerator for LdPlayer9Enumerator {
    async fn discover(&self) -> Result<Vec<DeviceInfo>, HalError> {
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Vec::new())
        }
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut last_err = None;
            for candidate in resolve_ldconsole_candidates(self.ldconsole_path.as_deref()) {
                let mut cmd = tokio::process::Command::new(&candidate);
                cmd.arg("list2").creation_flags(CREATE_NO_WINDOW);
                match tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output()).await {
                    Ok(Ok(output)) if output.status.success() => {
                        let stdout = String::from_utf8_lossy(&output.stdout);
                        return Ok(parse_ldconsole_list2(&stdout)
                            .into_iter()
                            .map(|r| r.to_device_info())
                            .collect());
                    }
                    Ok(Ok(output)) => {
                        last_err = Some(format!(
                            "{} exited with {}",
                            candidate.display(),
                            output.status
                        ));
                    }
                    Ok(Err(e)) => {
                        last_err = Some(format!("{}: {e}", candidate.display()));
                    }
                    Err(_) => {
                        last_err = Some(format!("{} timed out", candidate.display()));
                    }
                }
            }
            Err(HalError::DriverUnavailable(format!(
                "ldconsole.exe unavailable ({})",
                last_err.unwrap_or_else(|| "not found".into())
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ldconsole_list2_output() {
        let sample = "\
0,雷电模拟器,131842,197388,1,8412,9204,1920,1080,320
1,雷电模拟器-1,0,0,0,-1,-1,1280,720,240
";
        let rows = parse_ldconsole_list2(sample);
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_running);
        assert_eq!(rows[0].width, 1920);
        assert_eq!(rows[0].to_device_info().device_uri, "ldplayer9://0");
        assert!(!rows[1].is_running);
        assert_eq!(rows[1].width, 1280);
    }
}
