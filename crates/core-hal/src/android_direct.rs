//! Android Direct (ADB + Scrcpy protocol) driver (`Driver::AndroidDirect`, `T1-08`).
//!
//! Enumerates USB / wireless ADB devices, pushes headless `scrcpy-server` to `/data/local/tmp`,
//! and encodes Scrcpy v2 `INJECT_TOUCH_EVENT` control packets for continuous long-press polyline
//! dragging without Root or installing an APK.

use crate::driver::{DeviceEnumerator, DeviceInfo, DriverCapabilities, DriverKind, HalError};
use crate::viewport::{ViewportCalibrator, ViewportLayout};
use async_trait::async_trait;
use ephemeris_plugin_sdk::{PhysicalSize, ViewportTransform};
use serde::{Deserialize, Serialize};

/// Scrcpy v2 control message type for `INJECT_TOUCH_EVENT`.
pub const SCRCPY_MSG_INJECT_TOUCH_EVENT: u8 = 2;
/// Android `MotionEvent` action constants.
pub const AMOTION_EVENT_ACTION_DOWN: u8 = 0;
pub const AMOTION_EVENT_ACTION_UP: u8 = 1;
pub const AMOTION_EVENT_ACTION_MOVE: u8 = 2;

/// Parsed line from `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbDeviceEntry {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
}

/// Discovered LAN mDNS wireless ADB endpoint from `adb mdns services`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbMdnsService {
    pub instance_name: String,
    pub service_type: String,
    pub address: String,
    pub is_pairing: bool,
}

/// Result returned when switching a USB Android device into Wi-Fi TCP/IP ADB mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbTcpipResult {
    pub serial: Option<String>,
    pub port: u16,
    pub detected_ip: Option<String>,
    pub suggested_address: Option<String>,
    pub message: String,
}

/// Parses stdout produced by `adb mdns services`.
pub fn parse_adb_mdns_services(stdout: &str) -> Vec<AdbMdnsService> {
    let mut services = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("List of discovered")
            || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(instance_name) = parts.next() else {
            continue;
        };
        let Some(raw_type) = parts.next() else {
            continue;
        };
        let Some(address) = parts.next() else {
            continue;
        };
        let service_type = raw_type.trim_end_matches('.').to_owned();
        let is_pairing = service_type.contains("pairing");
        services.push(AdbMdnsService {
            instance_name: instance_name.to_owned(),
            service_type,
            address: address.to_owned(),
            is_pairing,
        });
    }
    services
}

/// Returns true if an ADB serial refers to an Android emulator rather than a physical phone.
pub fn is_emulator_adb_serial(serial: &str) -> bool {
    serial.starts_with("emulator-")
        || serial.starts_with("127.0.0.1:")
        || serial.starts_with("localhost:")
}

/// Selects the target physical USB phone serial when `--serial` is omitted for `adb tcpip`.
pub fn select_physical_usb_serial(entries: &[AdbDeviceEntry]) -> Result<String, HalError> {
    let usb_phones: Vec<&AdbDeviceEntry> = entries
        .iter()
        .filter(|d| {
            d.state == "device"
                && !is_emulator_adb_serial(&d.serial)
                && !is_wireless_adb_serial(&d.serial)
        })
        .collect();
    match usb_phones.as_slice() {
        [only] => Ok(only.serial.clone()),
        [] => Err(HalError::DriverUnavailable(
            "未检测到已授权的 USB 实体手机（已自动跳过模拟器/无线设备）；请插上手机并允许 USB 调试，或使用 --serial 手动指定".into(),
        )),
        many => {
            let list = many
                .iter()
                .map(|d| d.serial.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(HalError::InputFailed(format!(
                "检测到多台 USB 手机 ({list})，请使用 --serial <序列号> 指定目标设备"
            )))
        }
    }
}

/// Extracts the device's LAN Wi-Fi IPv4 address from `adb shell ip route` output.
pub fn parse_android_wifi_ip(stdout: &str) -> Option<String> {
    let mut fallback = None;
    for line in stdout.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if let Some(pos) = tokens.iter().position(|&t| t == "src") {
            if let Some(&ip) = tokens.get(pos + 1) {
                if !ip.starts_with("127.") && ip != "10.0.2.15" && ip.contains('.') {
                    if line.contains("wlan") {
                        return Some(ip.to_owned());
                    }
                    if fallback.is_none() {
                        fallback = Some(ip.to_owned());
                    }
                }
            }
        }
    }
    fallback
}

/// Returns true if an ADB serial refers to a Wi-Fi / wireless ADB transport.
pub fn is_wireless_adb_serial(serial: &str) -> bool {
    serial.contains(':') || serial.contains("_adb-tls-connect")
}

