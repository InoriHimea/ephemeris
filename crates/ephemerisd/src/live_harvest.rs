//! Support for long-running harvest runs: a per-device registry so a run can be cancelled (panic
//! stop) and so no second client touches the device meanwhile, and a screen mirror that pushes the
//! frames the run already captures to connected GUIs.
//!
//! The mirror never captures on its own: it wraps the harvest's driver and reuses its frames, so
//! there is no second `nemu_ipc` connection competing with the run.

use crate::mm_runner::load_mm_anchor_profile;
use async_trait::async_trait;
use core_hal::{
    encode_rgba_to_png, DeviceDriver, DeviceInfo, HalError, PolylineDragOptions, RgbaFrame,
    SwipeOptions, ViewportCalibrator,
};
use core_ipc::RpcNotification;
use ephemeris_plugin_sdk::LogicalPoint;
use game_mementomori::{inspect_mm_frame_with_lobby_labels, MmAnchorProfile};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;

/// Shortest gap between two mirrored frames. A newer frame arriving inside the gap is not lost:
/// the mirror always renders the latest one when the gap ends.
const MIRROR_MIN_INTERVAL: Duration = Duration::from_millis(800);

/// Harvest runs in progress, keyed by device URI.
#[derive(Default)]
pub struct HarvestRegistry {
    running: Mutex<HashMap<String, watch::Sender<bool>>>,
}

impl HarvestRegistry {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, watch::Sender<bool>>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Claims `device_uri` for one run. `None` when a run already owns it.
    pub fn start(self: &Arc<Self>, device_uri: &str) -> Option<HarvestGuard> {
        let mut running = self.lock();
        if running.contains_key(device_uri) {
            return None;
        }
        let (cancel_tx, cancel_rx) = watch::channel(false);
        running.insert(device_uri.to_owned(), cancel_tx);
        Some(HarvestGuard {
            registry: Arc::clone(self),
            device_uri: device_uri.to_owned(),
            cancel_rx,
        })
    }

    pub fn is_running(&self, device_uri: &str) -> bool {
        self.lock().contains_key(device_uri)
    }

    /// Asks every run to stop before its next tap. Returns how many were signalled.
    pub fn cancel_all(&self) -> usize {
        let running = self.lock();
        for cancel in running.values() {
            // `send` only fails with no receiver, and then there is nothing left to stop.
            let _ = cancel.send(true);
        }
        running.len()
    }
}

/// Ownership of a device for one run; releases it on drop, including on error and panic paths.
pub struct HarvestGuard {
    registry: Arc<HarvestRegistry>,
    device_uri: String,
    pub cancel_rx: watch::Receiver<bool>,
}

impl Drop for HarvestGuard {
    fn drop(&mut self) {
        self.registry.lock().remove(&self.device_uri);
    }
}

#[derive(Clone, Default)]
struct MirrorState {
    frame: Option<Arc<RgbaFrame>>,
    last_tap: Option<LogicalPoint>,
    step: String,
    pct: u8,
}

/// Where a run reports what it sees and does.
pub struct FrameSink {
    state: watch::Sender<MirrorState>,
}

impl FrameSink {
    fn publish_frame(&self, frame: &RgbaFrame) {
        let frame = Arc::new(frame.clone());
        self.state.send_modify(|s| s.frame = Some(frame));
    }

    fn publish_tap(&self, point: LogicalPoint) {
        self.state.send_modify(|s| s.last_tap = Some(point));
    }

    pub fn publish_step(&self, step: &str, pct: u8) {
        self.state.send_modify(|s| {
            s.step = step.to_owned();
            s.pct = pct;
        });
    }
}

