//! MuMu Player 12 driver (`Driver::MuMu12`, `T1-06`).
//!
//! Uses `external_renderer_ipc.dll` (`nemu_ipc`) shared-memory capture (`< 8ms`)
//! and background touch injection on Windows; gracefully reports unavailable on Linux.

use crate::app_display::{resolve_app_display_candidates, AppDisplayHint, AppDisplayTarget};
use crate::driver::{
    DeviceDriver, DeviceEnumerator, DeviceInfo, DriverCapabilities, DriverKind, HalError,
    PolylineDragOptions, RgbaFrame, SwipeOptions,
};
use crate::viewport::ViewportCalibrator;
use async_trait::async_trait;
use ephemeris_plugin_sdk::{LogicalPoint, PhysicalSize, ViewportTransform};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Configuration for connecting to a MuMu Player 12 instance.
#[derive(Debug, Clone)]
pub struct MuMu12Config {
    pub install_dir: PathBuf,
    pub instance_index: u32,
    pub display_id: i32,
}

impl MuMu12Config {
    /// Parses a canonical URI of the form `"mumu12://<instance_index>"`.
    pub fn from_uri(uri: &str, install_dir: PathBuf) -> Result<Self, HalError> {
        let idx_str = uri
            .strip_prefix("mumu12://")
            .ok_or_else(|| HalError::InvalidConfig(format!("invalid mumu12 URI: {uri}")))?;
        let instance_index: u32 = idx_str
            .parse()
            .map_err(|_| HalError::InvalidConfig(format!("invalid mumu12 index: {idx_str}")))?;
        Ok(Self {
            install_dir,
            instance_index,
            display_id: 0,
        })
    }

    pub fn dll_path(&self) -> PathBuf {
        for candidate in [
            self.install_dir
                .join("nx_device")
                .join("12.0")
                .join("shell")
                .join("sdk")
                .join("external_renderer_ipc.dll"),
            self.install_dir
                .join("nx_main")
                .join("sdk")
                .join("external_renderer_ipc.dll"),
            self.install_dir
                .join("shell")
                .join("sdk")
                .join("external_renderer_ipc.dll"),
        ] {
            if candidate.is_file() {
                return candidate;
            }
        }
        self.install_dir
            .join("shell")
            .join("sdk")
            .join("external_renderer_ipc.dll")
    }
}

/// Process-wide sticky flag: once MuMu V6 `nx_device` rejects `nemu_ipc` touch injection (e.g.
/// `nemu_input_event_touch_up` error code 2), all subsequent `MuMu12Driver` instances skip the
/// broken IPC touch path and go straight to reliable ADB input so zero taps are ever dropped.
#[cfg(target_os = "windows")]
static MUMU_GLOBAL_PREFER_ADB_INPUT: AtomicBool = AtomicBool::new(false);

/// MuMu 12 IPC driver handle (hybrid zero-copy `nemu_capture_display` with automatic reconnect
/// and ADB `screencap` / `input` fallback for MuMu 12 v3/v4/v5/v6 compatibility).
pub struct MuMu12Driver {
    config: MuMu12Config,
    viewport: ViewportTransform,
    adb_fallback_port: u16,
    prefer_adb_input: AtomicBool,
    /// Set when the wanted app runs on a non-default virtual display (MuMu 12 app windows). In
    /// that case `nemu_ipc` display `0` would only show the launcher, so capture is redirected to
    /// a `nemu_ipc` session opened on that display (falling back to `adb screencap -d`), and input
    /// goes through `adb input -d <logical>`, because nemu touch injection only reaches display 0.
    app_display: Option<AppDisplayTarget>,
    /// Resolved ADB serial for this instance (`127.0.0.1:<port>` or `emulator-<n>`), cached after
    /// the first lookup so per-frame / per-tap calls do not each spawn `adb devices -l` (~180 ms).
    adb_serial: std::sync::Mutex<Option<String>>,
    #[cfg(target_os = "windows")]
    ipc_handle: std::sync::Mutex<Option<windows_impl::NemuSession>>,
}

/// Result of [`MuMu12Driver::bind_app_display`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppDisplayBinding {
    /// App is on the main display (or not running); the default display-0 path is used.
    MainDisplay,
    /// Capture and input were redirected to this virtual display.
    Bound(AppDisplayTarget),
    /// The app is on another display but redirection failed; display 0 is kept (with the reason).
    Failed(String),
}

impl MuMu12Driver {
    /// Connects to a MuMu 12 instance via `external_renderer_ipc.dll` on Windows.
    pub fn connect(config: MuMu12Config) -> Result<Self, HalError> {
        #[cfg(target_os = "windows")]
        {
            let ipc = windows_impl::NemuSession::open(&config)?;
            let (viewport, _) =
                ViewportCalibrator::from_resolution(PhysicalSize::new(ipc.width, ipc.height))?;
            let default_adb_port = 16384 + (config.instance_index as u16) * 32;
            Ok(Self {
                config,
                viewport,
                adb_fallback_port: default_adb_port,
                prefer_adb_input: AtomicBool::new(
                    MUMU_GLOBAL_PREFER_ADB_INPUT.load(Ordering::Relaxed),
                ),
                app_display: None,
                adb_serial: std::sync::Mutex::new(None),
                ipc_handle: std::sync::Mutex::new(Some(ipc)),
            })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = config;
            Err(HalError::DriverUnavailable(
                "MuMu 12 nemu_ipc driver is only available on Windows".into(),
            ))
        }
    }