/// Parses `adb exec-out screencap` (no `-p`) output: little-endian `width, height, format`
/// (+ a colorspace word on Android 9+), followed by top-down pixels. Only `RGBA_8888`
/// (`format == 1`) with an exactly matching payload length is accepted.
pub fn parse_raw_screencap(bytes: &[u8], ts_ms: u64) -> Option<crate::driver::RgbaFrame> {
    let word = |i: usize| -> Option<u32> {
        bytes
            .get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (width, height, format) = (word(0)?, word(4)?, word(8)?);
    if format != 1 || width == 0 || height == 0 || width > 16_384 || height > 16_384 {
        return None;
    }
    let pixels = (width as usize) * (height as usize) * 4;
    let header = [16usize, 12]
        .into_iter()
        .find(|h| bytes.len() == h + pixels)?;
    crate::driver::RgbaFrame::new(width, height, bytes[header..].to_vec(), ts_ms).ok()
}

/// Drops any text that precedes the PNG signature in `adb exec-out screencap -p` output.
///
/// On multi-display Android builds (MuMu 12 app windows) `screencap` without `-d` first writes
/// `[Warning] Multiple displays were found, ...` to stdout, which otherwise breaks PNG decoding
/// with `Invalid PNG signature`. Output without the signature is returned unchanged so the
/// decoder still reports the real error.
pub fn strip_to_png_signature(bytes: &[u8]) -> &[u8] {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    bytes
        .windows(SIGNATURE.len())
        .position(|w| w == SIGNATURE)
        .map_or(bytes, |pos| &bytes[pos..])
}

/// Parses stdout produced by `adb devices -l`.
pub fn parse_adb_devices_long(stdout: &str) -> Vec<AdbDeviceEntry> {
    let mut devices = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("List of devices") || trimmed.starts_with('*')
        {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else {
            continue;
        };
        let Some(state) = parts.next() else {
            continue;
        };
        let mut model = None;
        for token in parts {
            if let Some(val) = token.strip_prefix("model:") {
                model = Some(val.to_owned());
            }
        }
        devices.push(AdbDeviceEntry {
            serial: serial.to_owned(),
            state: state.to_owned(),
            model,
        });
    }
    devices
}

/// Encodes a Scrcpy v2.x `INJECT_TOUCH_EVENT` (32-byte big-endian) control packet.
#[allow(clippy::too_many_arguments)]
pub fn encode_scrcpy_touch_event(
    action: u8,
    pointer_id: u64,
    x: i32,
    y: i32,
    screen_width: u16,
    screen_height: u16,
    pressure_u16: u16,
    action_button: u32,
    buttons: u32,
) -> [u8; 32] {
    let mut pkt = [0u8; 32];
    pkt[0] = SCRCPY_MSG_INJECT_TOUCH_EVENT;
    pkt[1] = action;
    pkt[2..10].copy_from_slice(&pointer_id.to_be_bytes());
    pkt[10..14].copy_from_slice(&x.to_be_bytes());
    pkt[14..18].copy_from_slice(&y.to_be_bytes());
    pkt[18..20].copy_from_slice(&screen_width.to_be_bytes());
    pkt[20..22].copy_from_slice(&screen_height.to_be_bytes());
    pkt[22..24].copy_from_slice(&pressure_u16.to_be_bytes());
    pkt[24..28].copy_from_slice(&action_button.to_be_bytes());
    pkt[28..32].copy_from_slice(&buttons.to_be_bytes());
    pkt
}

/// Scrcpy-over-ADB direct Android device driver (`Driver::AndroidDirect`, `T1-08`).
///
/// Pushes the headless `scrcpy-server` jar to `/data/local/tmp/ephemeris-scrcpy-server.jar`
/// via `adb push` (no root, no APK installation) and streams `INJECT_TOUCH_EVENT` packets
/// over a forwarded TCP control socket for continuous long-press polyline dragging.
pub struct AndroidDirectDriver {
    pub serial: String,
    pub adb_path: String,
    pub viewport: ViewportTransform,
    control_stream: tokio::sync::Mutex<Option<tokio::net::TcpStream>>,
}

impl AndroidDirectDriver {
    pub fn new(
        serial: impl Into<String>,
        adb_path: impl Into<String>,
        viewport: ViewportTransform,
    ) -> Self {
        Self {
            serial: serial.into(),
            adb_path: adb_path.into(),
            viewport,
            control_stream: tokio::sync::Mutex::new(None),
        }
    }

    /// Connects to an ADB device (USB, Wi-Fi, or emulator ADB endpoint), auto-resolving the
    /// bundled/system `adb` binary and calibrating the viewport from a live frame.
    pub async fn connect_auto(serial: impl Into<String>) -> Result<Self, HalError> {
        let serial = serial.into();
        let candidates = resolve_adb_candidates(None);
        let adb_path = candidates
            .into_iter()
            .find(|p| p.is_file() || p.as_os_str() == "adb")
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "adb".to_owned());

        let mut driver = Self::new(serial, adb_path, ViewportTransform::identity_1080p());
        if let Ok(frame) = driver.capture_rgba_frame_via_adb().await {
            if let Ok(cal) = ViewportCalibrator::calibrate_frame(&frame) {
                driver.viewport = cal.transform;
            }
        }
        Ok(driver)
    }

    async fn capture_rgba_frame_via_adb(&self) -> Result<crate::driver::RgbaFrame, HalError> {
        Self::adb_screencap_rgba(Some(&self.adb_path), &self.serial).await
    }

    /// Captures a raw PNG frame over `adb -s <serial> exec-out screencap -p` and decodes to RGBA8888.
    pub async fn adb_screencap_rgba(
        adb_override: Option<&str>,
        serial: &str,
    ) -> Result<crate::driver::RgbaFrame, HalError> {
        Self::adb_screencap_rgba_display(adb_override, serial, None).await
    }

    /// Like [`Self::adb_screencap_rgba`] but captures a specific physical SurfaceFlinger display
    /// (`screencap -d <physical_id>`), which multi-display emulators need to reach an app that
    /// lives on a virtual display instead of the launcher on display `0`.
    pub async fn adb_screencap_rgba_display(
        adb_override: Option<&str>,
        serial: &str,
        physical_display: Option<u64>,
    ) -> Result<crate::driver::RgbaFrame, HalError> {
        let display_arg = physical_display.map(|id| id.to_string());
        // Fast path: raw RGBA (no `-p`) skips the on-device software PNG compression, which costs
        // ~3.3 s per 1600x900 frame on MuMu 12 versus ~1.2 s raw. Only used with an explicit
        // display, because without `-d` multi-display builds prepend a text warning to stdout.
        if let Some(id) = display_arg.as_deref() {
            if let Some(frame) = Self::adb_screencap_raw_rgba(adb_override, serial, id).await {
                return Ok(frame);
            }
        }
        let mut last_err = None;
        for candidate in resolve_adb_candidates(adb_override) {
            let mut cmd = tokio::process::Command::new(&candidate);
            cmd.args(["-s", serial, "exec-out", "screencap"]);
            if let Some(id) = display_arg.as_deref() {
                cmd.args(["-d", id]);
            }
            cmd.arg("-p");
            #[cfg(windows)]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            match tokio::time::timeout(std::time::Duration::from_secs(12), cmd.output()).await {
                Ok(Ok(output)) if output.status.success() && !output.stdout.is_empty() => {
                    let ts_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    return crate::mock_replay::decode_png_bytes_to_rgba(
                        strip_to_png_signature(&output.stdout),
                        ts_ms,
                    );
                }
                Ok(Ok(output)) => {
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                    return Err(HalError::CaptureFailed(format!(
                        "adb screencap failed on {serial} ({}): {stderr}",
                        output.status
                    )));
                }
                Ok(Err(e)) => {
                    last_err = Some(format!("{}: {e}", candidate.display()));
                }
                Err(_) => {
                    return Err(HalError::CaptureFailed(format!(
                        "adb screencap timed out on {serial}"
                    )));
                }
            }
        }
        Err(HalError::DriverUnavailable(format!(
            "no working adb binary found for screencap ({})",
            last_err.unwrap_or_else(|| "none".into())
        )))
    }

    /// Captures `screencap -d <physical_id>` as raw RGBA8888 and parses its header. Returns `None`
    /// on any failure or unexpected layout so the caller can fall back to the PNG path.
    async fn adb_screencap_raw_rgba(
        adb_override: Option<&str>,
        serial: &str,
        physical_display: &str,
    ) -> Option<crate::driver::RgbaFrame> {
        for candidate in resolve_adb_candidates(adb_override) {
            let mut cmd = tokio::process::Command::new(&candidate);
            cmd.args([
                "-s",
                serial,
                "exec-out",
                "screencap",
                "-d",
                physical_display,
            ]);
            #[cfg(windows)]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            let Ok(Ok(output)) =
                tokio::time::timeout(std::time::Duration::from_secs(12), cmd.output()).await
            else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let ts_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            return parse_raw_screencap(&output.stdout, ts_ms);
        }
        None
    }

    /// Pushes a bundled `scrcpy-server` jar to `/data/local/tmp` on the Android device.
    pub async fn push_scrcpy_server(
        &self,
        local_server_jar: &std::path::Path,
    ) -> Result<(), HalError> {
        let status = tokio::process::Command::new(&self.adb_path)
            .args([
                "-s",
                &self.serial,
                "push",
                &local_server_jar.to_string_lossy(),
                "/data/local/tmp/ephemeris-scrcpy-server.jar",
            ])
            .status()
            .await
            .map_err(|e| HalError::DriverUnavailable(format!("adb push failed: {e}")))?;
        if !status.success() {
            return Err(HalError::DriverUnavailable(
                "adb push scrcpy-server returned non-zero status".into(),
            ));
        }
        Ok(())
    }

    /// Connects the Scrcpy TCP control socket (after `adb forward tcp:<port> localabstract:scrcpy`).
    pub async fn attach_control_port(&self, local_port: u16) -> Result<(), HalError> {
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", local_port)).await?;
        stream.set_nodelay(true)?;
        *self.control_stream.lock().await = Some(stream);
        Ok(())
    }

    async fn send_touch_packet(&self, action: u8, x: u32, y: u32) -> Result<(), HalError> {
        use tokio::io::AsyncWriteExt;
        let pkt = encode_scrcpy_touch_event(
            action,
            1,
            x as i32,
            y as i32,
            self.viewport.physical_width as u16,
            self.viewport.physical_height as u16,
            if action == AMOTION_EVENT_ACTION_UP {
                0
            } else {
                0xFFFF
            },
            1,
            if action == AMOTION_EVENT_ACTION_UP {
                0
            } else {
                1
            },
        );
        let mut guard = self.control_stream.lock().await;
        let stream = guard.as_mut().ok_or_else(|| {
            HalError::DriverUnavailable("scrcpy control socket is not attached".into())
        })?;
        stream.write_all(&pkt).await?;
        Ok(())
    }
}