/// Starts the task that turns mirrored frames into `event.harvest_frame` notifications. It ends
/// once the returned [`FrameSink`] is dropped and the last frame has been sent.
pub fn spawn_mirror(
    device_uri: String,
    data_root: PathBuf,
    events_tx: broadcast::Sender<RpcNotification>,
) -> (FrameSink, JoinHandle<()>) {
    let (state_tx, mut state_rx) = watch::channel(MirrorState::default());
    let task = tokio::spawn(async move {
        let profile = Arc::new(
            load_mm_anchor_profile(&data_root)
                .unwrap_or_else(|_| MmAnchorProfile::default_global_zh_tw()),
        );
        let dir = data_root.join("live_preview");
        let mut sequence = 0u64;
        while state_rx.changed().await.is_ok() {
            let state = state_rx.borrow_and_update().clone();
            let Some(frame) = state.frame.clone() else {
                continue;
            };
            // Alternate between two files so the GUI never reads the one being written.
            sequence += 1;
            let path = dir.join(format!("mm_harvest_live_{}.png", sequence % 2));
            let profile = Arc::clone(&profile);
            let uri = device_uri.clone();
            let rendered = tokio::task::spawn_blocking(move || {
                render_payload(&uri, &frame, &profile, &path, &state)
            })
            .await;
            if let Ok(Some(payload)) = rendered {
                // No subscriber is not an error: the CLI runs harvests without a GUI.
                let _ = events_tx.send(RpcNotification::new("event.harvest_frame", payload));
            }
            tokio::time::sleep(MIRROR_MIN_INTERVAL).await;
        }
    });
    (FrameSink { state: state_tx }, task)
}

fn render_payload(
    device_uri: &str,
    raw: &RgbaFrame,
    profile: &MmAnchorProfile,
    path: &Path,
    state: &MirrorState,
) -> Option<Value> {
    let calibration = ViewportCalibrator::calibrate_frame(raw).ok()?;
    let norm = ViewportCalibrator::normalize_frame_to_1080p(raw, &calibration.transform).ok()?;
    let mut diag = inspect_mm_frame_with_lobby_labels(&norm.data, norm.width, norm.height, profile);
    diag.retain_current_screen(profile);
    std::fs::create_dir_all(path.parent()?).ok()?;
    encode_rgba_to_png(&norm, path).ok()?;
    Some(json!({
        "device_uri": device_uri,
        "image_path": path.to_string_lossy(),
        "screen_label_zh_tw": diag.screen_label_zh_tw,
        "overlays": diag.overlays,
        "active_red_dot_keys": diag.active_red_dot_keys,
        "last_tap": state.last_tap.map(|p| json!({ "x": p.x, "y": p.y })),
        "step": state.step,
        "pct": state.pct,
    }))
}

/// A driver that behaves exactly like `inner` and reports frames and taps to a [`FrameSink`].
pub struct MirroringDriver<'a> {
    inner: &'a dyn DeviceDriver,
    sink: &'a FrameSink,
}

impl<'a> MirroringDriver<'a> {
    pub fn new(inner: &'a dyn DeviceDriver, sink: &'a FrameSink) -> Self {
        Self { inner, sink }
    }
}

#[async_trait]
impl DeviceDriver for MirroringDriver<'_> {
    async fn capture_rgba_frame(&self) -> Result<RgbaFrame, HalError> {
        let frame = self.inner.capture_rgba_frame().await?;
        self.sink.publish_frame(&frame);
        Ok(frame)
    }

    async fn tap(&self, point: LogicalPoint, hold: Duration) -> Result<(), HalError> {
        self.sink.publish_tap(point);
        self.inner.tap(point, hold).await
    }

    async fn swipe(
        &self,
        start: LogicalPoint,
        end: LogicalPoint,
        options: SwipeOptions,
    ) -> Result<(), HalError> {
        self.inner.swipe(start, end, options).await
    }

    async fn long_press_drag_polyline(
        &self,
        waypoints: &[LogicalPoint],
        options: PolylineDragOptions,
    ) -> Result<(), HalError> {
        self.inner
            .long_press_drag_polyline(waypoints, options)
            .await
    }

    fn device_info(&self) -> DeviceInfo {
        self.inner.device_info()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_owned_by_one_run_until_its_guard_drops() {
        let registry = Arc::new(HarvestRegistry::default());
        let guard = registry.start("mumu12://0").expect("free device");
        assert!(registry.is_running("mumu12://0"));
        assert!(registry.start("mumu12://0").is_none());
        assert!(registry.start("mumu12://1").is_some());

        drop(guard);
        assert!(!registry.is_running("mumu12://0"));
        assert!(registry.start("mumu12://0").is_some());
    }

    #[test]
    fn cancel_all_reaches_every_running_harvest() {
        let registry = Arc::new(HarvestRegistry::default());
        let first = registry.start("mumu12://0").expect("free device");
        let second = registry.start("mumu12://1").expect("free device");
        assert!(!*first.cancel_rx.borrow());

        assert_eq!(registry.cancel_all(), 2);
        assert!(*first.cancel_rx.borrow());
        assert!(*second.cancel_rx.borrow());
    }
}