    /// Detects whether the app described by `hint` runs on a non-default virtual display and, if
    /// so, redirects capture and input to it. Never fails the driver: on any problem the default
    /// display-0 behaviour is kept and the reason is returned in [`AppDisplayBinding::Failed`].
    pub async fn bind_app_display(mut self, hint: &AppDisplayHint) -> (Self, AppDisplayBinding) {
        let serial = match self.resolve_mumu_adb_serial().await {
            Ok(s) => s,
            Err(e) => return (self, AppDisplayBinding::Failed(e.to_string())),
        };
        let candidates = match resolve_app_display_candidates(&serial, hint).await {
            Ok(list) if list.is_empty() => return (self, AppDisplayBinding::MainDisplay),
            Ok(list) => list,
            Err(e) => return (self, AppDisplayBinding::Failed(e.to_string())),
        };
        // Preferred capture channel: a live `nemu_ipc` session across all matching displays in
        // priority order. On MuMu 12 an app can leave a stale ghost display (where nemu returns
        // error code 4) alongside the live display (e.g. MementoMori on display 3 vs 5); probing
        // all candidates ensures the live nemu-backed display wins over a dead ghost display.
        for target in &candidates {
            let nemu = open_nemu_session_for_display(&self.config, target.display_id)
                .filter(|session| session.capture_rgba().is_ok())
                .and_then(|session| {
                    ViewportCalibrator::from_resolution(PhysicalSize::new(
                        session.width,
                        session.height,
                    ))
                    .ok()
                    .map(|(viewport, _)| (session, viewport))
                });
            if let Some((session, viewport)) = nemu {
                self.viewport = viewport;
                self.commit_app_display(target.clone(), Some(session));
                return (self, AppDisplayBinding::Bound(target.clone()));
            }
        }
        // Fallback: capture over ADB across candidates in priority order.
        let mut last_err = String::new();
        for target in &candidates {
            match crate::android_direct::AndroidDirectDriver::adb_screencap_rgba_display(
                None,
                &serial,
                Some(target.physical_id),
            )
            .await
            {
                Ok(frame) => {
                    match ViewportCalibrator::from_resolution(PhysicalSize::new(
                        frame.width,
                        frame.height,
                    )) {
                        Ok((viewport, _)) => {
                            self.viewport = viewport;
                            self.commit_app_display(target.clone(), None);
                            return (self, AppDisplayBinding::Bound(target.clone()));
                        }
                        Err(e) => {
                            last_err = format!("viewport calibration failed: {e}");
                        }
                    }
                }
                Err(e) => {
                    last_err = format!("capture of display {} failed: {e}", target.display_id);
                }
            }
        }
        (self, AppDisplayBinding::Failed(last_err))
    }

    /// Switches the driver to `target`: ADB input with `-d`, and capture through `session` (a
    /// `nemu_ipc` session opened on that display) or, when `None`, through `adb screencap -d`.
    /// The previous display-0 nemu session is dropped so it can never serve the bound display.
    fn commit_app_display(&mut self, target: AppDisplayTarget, session: Option<NemuSessionHandle>) {
        // `nemu_ipc` input only reaches display 0: force ADB `input -d` for this driver instance.
        self.prefer_adb_input.store(true, Ordering::Relaxed);
        self.app_display = Some(target);
        #[cfg(target_os = "windows")]
        {
            *self.ipc_handle.lock().unwrap_or_else(|e| e.into_inner()) = session;
        }
        #[cfg(not(target_os = "windows"))]
        let _ = session;
    }