#[async_trait]
impl crate::driver::DeviceDriver for AndroidDirectDriver {
    async fn capture_rgba_frame(&self) -> Result<crate::driver::RgbaFrame, HalError> {
        self.capture_rgba_frame_via_adb().await
    }

    async fn tap(
        &self,
        point: ephemeris_plugin_sdk::LogicalPoint,
        hold: std::time::Duration,
    ) -> Result<(), HalError> {
        let phys = self.viewport.logical_to_physical(point);
        if self.control_stream.lock().await.is_some() {
            self.send_touch_packet(AMOTION_EVENT_ACTION_DOWN, phys.x, phys.y)
                .await?;
            tokio::time::sleep(hold).await;
            return self
                .send_touch_packet(AMOTION_EVENT_ACTION_UP, phys.x, phys.y)
                .await;
        }
        let x_str = phys.x.to_string();
        let y_str = phys.y.to_string();
        run_adb_command(
            Some(&self.adb_path),
            &["-s", &self.serial, "shell", "input", "tap", &x_str, &y_str],
            std::time::Duration::from_secs(5),
        )
        .await?;
        Ok(())
    }

    async fn swipe(
        &self,
        start: ephemeris_plugin_sdk::LogicalPoint,
        end: ephemeris_plugin_sdk::LogicalPoint,
        options: crate::driver::SwipeOptions,
    ) -> Result<(), HalError> {
        let p0 = self.viewport.logical_to_physical(start);
        let p1 = self.viewport.logical_to_physical(end);
        if self.control_stream.lock().await.is_none() {
            let x0 = p0.x.to_string();
            let y0 = p0.y.to_string();
            let x1 = p1.x.to_string();
            let y1 = p1.y.to_string();
            let dur = options.duration_ms.max(50).to_string();
            run_adb_command(
                Some(&self.adb_path),
                &[
                    "-s",
                    &self.serial,
                    "shell",
                    "input",
                    "swipe",
                    &x0,
                    &y0,
                    &x1,
                    &y1,
                    &dur,
                ],
                std::time::Duration::from_secs(8),
            )
            .await?;
            return Ok(());
        }
        let steps = options.steps.max(2);
        let dt = std::time::Duration::from_millis((options.duration_ms / steps as u64).max(4));
        self.send_touch_packet(AMOTION_EVENT_ACTION_DOWN, p0.x, p0.y)
            .await?;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let x = (p0.x as f32 + (p1.x as f32 - p0.x as f32) * t).round() as u32;
            let y = (p0.y as f32 + (p1.y as f32 - p0.y as f32) * t).round() as u32;
            tokio::time::sleep(dt).await;
            self.send_touch_packet(AMOTION_EVENT_ACTION_MOVE, x, y)
                .await?;
        }
        if options.end_hold_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(options.end_hold_ms)).await;
        }
        self.send_touch_packet(AMOTION_EVENT_ACTION_UP, p1.x, p1.y)
            .await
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
        let first = self.viewport.logical_to_physical(waypoints[0]);
        self.send_touch_packet(AMOTION_EVENT_ACTION_DOWN, first.x, first.y)
            .await?;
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
                self.send_touch_packet(AMOTION_EVENT_ACTION_MOVE, x, y)
                    .await?;
            }
        }
        if options.end_hold_ms > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(options.end_hold_ms)).await;
        }
        let last = self
            .viewport
            .logical_to_physical(*waypoints.last().expect("len >= 2"));
        self.send_touch_packet(AMOTION_EVENT_ACTION_UP, last.x, last.y)
            .await
    }

    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            device_uri: format!("adb://{}", self.serial),
            driver: DriverKind::AndroidDirect,
            display_name: format!("Android ({})", self.serial),
            physical_size: PhysicalSize::new(
                self.viewport.physical_width,
                self.viewport.physical_height,
            ),
            viewport: self.viewport,
            is_running: true,
            capabilities: DriverCapabilities {
                supports_background_capture: true,
                supports_minimized_capture: true,
                supports_polyline_drag: true,
                estimated_capture_latency_ms: 20,
            },
        }
    }
}

