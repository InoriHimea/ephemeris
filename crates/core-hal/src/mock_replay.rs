//! Deterministic offline frame replay driver (`Driver::MockReplay`, `T1-05`).
//!
//! Replays PNG or raw RGBA frame sequences from disk or memory, records every injected
//! touch/swipe/polyline-drag action in both logical and calibrated physical coordinates,
//! and supports deterministic contract assertions for Linux CI regression suites.

use crate::driver::{
    DeviceDriver, DeviceEnumerator, DeviceInfo, DriverCapabilities, DriverKind, HalError,
    PolylineDragOptions, RgbaFrame, SwipeOptions,
};
use crate::viewport::ViewportCalibrator;
use async_trait::async_trait;
use ephemeris_plugin_sdk::{LogicalPoint, PhysicalPoint, PhysicalSize, ViewportTransform};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Recorded input action captured by `MockReplayDriver` for contract assertions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecordedInput {
    Tap {
        logical: LogicalPoint,
        physical: PhysicalPoint,
        hold_ms: u64,
        frame_index: usize,
    },
    Swipe {
        start_logical: LogicalPoint,
        end_logical: LogicalPoint,
        start_physical: PhysicalPoint,
        end_physical: PhysicalPoint,
        options: SwipeOptions,
        frame_index: usize,
    },
    LongPressDragPolyline {
        waypoints_logical: Vec<LogicalPoint>,
        waypoints_physical: Vec<PhysicalPoint>,
        options: PolylineDragOptions,
        frame_index: usize,
    },
}

/// Optional fixture metadata parsed from `scenario.toml` (`vision-fgo-cn.md` §5.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayScenarioConfig {
    pub name: String,
    #[serde(default)]
    pub loop_frames: bool,
    #[serde(default)]
    pub advance_on_capture: bool,
}

impl Default for ReplayScenarioConfig {
    fn default() -> Self {
        Self {
            name: "unnamed-replay".into(),
            loop_frames: false,
            advance_on_capture: true,
        }
    }
}

#[derive(Debug)]
struct ReplayState {
    cursor: usize,
    recorded_inputs: Vec<RecordedInput>,
}

/// Offline replay implementation of `DeviceDriver` for deterministic CI regression testing.
#[derive(Debug, Clone)]
pub struct MockReplayDriver {
    device_uri: String,
    display_name: String,
    frames: Arc<Vec<RgbaFrame>>,
    viewport: ViewportTransform,
    loop_frames: bool,
    advance_on_capture: bool,
    /// Test helper: advance the cursor on every `tap` instead of on every capture.
    advance_on_tap: bool,
    state: Arc<Mutex<ReplayState>>,
}

impl MockReplayDriver {
    /// Constructs a replay driver from in-memory RGBA frames (auto-calibrating viewport from frame 0).
    pub fn from_frames(
        device_uri: impl Into<String>,
        display_name: impl Into<String>,
        frames: Vec<RgbaFrame>,
        loop_frames: bool,
    ) -> Result<Self, HalError> {
        if frames.is_empty() {
            return Err(HalError::InvalidConfig(
                "MockReplayDriver requires at least one frame".into(),
            ));
        }
        let calibration = ViewportCalibrator::calibrate_frame(&frames[0])?;
        Ok(Self {
            device_uri: device_uri.into(),
            display_name: display_name.into(),
            frames: Arc::new(frames),
            viewport: calibration.transform,
            loop_frames,
            advance_on_capture: true,
            advance_on_tap: false,
            state: Arc::new(Mutex::new(ReplayState {
                cursor: 0,
                recorded_inputs: Vec::new(),
            })),
        })
    }

    /// Makes the replayed screen react to input: captures no longer advance the cursor, and every
    /// `tap` moves it to the next recorded frame (wrapping around). Lets tests model "a tap changes
    /// the page" without having to count how many captures a consumer performs.
    pub fn with_advance_on_tap(mut self) -> Self {
        self.advance_on_capture = false;
        self.advance_on_tap = true;
        self
    }

    /// Loads a replay fixture directory containing `frames/*.png` (or `*.png` directly in `dir`)
    /// and an optional `scenario.toml`.
    pub fn from_directory(dir: impl AsRef<Path>) -> Result<Self, HalError> {
        let dir = dir.as_ref();
        let scenario_path = dir.join("scenario.toml");
        let scenario: ReplayScenarioConfig = if scenario_path.is_file() {
            let text = fs::read_to_string(&scenario_path)?;
            toml::from_str(&text)
                .map_err(|e| HalError::InvalidConfig(format!("invalid scenario.toml: {e}")))?
        } else {
            ReplayScenarioConfig {
                name: dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("mock-replay")
                    .to_owned(),
                ..Default::default()
            }
        };

        let frames_dir = if dir.join("frames").is_dir() {
            dir.join("frames")
        } else {
            dir.to_path_buf()
        };

        let mut entries: Vec<PathBuf> = fs::read_dir(&frames_dir)?
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| {
                p.extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
            })
            .collect();
        entries.sort();