    /// Capture channel currently used for a bound virtual display.
    pub(crate) fn app_display_capture_channel(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            if self.ipc_handle.lock().map(|g| g.is_some()).unwrap_or(false) {
                return "nemu_ipc";
            }
        }
        "adb_screencap"
    }

    /// Android display id (`input -d`) the driver is bound to, when redirected.
    pub fn bound_display_id(&self) -> Option<i32> {
        self.app_display.as_ref().map(|d| d.display_id)
    }

    /// Sets the discovered MuMu ADB port used for automatic touch/swipe fallback if `nemu_ipc`
    /// touch injection fails on newer MuMu V5/V6 builds.
    pub fn with_adb_fallback_port(mut self, port: u16) -> Self {
        self.adb_fallback_port = port;
        self
    }

    async fn resolve_mumu_adb_serial(&self) -> Result<String, HalError> {
        if let Some(cached) = self.adb_serial.lock().ok().and_then(|c| c.clone()) {
            return Ok(cached);
        }
        let serial = self.lookup_mumu_adb_serial().await?;
        if let Ok(mut slot) = self.adb_serial.lock() {
            *slot = Some(serial.clone());
        }
        Ok(serial)
    }

    /// Drops the cached ADB serial so the next call re-runs `adb devices -l`.
    fn invalidate_adb_serial(&self) {
        if let Ok(mut slot) = self.adb_serial.lock() {
            *slot = None;
        }
    }

    async fn lookup_mumu_adb_serial(&self) -> Result<String, HalError> {
        let tcp_serial = format!("127.0.0.1:{}", self.adb_fallback_port);
        let emu_serial = format!("emulator-{}", 5554 + self.config.instance_index * 2);

        if let Ok(devices_out) =
            crate::android_direct::run_adb_command(None, &["devices", "-l"], Duration::from_secs(5))
                .await
        {
            let entries = crate::android_direct::parse_adb_devices_long(&devices_out);
            if entries
                .iter()
                .any(|e| e.serial == tcp_serial && e.state == "device")
            {
                return Ok(tcp_serial);
            }
            if entries
                .iter()
                .any(|e| e.serial == emu_serial && e.state == "device")
            {
                return Ok(emu_serial);
            }
        }

        let _ = crate::android_direct::adb_connect_wireless(None, &tcp_serial).await;
        Ok(tcp_serial)
    }

    /// `input [-d <display>]` prefix tokens for the bound virtual display (empty on display 0).
    fn input_display_args(&self) -> Vec<String> {
        self.app_display
            .as_ref()
            .map(|d| vec!["-d".to_owned(), d.display_id.to_string()])
            .unwrap_or_default()
    }

    async fn adb_swipe_physical(
        &self,
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        duration_ms: u64,
    ) -> Result<(), HalError> {
        let serial = self.resolve_mumu_adb_serial().await?;
        let mut args: Vec<String> = ["-s", &serial, "shell", "input"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        args.extend(self.input_display_args());
        args.extend([
            "swipe".to_owned(),
            x0.to_string(),
            y0.to_string(),
            x1.to_string(),
            y1.to_string(),
            duration_ms.max(80).to_string(),
        ]);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let result =
            crate::android_direct::run_adb_command(None, &refs, Duration::from_secs(10)).await;
        if result.is_err() {
            self.invalidate_adb_serial();
        }
        result.map(|_| ())
    }

    async fn adb_tap_physical(&self, x: i32, y: i32) -> Result<(), HalError> {
        let serial = self.resolve_mumu_adb_serial().await?;
        let mut args: Vec<String> = ["-s", &serial, "shell", "input"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        args.extend(self.input_display_args());
        args.extend(["tap".to_owned(), x.to_string(), y.to_string()]);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let result =
            crate::android_direct::run_adb_command(None, &refs, Duration::from_secs(10)).await;
        if result.is_err() {
            self.invalidate_adb_serial();
        }
        result.map(|_| ())
    }

    /// Long-press drag along `waypoints` on the bound virtual display using one on-device shell
    /// script of `input -d <id> motionevent DOWN/MOVE/UP` (nemu touch only reaches display 0).
    async fn adb_polyline_on_display(
        &self,
        display_id: i32,
        waypoints: &[LogicalPoint],
        options: PolylineDragOptions,
    ) -> Result<(), HalError> {
        let serial = self.resolve_mumu_adb_serial().await?;
        let pts: Vec<_> = waypoints
            .iter()
            .map(|p| self.viewport.logical_to_physical(*p))
            .collect();
        let secs = |ms: u64| format!("{:.3}", ms as f64 / 1000.0);
        let motion = |action: &str, x: i32, y: i32| {
            format!("input -d {display_id} motionevent {action} {x} {y}")
        };
        let mut script = vec![
            motion("DOWN", pts[0].x as i32, pts[0].y as i32),
            format!("sleep {}", secs(options.initial_hold_ms)),
        ];
        let steps = 3u32;
        let step_ms = (options.segment_duration_ms / u64::from(steps)).max(10);
        for pair in pts.windows(2) {
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let x = (pair[0].x as f32 + (pair[1].x as f32 - pair[0].x as f32) * t).round();
                let y = (pair[0].y as f32 + (pair[1].y as f32 - pair[0].y as f32) * t).round();
                script.push(motion("MOVE", x as i32, y as i32));
                script.push(format!("sleep {}", secs(step_ms)));
            }
        }
        if options.end_hold_ms > 0 {
            script.push(format!("sleep {}", secs(options.end_hold_ms)));
        }
        let last = pts[pts.len() - 1];
        script.push(motion("UP", last.x as i32, last.y as i32));
        let script = script.join("; ");
        crate::android_direct::run_adb_command(
            None,
            &["-s", &serial, "shell", &script],
            Duration::from_secs(60),
        )
        .await
        .map(|_| ())
    }

    /// Creates a metadata-only `DeviceInfo` entry for an enumerated MuMu 12 instance.
    pub fn build_device_info(
        instance_index: u32,
        width: u32,
        height: u32,
        is_running: bool,
    ) -> DeviceInfo {
        let (viewport, _) = ViewportCalibrator::from_resolution(PhysicalSize::new(
            width.max(1280),
            height.max(720),
        ))
        .unwrap_or((
            ViewportTransform::identity_1080p(),
            crate::viewport::ViewportLayout::Native16By9,
        ));
        DeviceInfo {
            device_uri: format!("mumu12://{instance_index}"),
            driver: DriverKind::Mumu12,
            display_name: format!("MuMu 12 #{instance_index}"),
            physical_size: PhysicalSize::new(viewport.physical_width, viewport.physical_height),
            viewport,
            is_running,
            capabilities: DriverCapabilities {
                supports_background_capture: true,
                supports_minimized_capture: true,
                supports_polyline_drag: true,
                estimated_capture_latency_ms: 8,
            },
        }
    }
}