/// Queries a running ADB server directly over TCP (`127.0.0.1:<port>`) using the standard
/// ADB host wire protocol (`host:devices-l`).
///
/// This works without `adb.exe` on `PATH` and without restarting an ADB server managed by
/// another tool (such as BBChannel, scrcpy, MuMu, LDPlayer, or Android Studio).
pub async fn query_adb_server_devices_long_at(
    addr: std::net::SocketAddr,
) -> Result<Vec<AdbDeviceEntry>, HalError> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let io_future = async {
        let mut stream = tokio::net::TcpStream::connect(addr).await?;
        let cmd = "host:devices-l";
        let req = format!("{:04x}{cmd}", cmd.len());
        stream.write_all(req.as_bytes()).await?;

        let mut status = [0u8; 4];
        stream.read_exact(&mut status).await?;
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).await?;
        let len_str = std::str::from_utf8(&len_buf).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid adb response length: {e}"),
            )
        })?;
        let payload_len = usize::from_str_radix(len_str, 16).map_err(|e| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid adb hex length '{len_str}': {e}"),
            )
        })?;
        if payload_len > 1024 * 1024 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "adb response payload exceeds 1 MiB limit",
            ));
        }
        let mut payload = vec![0u8; payload_len];
        stream.read_exact(&mut payload).await?;
        let text = String::from_utf8_lossy(&payload).into_owned();

        if &status == b"OKAY" {
            Ok(parse_adb_devices_long(&text))
        } else {
            Err(std::io::Error::other(format!(
                "adb server returned {:?}: {}",
                String::from_utf8_lossy(&status),
                text
            )))
        }
    };

    tokio::time::timeout(std::time::Duration::from_millis(1200), io_future)
        .await
        .map_err(|_| HalError::DriverUnavailable(format!("adb server {addr} timed out")))?
        .map_err(|e| HalError::DriverUnavailable(format!("adb server {addr} unavailable: {e}")))
}