        if entries.is_empty() {
            return Err(HalError::InvalidConfig(format!(
                "no PNG frames found in {}",
                frames_dir.display()
            )));
        }

        let mut frames = Vec::with_capacity(entries.len());
        for (idx, path) in entries.iter().enumerate() {
            frames.push(decode_png_to_rgba(path, (idx as u64 + 1) * 33)?);
        }

        let mut driver = Self::from_frames(
            format!("mock://{}", dir.display()),
            format!("MockReplay ({})", scenario.name),
            frames,
            scenario.loop_frames,
        )?;
        driver.advance_on_capture = scenario.advance_on_capture;
        Ok(driver)
    }

    /// Returns a snapshot of all recorded inputs injected into this driver.
    pub fn recorded_inputs(&self) -> Vec<RecordedInput> {
        self.state
            .lock()
            .expect("poisoned replay mutex")
            .recorded_inputs
            .clone()
    }

    /// Clears recorded inputs and resets the replay frame cursor to 0.
    pub fn reset(&self) {
        let mut guard = self.state.lock().expect("poisoned replay mutex");
        guard.cursor = 0;
        guard.recorded_inputs.clear();
    }

    /// Manually sets the active replay frame cursor.
    pub fn seek(&self, index: usize) -> Result<(), HalError> {
        if index >= self.frames.len() {
            return Err(HalError::ReplayExhausted);
        }
        self.state.lock().expect("poisoned replay mutex").cursor = index;
        Ok(())
    }

    /// Total frames loaded into this replay driver.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Deterministic contract helper: checks whether any recorded tap landed inside a forbidden logical region.
    pub fn has_tap_in_rect(&self, rect: ephemeris_plugin_sdk::LogicalRect) -> bool {
        self.recorded_inputs().into_iter().any(|input| match input {
            RecordedInput::Tap { logical, .. } => rect.contains(logical),
            _ => false,
        })
    }
}

#[async_trait]
impl DeviceDriver for MockReplayDriver {
    async fn capture_rgba_frame(&self) -> Result<RgbaFrame, HalError> {
        let mut guard = self.state.lock().expect("poisoned replay mutex");
        if guard.cursor >= self.frames.len() {
            if self.loop_frames {
                guard.cursor = 0;
            } else {
                return Err(HalError::ReplayExhausted);
            }
        }
        let frame = self.frames[guard.cursor].clone();
        if self.advance_on_capture {
            guard.cursor += 1;
        }
        Ok(frame)
    }

    async fn tap(&self, point: LogicalPoint, hold: Duration) -> Result<(), HalError> {
        let physical = self.viewport.logical_to_physical(point);
        let mut guard = self.state.lock().expect("poisoned replay mutex");
        let frame_index = guard.cursor.saturating_sub(1);
        guard.recorded_inputs.push(RecordedInput::Tap {
            logical: point,
            physical,
            hold_ms: hold.as_millis() as u64,
            frame_index,
        });
        if self.advance_on_tap {
            guard.cursor = (guard.cursor + 1) % self.frames.len();
        }
        Ok(())
    }

    async fn swipe(
        &self,
        start: LogicalPoint,
        end: LogicalPoint,
        options: SwipeOptions,
    ) -> Result<(), HalError> {
        let start_physical = self.viewport.logical_to_physical(start);
        let end_physical = self.viewport.logical_to_physical(end);
        let mut guard = self.state.lock().expect("poisoned replay mutex");
        let frame_index = guard.cursor.saturating_sub(1);
        guard.recorded_inputs.push(RecordedInput::Swipe {
            start_logical: start,
            end_logical: end,
            start_physical,
            end_physical,
            options,
            frame_index,
        });
        Ok(())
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
        let waypoints_physical = waypoints
            .iter()
            .map(|pt| self.viewport.logical_to_physical(*pt))
            .collect();
        let mut guard = self.state.lock().expect("poisoned replay mutex");
        let frame_index = guard.cursor.saturating_sub(1);
        guard
            .recorded_inputs
            .push(RecordedInput::LongPressDragPolyline {
                waypoints_logical: waypoints.to_vec(),
                waypoints_physical,
                options,
                frame_index,
            });
        Ok(())
    }

    fn device_info(&self) -> DeviceInfo {
        let first = &self.frames[0];
        DeviceInfo {
            device_uri: self.device_uri.clone(),
            driver: DriverKind::MockReplay,
            display_name: self.display_name.clone(),
            physical_size: PhysicalSize::new(first.width, first.height),
            viewport: self.viewport,
            is_running: true,
            capabilities: DriverCapabilities {
                supports_background_capture: true,
                supports_minimized_capture: true,
                supports_polyline_drag: true,
                estimated_capture_latency_ms: 1,
            },
        }
    }
}

/// Enumerator exposing a set of configured MockReplay fixture directories.
pub struct MockReplayEnumerator {
    fixture_dirs: Vec<PathBuf>,
}

impl MockReplayEnumerator {
    pub fn new(fixture_dirs: Vec<PathBuf>) -> Self {
        Self { fixture_dirs }
    }
}