#[async_trait]
impl DeviceDriver for MuMu12Driver {
    async fn capture_rgba_frame(&self) -> Result<RgbaFrame, HalError> {
        // App on a virtual display: display 0 would only show the launcher. Capture the app's
        // display through the `nemu_ipc` session bound to it (fast), and only if that session is
        // unavailable fall back to `adb screencap -d <physical id>` for every frame.
        if let Some(bound) = self.app_display.as_ref() {
            #[cfg(target_os = "windows")]
            {
                let mut last_err = None;
                for attempt in 0..3u32 {
                    if attempt > 0 {
                        tokio::time::sleep(Duration::from_millis(30 * u64::from(attempt))).await;
                    }
                    let res = self
                        .ipc_handle
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|s| s.capture_rgba()));
                    match res {
                        Some(Ok(frame)) => return Ok(frame),
                        Some(Err(e)) => last_err = Some(e),
                        None => break,
                    }
                }
                if last_err.is_some() {
                    tracing::warn!(
                        "mumu12: capture on display {} via nemu_ipc failed; falling back to adb screencap for this frame",
                        bound.display_id
                    );
                }
            }
            let serial = self.resolve_mumu_adb_serial().await?;
            return crate::android_direct::AndroidDirectDriver::adb_screencap_rgba_display(
                None,
                &serial,
                Some(bound.physical_id),
            )
            .await;
        }
        #[cfg(target_os = "windows")]
        {
            let mut last_err = None;
            // Try zero-copy `nemu_capture_display` up to 3 times; on transient error code 2
            // (GPU buffer busy or stale IPC handle on MuMu V6), reconnect the IPC session once.
            for attempt in 0..4u32 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_millis(60 * u64::from(attempt))).await;
                }
                if attempt == 2 {
                    if let Ok(mut guard) = self.ipc_handle.lock() {
                        *guard = None;
                        if let Ok(reopened) = windows_impl::NemuSession::open(&self.config) {
                            *guard = Some(reopened);
                        }
                    }
                }
                let res = self
                    .ipc_handle
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.capture_rgba()));
                match res {
                    Some(Ok(frame)) => return Ok(frame),
                    Some(Err(e)) => last_err = Some(e),
                    None => {}
                }
            }
            // Self-healing fallback: capture via MuMu's local ADB screencap so long scans never abort.
            if let Ok(serial) = self.resolve_mumu_adb_serial().await {
                if let Ok(frame) =
                    crate::android_direct::AndroidDirectDriver::adb_screencap_rgba(None, &serial)
                        .await
                {
                    return Ok(frame);
                }
            }
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Err(HalError::DriverUnavailable(
            "MuMu 12 IPC session is not connected".into(),
        ))
    }

    async fn tap(&self, point: LogicalPoint, hold: Duration) -> Result<(), HalError> {
        let phys = self.viewport.logical_to_physical(point);
        if self.prefer_adb_input.load(Ordering::Relaxed) {
            return self.adb_tap_physical(phys.x as i32, phys.y as i32).await;
        }
        #[cfg(target_os = "windows")]
        {
            let down_ok = self
                .ipc_handle
                .lock()
                .ok()
                .and_then(|g| {
                    g.as_ref()
                        .map(|s| s.touch_down(phys.x as i32, phys.y as i32))
                })
                .transpose()
                .is_ok();
            if down_ok {
                tokio::time::sleep(hold).await;
                let up_ok = self
                    .ipc_handle
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.touch_up()))
                    .transpose()
                    .is_ok();
                if up_ok {
                    return Ok(());
                }
                // MuMu V6 `nx_device` returns error code 2 on `touch_up` and ignores the tap:
                // persist ADB input mode and immediately execute this tap via ADB so it is never lost!
                self.prefer_adb_input.store(true, Ordering::Relaxed);
                MUMU_GLOBAL_PREFER_ADB_INPUT.store(true, Ordering::Relaxed);
                return self.adb_tap_physical(phys.x as i32, phys.y as i32).await;
            }
            self.prefer_adb_input.store(true, Ordering::Relaxed);
            MUMU_GLOBAL_PREFER_ADB_INPUT.store(true, Ordering::Relaxed);
            return self.adb_tap_physical(phys.x as i32, phys.y as i32).await;
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = hold;
            Err(HalError::DriverUnavailable(
                "MuMu 12 IPC session is not connected".into(),
            ))
        }
    }

    async fn swipe(
        &self,
        start: LogicalPoint,
        end: LogicalPoint,
        options: SwipeOptions,
    ) -> Result<(), HalError> {
        let p0 = self.viewport.logical_to_physical(start);
        let p1 = self.viewport.logical_to_physical(end);
        if self.prefer_adb_input.load(Ordering::Relaxed) {
            return self
                .adb_swipe_physical(
                    p0.x as i32,
                    p0.y as i32,
                    p1.x as i32,
                    p1.y as i32,
                    options.duration_ms + options.end_hold_ms,
                )
                .await;
        }
        #[cfg(target_os = "windows")]
        {
            let steps = options.steps.max(2);
            let step_sleep = Duration::from_millis((options.duration_ms / steps as u64).max(4));
            let down_ok = self
                .ipc_handle
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| s.touch_down(p0.x as i32, p0.y as i32)))
                .transpose()
                .is_ok();
            if !down_ok {
                self.prefer_adb_input.store(true, Ordering::Relaxed);
                MUMU_GLOBAL_PREFER_ADB_INPUT.store(true, Ordering::Relaxed);
                return self
                    .adb_swipe_physical(
                        p0.x as i32,
                        p0.y as i32,
                        p1.x as i32,
                        p1.y as i32,
                        options.duration_ms + options.end_hold_ms,
                    )
                    .await;
            }
            for i in 1..=steps {
                let t = i as f32 / steps as f32;
                let x = (p0.x as f32 + (p1.x as f32 - p0.x as f32) * t).round() as i32;
                let y = (p0.y as f32 + (p1.y as f32 - p0.y as f32) * t).round() as i32;
                tokio::time::sleep(step_sleep).await;
                let step_ok = self
                    .ipc_handle
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|s| s.touch_down(x, y)))
                    .transpose()
                    .is_ok();
                if !step_ok {
                    break;
                }
            }
            if options.end_hold_ms > 0 {
                tokio::time::sleep(Duration::from_millis(options.end_hold_ms)).await;
            }
            let up_ok = self
                .ipc_handle
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| s.touch_up()))
                .transpose()
                .is_ok();
            if !up_ok {
                // MuMu V6 `nx_device` may return code 2 on legacy `touch_up` even after the
                // drag completed; switch subsequent inputs to reliable ADB `input swipe`.
                self.prefer_adb_input.store(true, Ordering::Relaxed);
                MUMU_GLOBAL_PREFER_ADB_INPUT.store(true, Ordering::Relaxed);
            }
            return Ok(());
        }
        #[cfg(not(target_os = "windows"))]
        Err(HalError::DriverUnavailable(
            "MuMu 12 IPC session is not connected".into(),
        ))
    }

    async fn long_press_drag_polyline(
        &self,
        waypoints: &[LogicalPoint],
        options: PolylineDragOptions,
    ) -> Result<(), HalError> {
        if waypoints.len() < 2 {
            return Err(HalError::InputFailed(
                "long_press_drag_polyline requires at least 2 waypoints".into(),
            ));
        }
        if let Some(display) = self.app_display.as_ref() {
            return self
                .adb_polyline_on_display(display.display_id, waypoints, options)
                .await;
        }
        #[cfg(target_os = "windows")]
        {
            let first = self.viewport.logical_to_physical(waypoints[0]);
            if let Ok(guard) = self.ipc_handle.lock() {
                if let Some(ref session) = *guard {
                    session.touch_down(first.x as i32, first.y as i32)?;
                } else {
                    return Err(HalError::DriverUnavailable(
                        "MuMu 12 IPC session is not connected".into(),
                    ));
                }
            }
            tokio::time::sleep(Duration::from_millis(options.initial_hold_ms)).await;
            for window in waypoints.windows(2) {
                let a = self.viewport.logical_to_physical(window[0]);
                let b = self.viewport.logical_to_physical(window[1]);
                let steps = 8u32;
                let dt = Duration::from_millis((options.segment_duration_ms / steps as u64).max(4));
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let x = (a.x as f32 + (b.x as f32 - a.x as f32) * t).round() as i32;
                    let y = (a.y as f32 + (b.y as f32 - a.y as f32) * t).round() as i32;
                    tokio::time::sleep(dt).await;
                    if let Ok(guard) = self.ipc_handle.lock() {
                        if let Some(ref session) = *guard {
                            session.touch_down(x, y)?;
                        }
                    }
                }
            }
            if options.end_hold_ms > 0 {
                tokio::time::sleep(Duration::from_millis(options.end_hold_ms)).await;
            }
            if let Ok(guard) = self.ipc_handle.lock() {
                if let Some(ref session) = *guard {
                    session.touch_up()?;
                }
            }
            return Ok(());
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = options;
            Err(HalError::DriverUnavailable(
                "MuMu 12 IPC session is not connected".into(),
            ))
        }
    }

    fn device_info(&self) -> DeviceInfo {
        Self::build_device_info(
            self.config.instance_index,
            self.viewport.physical_width,
            self.viewport.physical_height,
            true,
        )
    }
}