fn adb_server_port() -> u16 {
    std::env::var("ANDROID_ADB_SERVER_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .unwrap_or(5037)
}

/// Resolves candidate `adb` executable paths in priority order.
pub fn resolve_adb_candidates(explicit: Option<&str>) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;

    let mut out: Vec<PathBuf> = Vec::new();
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

    for env_key in ["EPHEMERIS_ADB_PATH", "ADB_PATH"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                push_unique(PathBuf::from(trimmed));
            }
        }
    }

    let exe_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    if let Ok(curr_exe) = std::env::current_exe() {
        if let Some(dir) = curr_exe.parent() {
            for candidate in [
                dir.join(exe_name),
                dir.join("platform-tools").join(exe_name),
            ] {
                if candidate.is_file() {
                    push_unique(candidate);
                }
            }
        }
    }

    // Standard PATH lookup
    push_unique(PathBuf::from("adb"));

    for env_key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(sdk) = std::env::var(env_key) {
            let candidate = PathBuf::from(sdk).join("platform-tools").join(exe_name);
            if candidate.is_file() {
                push_unique(candidate);
            }
        }
    }

    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let candidate = PathBuf::from(local_app_data)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join("adb.exe");
            if candidate.is_file() {
                push_unique(candidate);
            }
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let scoop = PathBuf::from(profile)
                .join("scoop")
                .join("shims")
                .join("adb.exe");
            if scoop.is_file() {
                push_unique(scoop);
            }
        }
        for common in [
            r"C:\platform-tools\adb.exe",
            r"C:\ProgramData\chocolatey\bin\adb.exe",
            r"C:\Program Files\Netease\MuMuPlayer-12.0\shell\adb.exe",
            r"D:\Program Files\Netease\MuMuPlayer-12.0\shell\adb.exe",
            r"C:\Program Files\Netease\MuMu Player 12\shell\adb.exe",
            r"D:\Program Files\Netease\MuMu Player 12\shell\adb.exe",
            r"C:\Program Files\Netease\MuMuPlayerGlobal-12.0\shell\adb.exe",
            r"C:\LDPlayer\LDPlayer9\adb.exe",
            r"D:\LDPlayer\LDPlayer9\adb.exe",
        ] {
            let candidate = PathBuf::from(common);
            if candidate.is_file() {
                push_unique(candidate);
            }
        }
    }

    out
}

pub async fn run_adb_command(
    explicit_adb: Option<&str>,
    args: &[&str],
    timeout: std::time::Duration,
) -> Result<String, HalError> {
    let mut last_err = None;
    for candidate in resolve_adb_candidates(explicit_adb) {
        let mut cmd = tokio::process::Command::new(&candidate);
        cmd.args(args);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        match tokio::time::timeout(timeout, cmd.output()).await {
            Ok(Ok(output)) if output.status.success() => {
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                return Ok(if stdout.is_empty() { stderr } else { stdout });
            }
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                let detail = if !stderr.is_empty() { stderr } else { stdout };
                return Err(HalError::DriverUnavailable(format!(
                    "adb {} failed ({}): {}",
                    args.join(" "),
                    output.status,
                    detail
                )));
            }
            Ok(Err(e)) => {
                last_err = Some(format!("{}: {e}", candidate.display()));
            }
            Err(_) => {
                return Err(HalError::DriverUnavailable(format!(
                    "adb {} timed out after {}s",
                    args.join(" "),
                    timeout.as_secs()
                )));
            }
        }
    }

    Err(HalError::DriverUnavailable(format!(
        "no working adb binary found (last error: {})",
        last_err.unwrap_or_else(|| "none".into())
    )))
}

/// Pairs an Android 11+ device over Wi-Fi using its pairing `ip:port` and 6-digit pairing code.
pub async fn adb_pair_wireless(
    explicit_adb: Option<&str>,
    address: &str,
    pairing_code: &str,
) -> Result<String, HalError> {
    let addr = address.trim();
    let code = pairing_code.trim();
    if addr.is_empty() || code.is_empty() {
        return Err(HalError::InputFailed(
            "wireless pairing requires both address (ip:port) and 6-digit pairing code".into(),
        ));
    }
    let out = run_adb_command(
        explicit_adb,
        &["pair", addr, code],
        std::time::Duration::from_secs(15),
    )
    .await?;
    if out.to_ascii_lowercase().contains("failed") {
        return Err(HalError::DriverUnavailable(out));
    }
    Ok(out)
}

/// Connects to an Android device over Wi-Fi (`ip:port`).
pub async fn adb_connect_wireless(
    explicit_adb: Option<&str>,
    address: &str,
) -> Result<String, HalError> {
    let addr = address.trim();
    if addr.is_empty() {
        return Err(HalError::InputFailed(
            "wireless connect requires target address (ip:port)".into(),
        ));
    }
    let out = run_adb_command(
        explicit_adb,
        &["connect", addr],
        std::time::Duration::from_secs(10),
    )
    .await?;
    let lower = out.to_ascii_lowercase();
    if lower.contains("failed")
        || lower.contains("cannot connect")
        || lower.contains("unable to connect")
    {
        return Err(HalError::DriverUnavailable(out));
    }
    Ok(out)
}

