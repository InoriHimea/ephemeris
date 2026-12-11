//! Core HAL traits (`DeviceDriver`, `DeviceEnumerator`) and shared frame/input types.

use async_trait::async_trait;
use ephemeris_plugin_sdk::{LogicalPoint, PhysicalSize, ViewportTransform};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

/// Errors emitted by HAL device drivers and enumerators.
#[derive(Debug, Error)]
pub enum HalError {
    #[error("device not found: {0}")]
    DeviceNotFound(String),
    #[error("driver unavailable on this platform or environment: {0}")]
    DriverUnavailable(String),
    #[error("frame capture failed: {0}")]
    CaptureFailed(String),
    #[error("input injection failed: {0}")]
    InputFailed(String),
    #[error("viewport calibration failed: {0}")]
    CalibrationFailed(String),
    #[error("replay frame sequence exhausted")]
    ReplayExhausted,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
}

/// Supported HAL driver channels (`ledger-schema.md` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverKind {
    Mumu12,
    Ldplayer9,
    AndroidDirect,
    MockReplay,
}

impl DriverKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mumu12 => "mumu12",
            Self::Ldplayer9 => "ldplayer9",
            Self::AndroidDirect => "android_direct",
            Self::MockReplay => "mock_replay",
        }
    }
}

/// Capabilities reported by a device driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriverCapabilities {
    pub supports_background_capture: bool,
    pub supports_minimized_capture: bool,
    pub supports_polyline_drag: bool,
    pub estimated_capture_latency_ms: u32,
}

/// Static + runtime device descriptor returned by `DeviceDriver::device_info` and `DeviceEnumerator`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Canonical URI identifying the instance, e.g. `"mumu12://0"`, `"ldplayer9://1"`,
    /// `"adb://R5CR1234"`, or `"mock:///path/to/fixture"`.
    pub device_uri: String,
    pub driver: DriverKind,
    pub display_name: String,
    pub physical_size: PhysicalSize,
    pub viewport: ViewportTransform,
    pub is_running: bool,
    pub capabilities: DriverCapabilities,
}

/// Raw RGBA8888 frame captured from a device driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8888 bytes (`len == width * height * 4`).
    pub data: Vec<u8>,
    /// Monotonic capture timestamp in milliseconds.
    pub timestamp_ms: u64,
}

impl RgbaFrame {
    pub fn new(
        width: u32,
        height: u32,
        data: Vec<u8>,
        timestamp_ms: u64,
    ) -> Result<Self, HalError> {
        let expected = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| HalError::CaptureFailed("frame dimensions overflow".into()))?;
        if data.len() != expected {
            return Err(HalError::CaptureFailed(format!(
                "invalid RGBA buffer length: expected {expected} for {width}x{height}, got {}",
                data.len()
            )));
        }
        Ok(Self {
            width,
            height,
            data,
            timestamp_ms,
        })
    }

    pub fn solid(width: u32, height: u32, rgba: [u8; 4], timestamp_ms: u64) -> Self {
        let pixel_count = (width as usize) * (height as usize);
        let mut data = Vec::with_capacity(pixel_count * 4);
        for _ in 0..pixel_count {
            data.extend_from_slice(&rgba);
        }
        Self {
            width,
            height,
            data,
            timestamp_ms,
        }
    }

    pub fn stride(&self) -> u32 {
        self.width * 4
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        Some([
            self.data[idx],
            self.data[idx + 1],
            self.data[idx + 2],
            self.data[idx + 3],
        ])
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x < self.width && y < self.height {
            let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
            self.data[idx..idx + 4].copy_from_slice(&rgba);
        }
    }
}

/// Parameters controlling swipe inertia elimination (`vision-fgo-cn.md` §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwipeOptions {
    pub duration_ms: u64,
    /// Dwell time at the end point before finger-up to cancel Android fling inertia (default 150ms).
    pub end_hold_ms: u64,
    pub steps: u32,
}

impl Default for SwipeOptions {
    fn default() -> Self {
        Self {
            duration_ms: 420,
            end_hold_ms: 150,
            steps: 24,
        }
    }
}

/// Parameters for long-press multi-select followed by continuous polyline dragging.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolylineDragOptions {
    /// Initial hold duration at `waypoints[0]` to enter FGO multi-select mode (default 450ms).
    pub initial_hold_ms: u64,
    /// Duration per segment between consecutive waypoints.
    pub segment_duration_ms: u64,
    /// Terminal dwell duration before pointer-up to prevent scroll drift.
    pub end_hold_ms: u64,
}

impl Default for PolylineDragOptions {
    fn default() -> Self {
        Self {
            initial_hold_ms: 450,
            segment_duration_ms: 120,
            end_hold_ms: 150,
        }
    }
}

/// Unified asynchronous device driver abstraction (`T1-03`).
///
/// All input coordinates are provided in canonical `1920x1080` logical coordinates;
/// each driver maps them through its calibrated `ViewportTransform` to physical pixels.
#[async_trait]
pub trait DeviceDriver: Send + Sync {
    /// Captures the latest RGBA8888 frame from the device.
    async fn capture_rgba_frame(&self) -> Result<RgbaFrame, HalError>;

    /// Sends a single tap at a canonical `1920x1080` logical point.
    async fn tap(&self, point: LogicalPoint, hold: Duration) -> Result<(), HalError>;

    /// Performs a smooth swipe from `start` to `end` with optional end-hold inertia cancellation.
    async fn swipe(
        &self,
        start: LogicalPoint,
        end: LogicalPoint,
        options: SwipeOptions,
    ) -> Result<(), HalError>;

    /// Performs a continuous long-press + polyline drag across ordered logical waypoints
    /// without lifting the pointer in between (used for fast batch selection after geometric safety checks).
    async fn long_press_drag_polyline(
        &self,
        waypoints: &[LogicalPoint],
        options: PolylineDragOptions,
    ) -> Result<(), HalError>;

    /// Returns static and calibrated viewport information for this device instance.
    fn device_info(&self) -> DeviceInfo;
}

/// Multi-instance device discovery interface (`T1-03`).
#[async_trait]
pub trait DeviceEnumerator: Send + Sync {
    /// Discovers all currently visible instances for this driver channel.
    async fn discover(&self) -> Result<Vec<DeviceInfo>, HalError>;
}

/// Composite enumerator aggregating multiple HAL channels concurrently.
#[derive(Default)]
pub struct CompositeEnumerator {
    enumerators: Vec<Box<dyn DeviceEnumerator>>,
}

impl CompositeEnumerator {
    pub fn new() -> Self {
        Self {
            enumerators: Vec::new(),
        }
    }

    pub fn register<E: DeviceEnumerator + 'static>(&mut self, enumerator: E) {
        self.enumerators.push(Box::new(enumerator));
    }

    /// Discovers devices across all registered enumerators, collecting available instances
    /// without failing the entire scan if one emulator is not installed on the host.
    pub async fn discover_all(&self) -> Vec<DeviceInfo> {
        let mut results = Vec::new();
        for enumerator in &self.enumerators {
            match enumerator.discover().await {
                Ok(mut list) => results.append(&mut list),
                Err(err) => {
                    tracing::debug!(error = %err, "HAL enumerator skipped unavailable channel");
                }
            }
        }
        results
    }
}