/// Parsed JSON output entry from `MuMuManager.exe info -v all`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuMuInstanceInfo {
    pub index: u32,
    pub name: String,
    pub is_running: bool,
    pub adb_port: u16,
    pub width: u32,
    pub height: u32,
}

fn json_to_u64(v: &serde_json::Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_i64().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

fn json_to_bool(v: &serde_json::Value) -> Option<bool> {
    if let Some(b) = v.as_bool() {
        return Some(b);
    }
    if let Some(n) = v.as_i64() {
        return Some(n != 0);
    }
    if let Some(s) = v.as_str() {
        return match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "start_finished" | "running" => Some(true),
            "false" | "0" | "stopped" => Some(false),
            _ => None,
        };
    }
    None
}

/// Parses stdout from `MuMuManager.exe info -v all` (supports MuMu 12 v3/v4/v5/v6 formats:
/// single object, keyed map `{"0": {...}}`, or array, with integer or string `"index"`).
pub fn parse_mumu_manager_info(stdout: &str) -> Vec<MuMuInstanceInfo> {
    let cleaned = stdout.trim().trim_start_matches('\u{FEFF}');
    let json_slice = match cleaned.find(['{', '[']) {
        Some(pos) => &cleaned[pos..],
        None => return Vec::new(),
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_slice) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let parse_obj = |obj: &serde_json::Map<String, serde_json::Value>,
                     fallback_key: Option<&str>|
     -> Option<MuMuInstanceInfo> {
        let index = obj
            .get("index")
            .and_then(json_to_u64)
            .or_else(|| fallback_key.and_then(|k| k.trim().parse::<u64>().ok()))?
            as u32;
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("MuMu 12")
            .to_owned();
        let is_running = [
            obj.get("is_android_started"),
            obj.get("is_process_started"),
            obj.get("player_state"),
        ]
        .into_iter()
        .flatten()
        .any(|v| json_to_bool(v).unwrap_or(false));
        let adb_port = obj
            .get("adb_port")
            .and_then(json_to_u64)
            .unwrap_or(16384 + (index as u64) * 32) as u16;
        let width = obj
            .get("resolution_width")
            .or_else(|| obj.get("width"))
            .and_then(json_to_u64)
            .unwrap_or(1920) as u32;
        let height = obj
            .get("resolution_height")
            .or_else(|| obj.get("height"))
            .and_then(json_to_u64)
            .unwrap_or(1080) as u32;
        Some(MuMuInstanceInfo {
            index,
            name,
            is_running,
            adb_port,
            width,
            height,
        })
    };

    if let Some(arr) = val.as_array() {
        for item in arr {
            if let Some(sub) = item.as_object() {
                if let Some(parsed) = parse_obj(sub, None) {
                    out.push(parsed);
                }
            }
        }
    } else if let Some(map) = val.as_object() {
        if map.contains_key("index") || map.contains_key("adb_port") {
            if let Some(item) = parse_obj(map, None) {
                out.push(item);
            }
        } else {
            for (k, v) in map {
                if let Some(sub) = v.as_object() {
                    if let Some(item) = parse_obj(sub, Some(k)) {
                        out.push(item);
                    }
                }
            }
        }
    }
    out.sort_by_key(|i| i.index);
    out
}