/// Disconnects one wireless ADB device (`ip:port`) or all wireless ADB devices when `address` is `None`.
pub async fn adb_disconnect_wireless(
    explicit_adb: Option<&str>,
    address: Option<&str>,
) -> Result<String, HalError> {
    match address.map(str::trim).filter(|s| !s.is_empty()) {
        Some(addr) => {
            run_adb_command(
                explicit_adb,
                &["disconnect", addr],
                std::time::Duration::from_secs(10),
            )
            .await
        }
        None => {
            run_adb_command(
                explicit_adb,
                &["disconnect"],
                std::time::Duration::from_secs(10),
            )
            .await
        }
    }
}

/// Lists LAN Android wireless debugging endpoints discovered by `adb mdns services`.
pub async fn adb_list_mdns_services(
    explicit_adb: Option<&str>,
) -> Result<Vec<AdbMdnsService>, HalError> {
    let out = run_adb_command(
        explicit_adb,
        &["mdns", "services"],
        std::time::Duration::from_secs(5),
    )
    .await?;
    Ok(parse_adb_mdns_services(&out))
}

/// Checks whether the active ADB server has mDNS wireless discovery enabled (`adb mdns check`).
pub async fn adb_mdns_check(explicit_adb: Option<&str>) -> Result<String, HalError> {
    run_adb_command(
        explicit_adb,
        &["mdns", "check"],
        std::time::Duration::from_secs(5),
    )
    .await
}

/// Probes `127.0.0.1:5037` to check whether an ADB background server is currently running.
pub async fn adb_server_is_running() -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(180),
        tokio::net::TcpStream::connect("127.0.0.1:5037"),
    )
    .await
    .is_ok_and(|res| res.is_ok())
}

/// Returns the preferred resolved `adb` executable path (bundled `platform-tools/adb.exe` first).
pub fn adb_resolved_binary_path(explicit_adb: Option<&str>) -> Option<String> {
    resolve_adb_candidates(explicit_adb)
        .into_iter()
        .find(|p| p.is_file() || p.as_os_str() == "adb" || p.as_os_str() == "adb.exe")
        .map(|p| p.to_string_lossy().into_owned())
}

/// Starts the background ADB server (`adb start-server`).
pub async fn adb_start_server(explicit_adb: Option<&str>) -> Result<String, HalError> {
    let out = run_adb_command(
        explicit_adb,
        &["start-server"],
        std::time::Duration::from_secs(12),
    )
    .await?;
    Ok(if out.is_empty() {
        "ADB server started".to_owned()
    } else {
        out
    })
}

/// Stops the background ADB server (`adb kill-server`).
pub async fn adb_kill_server(explicit_adb: Option<&str>) -> Result<String, HalError> {
    let out = run_adb_command(
        explicit_adb,
        &["kill-server"],
        std::time::Duration::from_secs(10),
    )
    .await?;
    Ok(if out.is_empty() {
        "ADB server stopped".to_owned()
    } else {
        out
    })
}

/// Switches a USB-connected Android phone into Wi-Fi TCP/IP ADB mode (`adb tcpip <port>`),
/// automatically ignoring local emulators when `serial` is omitted, queries the phone's LAN Wi-Fi IP,
/// and attempts to auto-connect over Wi-Fi so the user can unplug USB immediately.
pub async fn adb_enable_tcpip(
    explicit_adb: Option<&str>,
    serial: Option<&str>,
    port: u16,
) -> Result<AdbTcpipResult, HalError> {
    let port_str = port.to_string();
    let explicit_serial = serial
        .map(str::trim)
        .map(|s| s.strip_prefix("adb://").unwrap_or(s))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let target_serial = match explicit_serial {
        Some(s) => s,
        None => {
            let devices_out = run_adb_command(
                explicit_adb,
                &["devices", "-l"],
                std::time::Duration::from_secs(10),
            )
            .await?;
            let entries = parse_adb_devices_long(&devices_out);
            select_physical_usb_serial(&entries)?
        }
    };

    let route_out = run_adb_command(
        explicit_adb,
        &["-s", &target_serial, "shell", "ip", "route"],
        std::time::Duration::from_secs(5),
    )
    .await
    .ok();
    let detected_ip = route_out.as_deref().and_then(parse_android_wifi_ip);

    let tcpip_msg = run_adb_command(
        explicit_adb,
        &["-s", &target_serial, "tcpip", &port_str],
        std::time::Duration::from_secs(10),
    )
    .await?;

    let suggested_address = detected_ip.as_ref().map(|ip| format!("{ip}:{port}"));
    let mut message = format!("[{target_serial}] {tcpip_msg}");

    if let Some(ref addr) = suggested_address {
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        match adb_connect_wireless(explicit_adb, addr).await {
            Ok(conn_msg) => {
                message.push_str(&format!("\n{conn_msg}（现在可以直接拔掉 USB 线）"));
            }
            Err(err) => {
                message.push_str(&format!(
                    "\n自动连接 {addr} 未成功（{err}），请拔线后执行: ephemeris-cli adb connect {addr}"
                ));
            }
        }
    }

    Ok(AdbTcpipResult {
        serial: Some(target_serial),
        port,
        detected_ip,
        suggested_address,
        message,
    })
}