#[async_trait]
impl DeviceEnumerator for MockReplayEnumerator {
    async fn discover(&self) -> Result<Vec<DeviceInfo>, HalError> {
        let mut out = Vec::new();
        for dir in &self.fixture_dirs {
            if let Ok(driver) = MockReplayDriver::from_directory(dir) {
                out.push(driver.device_info());
            }
        }
        Ok(out)
    }
}

/// Decodes an RGB, RGBA, Grayscale, or Grayscale+Alpha PNG byte buffer into tightly packed RGBA8888.
pub fn decode_png_bytes_to_rgba(
    png_bytes: &[u8],
    timestamp_ms: u64,
) -> Result<RgbaFrame, HalError> {
    let cursor = std::io::Cursor::new(png_bytes);
    let mut decoder = png::Decoder::new(cursor);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| HalError::CaptureFailed(format!("PNG decode error: {e}")))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| HalError::CaptureFailed(format!("PNG frame error: {e}")))?;
    let bytes = &buf[..info.buffer_size()];

    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for px in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for px in bytes.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity((info.width * info.height * 4) as usize);
            for &v in bytes {
                out.extend_from_slice(&[v, v, v, 255]);
            }
            out
        }
        other => {
            return Err(HalError::CaptureFailed(format!(
                "unsupported PNG color type {other:?}"
            )));
        }
    };

    RgbaFrame::new(info.width, info.height, rgba, timestamp_ms)
}

/// Decodes a PNG file from disk into an `RgbaFrame`.
pub fn decode_png_to_rgba(path: &Path, timestamp_ms: u64) -> Result<RgbaFrame, HalError> {
    let raw = std::fs::read(path)
        .map_err(|e| HalError::CaptureFailed(format!("PNG read error {}: {e}", path.display())))?;
    decode_png_bytes_to_rgba(&raw, timestamp_ms)
        .map_err(|e| HalError::CaptureFailed(format!("{}: {e}", path.display())))
}

/// Encodes an `RgbaFrame` to a PNG file (helpful for fixtures & audit snapshots).
pub fn encode_rgba_to_png(frame: &RgbaFrame, path: &Path) -> Result<(), HalError> {
    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(file, frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| HalError::CaptureFailed(format!("PNG header write failed: {e}")))?;
    writer
        .write_image_data(&frame.data)
        .map_err(|e| HalError::CaptureFailed(format!("PNG data write failed: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ephemeris_plugin_sdk::LogicalRect;

    #[tokio::test]
    async fn mock_replay_loads_png_directory_and_records_inputs() {
        let tmp = std::env::temp_dir().join(format!("ephemeris-mock-test-{}", std::process::id()));
        let frames_dir = tmp.join("frames");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&frames_dir).unwrap();

        let f1 = RgbaFrame::solid(2400, 1080, [10, 20, 60, 255], 1);
        let f2 = RgbaFrame::solid(2400, 1080, [15, 25, 65, 255], 2);
        encode_rgba_to_png(&f1, &frames_dir.join("0001_page1.png")).unwrap();
        encode_rgba_to_png(&f2, &frames_dir.join("0002_page2.png")).unwrap();
        fs::write(
            tmp.join("scenario.toml"),
            "name = \"fgo-test\"\nloop_frames = false\nadvance_on_capture = true\n",
        )
        .unwrap();

        let driver = MockReplayDriver::from_directory(&tmp).unwrap();
        assert_eq!(driver.frame_count(), 2);
        let info = driver.device_info();
        assert_eq!(info.driver, DriverKind::MockReplay);
        assert_eq!(info.viewport.offset_x, 240);

        let cap1 = driver.capture_rgba_frame().await.unwrap();
        assert_eq!(cap1.pixel(0, 0), Some([10, 20, 60, 255]));

        driver
            .tap(LogicalPoint::new(960.0, 540.0), Duration::from_millis(40))
            .await
            .unwrap();
        driver
            .long_press_drag_polyline(
                &[
                    LogicalPoint::new(200.0, 300.0),
                    LogicalPoint::new(600.0, 300.0),
                    LogicalPoint::new(600.0, 500.0),
                ],
                PolylineDragOptions::default(),
            )
            .await
            .unwrap();

        let cap2 = driver.capture_rgba_frame().await.unwrap();
        assert_eq!(cap2.pixel(0, 0), Some([15, 25, 65, 255]));
        assert!(matches!(
            driver.capture_rgba_frame().await,
            Err(HalError::ReplayExhausted)
        ));

        let inputs = driver.recorded_inputs();
        assert_eq!(inputs.len(), 2);
        // Confirm button rect was never tapped!
        let confirm_btn = LogicalRect::new(1030.0, 815.0, 340.0, 86.0);
        assert!(!driver.has_tap_in_rect(confirm_btn));
        assert!(driver.has_tap_in_rect(LogicalRect::new(900.0, 500.0, 120.0, 80.0)));

        let _ = fs::remove_dir_all(&tmp);
    }
}