/// Enumerator discovering running MuMu 12 instances (via `MuMuManager.exe info -v all` on Windows).
#[derive(Debug, Default)]
pub struct MuMu12Enumerator;

#[cfg(target_os = "windows")]
fn query_windows_reg_install_dirs(keys: &[&str], value_names: &[&str]) -> Vec<std::path::PathBuf> {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut dirs = Vec::new();
    for key in keys {
        for val_name in value_names {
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
                                if let Some(dir) = if p.is_file() {
                                    p.parent().map(PathBuf::from)
                                } else {
                                    Some(p)
                                } {
                                    if !dirs.contains(&dir) {
                                        dirs.push(dir);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    dirs
}

#[cfg(target_os = "windows")]
fn resolve_mumu_manager_candidates() -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };

    for env_key in ["EPHEMERIS_MUMU_MANAGER_PATH", "MUMU_MANAGER_PATH"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                push_unique(PathBuf::from(trimmed));
            }
        }
    }

    push_unique(PathBuf::from("MuMuManager.exe"));

    // Query Windows Registry for custom installation locations (MuMu 12 v3/v4/v5)
    let reg_dirs = query_windows_reg_install_dirs(
        &[
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer-12.0",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMu Player 12",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayerGlobal-12.0",
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\MuMuPlayer-12.0",
            r"HKCU\Software\Netease\MuMuPlayer-12.0",
        ],
        &["InstallLocation", "DisplayIcon", "UninstallString"],
    );
    for base in reg_dirs {
        for rel in [
            "MuMuManager.exe",
            r"shell\MuMuManager.exe",
            r"nx_main\MuMuManager.exe",
            r"..\shell\MuMuManager.exe",
            r"..\nx_main\MuMuManager.exe",
        ] {
            let candidate = base.join(rel);
            if candidate.is_file() {
                push_unique(candidate);
            }
        }
    }

    let rel_paths = [
        r"Program Files\Netease\MuMuPlayer-12.0\shell\MuMuManager.exe",
        r"Program Files\Netease\MuMuPlayer-12.0\nx_main\MuMuManager.exe",
        r"Program Files\Netease\MuMu Player 12\shell\MuMuManager.exe",
        r"Program Files\Netease\MuMu Player 12\nx_main\MuMuManager.exe",
        r"Program Files\Netease\MuMuPlayerGlobal-12.0\shell\MuMuManager.exe",
        r"Program Files\Netease\MuMuPlayerGlobal-12.0\nx_main\MuMuManager.exe",
        r"Program Files\Netease\MuMu\nx_main\MuMuManager.exe",
        r"Program Files (x86)\Netease\MuMuPlayer-12.0\shell\MuMuManager.exe",
        r"Netease\MuMuPlayer-12.0\shell\MuMuManager.exe",
        r"Netease\MuMuPlayer-12.0\nx_main\MuMuManager.exe",
        r"Netease\MuMu Player 12\shell\MuMuManager.exe",
        r"Netease\MuMu Player 12\nx_main\MuMuManager.exe",
        r"Netease\MuMu\nx_main\MuMuManager.exe",
        r"MuMuPlayer-12.0\shell\MuMuManager.exe",
        r"MuMuPlayer-12.0\nx_main\MuMuManager.exe",
        r"MuMu Player 12\shell\MuMuManager.exe",
        r"MuMu Player 12\nx_main\MuMuManager.exe",
        r"MuMu\nx_main\MuMuManager.exe",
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

impl MuMu12Enumerator {
    /// Returns raw MuMu instance metadata (including `adb_port`) from `MuMuManager.exe info -v all`.
    pub async fn discover_instances(&self) -> Result<Vec<MuMuInstanceInfo>, HalError> {
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Vec::new())
        }
        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut last_err = None;
            for candidate in resolve_mumu_manager_candidates() {
                let mut cmd = tokio::process::Command::new(&candidate);
                cmd.args(["info", "-v", "all"])
                    .creation_flags(CREATE_NO_WINDOW);
                match tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output()).await {
                    Ok(Ok(output)) if output.status.success() => {
                        let stdout = String::from_utf8_lossy(&output.stdout);
                        let parsed = parse_mumu_manager_info(&stdout);
                        if !parsed.is_empty() {
                            return Ok(parsed);
                        }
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
                "MuMuManager.exe unavailable ({})",
                last_err.unwrap_or_else(|| "not found".into())
            )))
        }
    }

    /// Resolves the detected MuMu 12 installation root directory on Windows.
    pub fn resolve_install_dir() -> Option<PathBuf> {
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
        #[cfg(target_os = "windows")]
        {
            for cand in resolve_mumu_manager_candidates() {
                if !cand.is_file() {
                    continue;
                }
                if let Some(parent) = cand.parent() {
                    let parent_name = parent
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if parent_name == "shell" || parent_name == "nx_main" {
                        if let Some(root) = parent.parent() {
                            return Some(root.to_path_buf());
                        }
                    }
                    return Some(parent.to_path_buf());
                }
            }
            None
        }
    }
}

#[async_trait]
impl DeviceEnumerator for MuMu12Enumerator {
    async fn discover(&self) -> Result<Vec<DeviceInfo>, HalError> {
        let instances = self.discover_instances().await?;
        Ok(instances
            .into_iter()
            .map(|m| MuMu12Driver::build_device_info(m.index, m.width, m.height, m.is_running))
            .collect())
    }
}