fn map_adb_entries_to_devices(entries: Vec<AdbDeviceEntry>) -> Vec<DeviceInfo> {
    entries
        .into_iter()
        .map(|d| {
            let (viewport, _) = ViewportCalibrator::from_resolution(PhysicalSize::new(2400, 1080))
                .unwrap_or((
                    ViewportTransform::identity_1080p(),
                    ViewportLayout::Native16By9,
                ));
            let is_ready = d.state == "device";
            let transport_tag = if is_emulator_adb_serial(&d.serial) {
                "Emulator-ADB"
            } else if is_wireless_adb_serial(&d.serial) {
                "Wi-Fi"
            } else {
                "USB"
            };
            let base_name = match d.model {
                Some(m) => format!("Android {m} [{transport_tag}] ({})", d.serial),
                None => format!("Android [{transport_tag}] ({})", d.serial),
            };
            let display_name = if is_ready {
                base_name
            } else if d.state == "unauthorized" {
                format!("{base_name} [unauthorized - 请在手机上点击允许 USB 调试]")
            } else {
                format!("{base_name} [{}]", d.state)
            };
            DeviceInfo {
                device_uri: format!("adb://{}", d.serial),
                driver: DriverKind::AndroidDirect,
                display_name,
                physical_size: PhysicalSize::new(viewport.physical_width, viewport.physical_height),
                viewport,
                is_running: is_ready,
                capabilities: DriverCapabilities {
                    supports_background_capture: true,
                    supports_minimized_capture: true,
                    supports_polyline_drag: true,
                    estimated_capture_latency_ms: 20,
                },
            }
        })
        .collect()
}

/// Enumerator discovering connected USB / wireless Android devices via ADB server TCP (`127.0.0.1:5037`)
/// with fallback to `adb devices -l` and automatic mDNS connection for paired Android 11+ Wi-Fi devices.
#[derive(Debug, Default)]
pub struct AndroidDirectEnumerator {
    pub adb_path: Option<String>,
}

impl AndroidDirectEnumerator {
    async fn query_connected_entries(&self) -> Result<Vec<AdbDeviceEntry>, HalError> {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], adb_server_port()));
        if let Ok(entries) = query_adb_server_devices_long_at(addr).await {
            if !entries.is_empty() {
                return Ok(entries);
            }
        }

        let out = run_adb_command(
            self.adb_path.as_deref(),
            &["devices", "-l"],
            std::time::Duration::from_secs(15),
        )
        .await?;
        Ok(parse_adb_devices_long(&out))
    }

    async fn auto_connect_mdns_wireless(&self, existing: &[AdbDeviceEntry]) -> bool {
        let Ok(services) = adb_list_mdns_services(self.adb_path.as_deref()).await else {
            return false;
        };
        let mut connected_any = false;
        for svc in services {
            if svc.is_pairing
                || !svc.service_type.contains("adb-tls-connect")
                || svc.address.starts_with("10.0.2.15:")
            {
                continue;
            }
            let already_present = existing.iter().any(|d| {
                d.serial == svc.address
                    || d.serial.starts_with(&svc.instance_name)
                    || d.serial.contains(&svc.instance_name)
            });
            if already_present {
                continue;
            }
            if run_adb_command(
                self.adb_path.as_deref(),
                &["connect", &svc.address],
                std::time::Duration::from_secs(2),
            )
            .await
            .is_ok()
            {
                connected_any = true;
            }
        }
        connected_any
    }
}

#[async_trait]
impl DeviceEnumerator for AndroidDirectEnumerator {
    async fn discover(&self) -> Result<Vec<DeviceInfo>, HalError> {
        let mut entries = self.query_connected_entries().await?;

        if self.auto_connect_mdns_wireless(&entries).await {
            if let Ok(refreshed) = self.query_connected_entries().await {
                entries = refreshed;
            }
        }

        Ok(map_adb_entries_to_devices(entries))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_screencap(header: usize, w: u32, h: u32, format: u32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&w.to_le_bytes());
        v.extend_from_slice(&h.to_le_bytes());
        v.extend_from_slice(&format.to_le_bytes());
        v.resize(header, 0);
        v.extend((0..(w * h * 4)).map(|i| (i % 251) as u8));
        v
    }

    #[test]
    fn parses_raw_screencap_with_either_header_size() {
        for header in [16usize, 12] {
            let frame = parse_raw_screencap(&raw_screencap(header, 4, 2, 1), 7).expect("frame");
            assert_eq!((frame.width, frame.height), (4, 2));
            assert_eq!(frame.data.len(), 4 * 2 * 4);
            assert_eq!(frame.data[0], 0);
            assert_eq!(frame.data[1], 1);
        }
    }

    #[test]
    fn rejects_raw_screencap_with_wrong_format_or_length() {
        // Unsupported pixel format.
        assert!(parse_raw_screencap(&raw_screencap(16, 4, 2, 4), 0).is_none());
        // Truncated payload.
        let mut cut = raw_screencap(16, 4, 2, 1);
        cut.pop();
        assert!(parse_raw_screencap(&cut, 0).is_none());
        // Text warning in front (multi-display without `-d`) must not be parsed as pixels.
        let mut noisy = b"[Warning] Multiple displays were found".to_vec();
        noisy.extend_from_slice(&raw_screencap(16, 4, 2, 1));
        assert!(parse_raw_screencap(&noisy, 0).is_none());
        assert!(parse_raw_screencap(&[], 0).is_none());
    }