#[cfg(target_os = "windows")]
type NemuSessionHandle = windows_impl::NemuSession;
#[cfg(not(target_os = "windows"))]
type NemuSessionHandle = NemuSessionStub;

/// Opens a `nemu_ipc` session bound to `display_id` (same numbering as the Android logical
/// display id). Returns `None` when nemu cannot serve that display (e.g. the display is not
/// backed by a nemu renderer, or on non-Windows hosts); callers then fall back to ADB.
#[cfg(target_os = "windows")]
fn open_nemu_session_for_display(
    config: &MuMu12Config,
    display_id: i32,
) -> Option<NemuSessionHandle> {
    let mut cfg = config.clone();
    cfg.display_id = display_id;
    match windows_impl::NemuSession::open(&cfg) {
        Ok(session) => Some(session),
        Err(e) => {
            tracing::info!(
                "mumu12: nemu_ipc cannot serve display {display_id} ({e}); using adb screencap"
            );
            None
        }
    }
}

/// Placeholder so the display-binding logic type-checks on hosts without `nemu_ipc`.
#[cfg(not(target_os = "windows"))]
#[allow(dead_code)]
struct NemuSessionStub {
    width: u32,
    height: u32,
}

#[cfg(not(target_os = "windows"))]
impl NemuSessionStub {
    fn capture_rgba(&self) -> Result<RgbaFrame, HalError> {
        let _ = (self.width, self.height);
        Err(HalError::DriverUnavailable(
            "MuMu 12 nemu_ipc is only available on Windows".into(),
        ))
    }
}

#[cfg(not(target_os = "windows"))]
fn open_nemu_session_for_display(
    _config: &MuMu12Config,
    _display_id: i32,
) -> Option<NemuSessionHandle> {
    None
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type FnConnect = unsafe extern "C" fn(*const u16, i32) -> i32;
    type FnDisconnect = unsafe extern "C" fn(i32);
    type FnCaptureDisplay = unsafe extern "C" fn(i32, u32, i32, *mut i32, *mut i32, *mut u8) -> i32;
    type FnTouchDown = unsafe extern "C" fn(i32, i32, i32, i32) -> i32;
    type FnTouchUp = unsafe extern "C" fn(i32, i32) -> i32;
    type FnFingerTouchDown = unsafe extern "C" fn(i32, i32, i32, i32, i32) -> i32;
    type FnFingerTouchUp = unsafe extern "C" fn(i32, i32, i32) -> i32;

    pub struct NemuSession {
        module: HMODULE,
        handle: i32,
        display_id: i32,
        pub width: u32,
        pub height: u32,
        fn_disconnect: FnDisconnect,
        fn_capture: FnCaptureDisplay,
        fn_touch_down: FnTouchDown,
        fn_touch_up: FnTouchUp,
        fn_finger_touch_down: Option<FnFingerTouchDown>,
        fn_finger_touch_up: Option<FnFingerTouchUp>,
    }

    // SAFETY: MuMu external_renderer_ipc handle is thread-safe per instance or serialized by caller.
    unsafe impl Send for NemuSession {}
    unsafe impl Sync for NemuSession {}

    impl NemuSession {
        pub fn open(config: &MuMu12Config) -> Result<Self, HalError> {
            let dll_path = config.dll_path();
            if !dll_path.is_file() {
                return Err(HalError::DriverUnavailable(format!(
                    "MuMu 12 IPC DLL not found at {}",
                    dll_path.display()
                )));
            }
            let wide_dll: Vec<u16> = OsStr::new(&dll_path)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();

            // SAFETY: Standard Win32 LoadLibraryW & GetProcAddress on verified DLL path.
            unsafe {
                let module = LoadLibraryW(wide_dll.as_ptr());
                if module.is_null() {
                    return Err(HalError::DriverUnavailable(
                        "LoadLibraryW failed for external_renderer_ipc.dll".into(),
                    ));
                }

                let load_sym = |name: &[u8]| -> Result<*const std::ffi::c_void, HalError> {
                    let ptr = GetProcAddress(module, name.as_ptr());
                    match ptr {
                        Some(p) => Ok(p as *const std::ffi::c_void),
                        None => Err(HalError::DriverUnavailable(format!(
                            "missing symbol {} in external_renderer_ipc.dll",
                            String::from_utf8_lossy(name)
                        ))),
                    }
                };

                let fn_connect: FnConnect = std::mem::transmute(load_sym(b"nemu_connect\0")?);
                let fn_disconnect: FnDisconnect =
                    std::mem::transmute(load_sym(b"nemu_disconnect\0")?);
                let fn_capture: FnCaptureDisplay =
                    std::mem::transmute(load_sym(b"nemu_capture_display\0")?);
                let fn_touch_down: FnTouchDown =
                    std::mem::transmute(load_sym(b"nemu_input_event_touch_down\0")?);
                let fn_touch_up: FnTouchUp =
                    std::mem::transmute(load_sym(b"nemu_input_event_touch_up\0")?);
                let fn_finger_touch_down: Option<FnFingerTouchDown> =
                    GetProcAddress(module, b"nemu_input_event_finger_touch_down\0".as_ptr())
                        .map(|p| std::mem::transmute(p as *const std::ffi::c_void));
                let fn_finger_touch_up: Option<FnFingerTouchUp> =
                    GetProcAddress(module, b"nemu_input_event_finger_touch_up\0".as_ptr())
                        .map(|p| std::mem::transmute(p as *const std::ffi::c_void));

                // MuMu 12 v3/v4 expects <install_dir>, while MuMu v5/v6 (nx_device) may expect
                // <install_dir>\nx_device\12.0 or <install_dir>. Try both cleanly.
                let mut connect_dirs = vec![config.install_dir.clone()];
                let nx_dev = config.install_dir.join("nx_device").join("12.0");
                if nx_dev.is_dir() {
                    connect_dirs.push(nx_dev);
                }
                let mut handle = 0;
                for dir in &connect_dirs {
                    let wide_dir: Vec<u16> = OsStr::new(dir)
                        .encode_wide()
                        .chain(std::iter::once(0))
                        .collect();
                    handle = fn_connect(wide_dir.as_ptr(), config.instance_index as i32);
                    if handle != 0 {
                        break;
                    }
                }
                if handle == 0 {
                    FreeLibrary(module);
                    return Err(HalError::DeviceNotFound(format!(
                        "nemu_connect failed for instance {}",
                        config.instance_index
                    )));
                }

                let mut width = 0i32;
                let mut height = 0i32;
                let rc = fn_capture(
                    handle,
                    config.display_id as u32,
                    0,
                    &mut width,
                    &mut height,
                    std::ptr::null_mut(),
                );
                if rc != 0 || width <= 0 || height <= 0 {
                    fn_disconnect(handle);
                    FreeLibrary(module);
                    return Err(HalError::CaptureFailed(
                        "failed to query MuMu 12 display dimensions".into(),
                    ));
                }

                Ok(Self {
                    module,
                    handle,
                    display_id: config.display_id,
                    width: width as u32,
                    height: height as u32,
                    fn_disconnect,
                    fn_capture,
                    fn_touch_down,
                    fn_touch_up,
                    fn_finger_touch_down,
                    fn_finger_touch_up,
                })
            }
        }

        pub fn capture_rgba(&self) -> Result<RgbaFrame, HalError> {
            let mut width = self.width as i32;
            let mut height = self.height as i32;
            let len = (self.width as usize) * (self.height as usize) * 4;
            let mut buf = vec![0u8; len];
            // SAFETY: buffer is allocated to exact RGBA size queried from nemu_capture_display.
            let rc = unsafe {
                (self.fn_capture)(
                    self.handle,
                    self.display_id as u32,
                    len as i32,
                    &mut width,
                    &mut height,
                    buf.as_mut_ptr(),
                )
            };
            if rc != 0 {
                return Err(HalError::CaptureFailed(format!(
                    "nemu_capture_display returned error code {rc}"
                )));
            }
            // MuMu returns bottom-up RGBA; flip vertically to top-down RGBA8888.
            let row_bytes = (self.width as usize) * 4;
            let mut top_down = vec![0u8; len];
            for y in 0..(self.height as usize) {
                let src_row = (self.height as usize - 1 - y) * row_bytes;
                let dst_row = y * row_bytes;
                top_down[dst_row..dst_row + row_bytes]
                    .copy_from_slice(&buf[src_row..src_row + row_bytes]);
            }
            RgbaFrame::new(self.width, self.height, top_down, 0)
        }

        pub fn touch_down(&self, x: i32, y: i32) -> Result<(), HalError> {
            let rc = if let Some(f) = self.fn_finger_touch_down {
                unsafe { f(self.handle, self.display_id, 1, x, y) }
            } else {
                unsafe { (self.fn_touch_down)(self.handle, self.display_id, x, y) }
            };
            if rc != 0 {
                return Err(HalError::InputFailed(format!(
                    "nemu_input_event_touch_down failed: {rc}"
                )));
            }
            Ok(())
        }

        pub fn touch_up(&self) -> Result<(), HalError> {
            let rc = if let Some(f) = self.fn_finger_touch_up {
                unsafe { f(self.handle, self.display_id, 1) }
            } else {
                unsafe { (self.fn_touch_up)(self.handle, self.display_id) }
            };
            if rc != 0 {
                return Err(HalError::InputFailed(format!(
                    "nemu_input_event_touch_up failed: {rc}"
                )));
            }
            Ok(())
        }
    }

    impl Drop for NemuSession {
        fn drop(&mut self) {
            unsafe {
                (self.fn_disconnect)(self.handle);
                FreeLibrary(self.module);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mumu12_uri_and_manager_json() {
        let cfg =
            MuMu12Config::from_uri("mumu12://2", PathBuf::from("C:/Program Files/MuMu")).unwrap();
        assert_eq!(cfg.instance_index, 2);
        assert!(cfg.dll_path().ends_with("external_renderer_ipc.dll"));

        let sample = r#"{
            "0": {"index": 0, "name": "MuMu-Main", "is_process_started": true, "adb_port": 16384, "resolution_width": 1920, "resolution_height": 1080},
            "1": {"index": 1, "name": "MuMu-Alt", "is_process_started": false, "adb_port": 16416, "resolution_width": 1280, "resolution_height": 720}
        }"#;
        let list = parse_mumu_manager_info(sample);
        assert_eq!(list.len(), 2);
        assert!(list[0].is_running);
        assert_eq!(list[1].adb_port, 16416);

        // Real MuMu 12 v5/v6 nx_main JSON (string "index", is_android_started, single object + UTF-8 BOM)
        let v6_sample = "\u{FEFF}{\"adb_host_ip\":\"127.0.0.1\",\"adb_port\":16384,\"index\":\"0\",\"is_android_started\":true,\"is_process_started\":true,\"name\":\"MuMu安卓设备\",\"player_state\":\"start_finished\"}";
        let v6_list = parse_mumu_manager_info(v6_sample);
        assert_eq!(v6_list.len(), 1);
        assert_eq!(v6_list[0].index, 0);
        assert!(v6_list[0].is_running);
        assert_eq!(v6_list[0].adb_port, 16384);
    }
}