    #[test]
    fn strips_multi_display_warning_before_png_signature() {
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
        let mut noisy =
            b"[Warning] Multiple displays were found, but no display id was specified!\n".to_vec();
        noisy.extend_from_slice(&png);
        assert_eq!(strip_to_png_signature(&noisy), &png[..]);
        // Clean PNG output and non-PNG output are returned untouched.
        assert_eq!(strip_to_png_signature(&png), &png[..]);
        assert_eq!(strip_to_png_signature(b"no png here"), b"no png here");
        assert!(strip_to_png_signature(b"").is_empty());
    }

    #[test]
    fn parses_adb_devices_long_output() {
        let sample = "\
List of devices attached
R5CR1234567            device usb:1-2 product:q2q model:SM_F9260 device:q2q transport_id:1
192.168.1.42:5555      device product:aurora model:Xiaomi_14_Ultra transport_id:2
OFFLINE001             offline transport_id:3
";
        let list = parse_adb_devices_long(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].serial, "R5CR1234567");
        assert_eq!(list[0].model.as_deref(), Some("SM_F9260"));
        assert_eq!(list[1].serial, "192.168.1.42:5555");
        assert_eq!(list[2].state, "offline");
    }

    #[test]
    fn encodes_scrcpy_touch_event_packet() {
        let pkt = encode_scrcpy_touch_event(
            AMOTION_EVENT_ACTION_DOWN,
            1,
            1200,
            540,
            2400,
            1080,
            0xFFFF,
            1,
            1,
        );
        assert_eq!(pkt.len(), 32);
        assert_eq!(pkt[0], SCRCPY_MSG_INJECT_TOUCH_EVENT);
        assert_eq!(pkt[1], AMOTION_EVENT_ACTION_DOWN);
        assert_eq!(i32::from_be_bytes(pkt[10..14].try_into().unwrap()), 1200);
        assert_eq!(i32::from_be_bytes(pkt[14..18].try_into().unwrap()), 540);
        assert_eq!(u16::from_be_bytes(pkt[18..20].try_into().unwrap()), 2400);
        assert_eq!(u16::from_be_bytes(pkt[20..22].try_into().unwrap()), 1080);
    }

    #[tokio::test]
    async fn queries_mock_adb_server_over_tcp() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut req = [0u8; 18];
            socket.read_exact(&mut req).await.unwrap();
            assert_eq!(&req, b"000ehost:devices-l");

            let body = "R5CR1234567 device product:q2q model:SM_F9260 transport_id:1\nUNAUTH999 unauthorized transport_id:2\n";
            let resp = format!("OKAY{:04x}{body}", body.len());
            socket.write_all(resp.as_bytes()).await.unwrap();
        });

        let entries = query_adb_server_devices_long_at(addr).await.unwrap();
        server.await.unwrap();

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].serial, "R5CR1234567");
        assert_eq!(entries[0].state, "device");
        assert_eq!(entries[0].model.as_deref(), Some("SM_F9260"));

        let mapped = map_adb_entries_to_devices(entries);
        assert!(mapped[0].is_running);
        assert!(mapped[0].display_name.contains("[USB]"));
        assert!(!mapped[1].is_running);
        assert!(mapped[1].display_name.contains("unauthorized"));
    }

    #[test]
    fn parses_adb_mdns_services_and_wifi_ip() {
        let mdns_sample = "\
List of discovered mdns services
adb-d17e9989-AbCdEf\t_adb-tls-connect._tcp.\t192.168.1.42:41235
studio-12345678\t_adb-tls-pairing._tcp\t192.168.1.42:37891
";
        let services = parse_adb_mdns_services(mdns_sample);
        assert_eq!(services.len(), 2);
        assert_eq!(services[0].service_type, "_adb-tls-connect._tcp");
        assert_eq!(services[0].address, "192.168.1.42:41235");
        assert!(!services[0].is_pairing);
        assert!(services[1].is_pairing);

        let route_sample = "\
10.0.0.0/8 dev rmnet_data0 proto kernel scope link src 10.12.34.56
192.168.31.0/24 dev wlan0 proto kernel scope link src 192.168.31.88
";
        assert_eq!(
            parse_android_wifi_ip(route_sample).as_deref(),
            Some("192.168.31.88")
        );
        assert!(is_wireless_adb_serial("192.168.31.88:5555"));
        assert!(is_wireless_adb_serial(
            "adb-d17e9989-AbCdEf._adb-tls-connect._tcp"
        ));
        assert!(!is_wireless_adb_serial("d17e9989"));

        assert_eq!(
            parse_android_wifi_ip("10.0.2.0/24 dev eth0 proto kernel scope link src 10.0.2.15\n"),
            None
        );

        let entries = vec![
            AdbDeviceEntry {
                serial: "emulator-5554".into(),
                state: "device".into(),
                model: None,
            },
            AdbDeviceEntry {
                serial: "192.168.31.88:5555".into(),
                state: "device".into(),
                model: None,
            },
            AdbDeviceEntry {
                serial: "d17e9989".into(),
                state: "device".into(),
                model: Some("PJA110".into()),
            },
        ];
        assert_eq!(select_physical_usb_serial(&entries).unwrap(), "d17e9989");
    }
}
