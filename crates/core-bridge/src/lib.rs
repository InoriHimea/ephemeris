//! Thin Flutter Desktop FFI / FRB v2 bridge layer (`T1-13`).
//!
//! Responsibilities:
//! 1. Auto-spawn & hot-reconnect to local `ephemerisd` (`CREATE_NO_WINDOW | DETACHED_PROCESS` on Windows)
//! 2. Detach GUI cleanly (`preview.unsubscribe_all`) without terminating background `ephemerisd`
//! 3. Map `EPHRGBA1` OS shared memory RGBA texture ring directly for `FlutterDesktopTextureRegistrar`
//! 4. Register Windows global hotkey `F12` (`VK_F12`) triggering instant `session.panic_stop_all`

use core_ipc::{
    DaemonPingResult, IpcClient, IpcEndpoint, IpcError, PanicStopAllParams, PanicStopAllResult,
    PreviewSubscribeParams, PreviewSubscribeResult, SessionIdParams, SessionStartParams,
    SessionSummary, ShmRingReader,
};
use ephemeris_plugin_sdk::SessionId;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("ipc error: {0}")]
    Ipc(#[from] IpcError),
    #[error("failed to auto-spawn ephemerisd: {0}")]
    SpawnFailed(String),
    #[error("global hotkey registration failed: {0}")]
    HotkeyFailed(String),
}

/// Zero-copy RGBA frame descriptor handed directly to `FlutterDesktopTextureRegistrar`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureFrameDescriptor {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub slot_index: u32,
    pub frame_seq: u64,
    pub rgba_ptr: *const u8,
    pub byte_len: usize,
}

/// Maps a session's `EPHRGBA1` shared memory ring for zero-encode GPU texture upload.
pub struct SharedTextureBridge {
    reader: ShmRingReader,
}

impl SharedTextureBridge {
    pub fn attach(sub: &PreviewSubscribeResult) -> Result<Self, BridgeError> {
        let reader = ShmRingReader::open(&sub.shm_name, sub.width, sub.height)?;
        Ok(Self { reader })
    }

    /// Acquires the latest completed triple-buffer slot without copying or encoding pixels.
    pub fn acquire_latest_descriptor(&self) -> TextureFrameDescriptor {
        let info = self.reader.info();
        let (slot_index, frame_seq, slice) = self.reader.latest_frame_slice();
        TextureFrameDescriptor {
            width: info.width,
            height: info.height,
            stride: info.stride,
            slot_index,
            frame_seq,
            rgba_ptr: slice.as_ptr(),
            byte_len: slice.len(),
        }
    }
}

/// Async IPC bridge client consumed by Flutter Desktop (`flutter_rust_bridge v2`).
pub struct EphemerisBridgeClient {
    endpoint: IpcEndpoint,
    client: IpcClient,
}

impl EphemerisBridgeClient {
    /// Connects to an already-running `ephemerisd`, or auto-spawns `daemon_binary --managed`
    /// and retries up to `3s` (`ipc-and-plugin-abi.md` §1.1).
    pub async fn connect_or_spawn(
        endpoint: IpcEndpoint,
        daemon_binary: Option<&Path>,
    ) -> Result<Self, BridgeError> {
        if let Ok(client) = IpcClient::connect(&endpoint).await {
            return Ok(Self { endpoint, client });
        }

        if let Some(bin) = daemon_binary {
            spawn_detached_daemon(bin, &endpoint)?;
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if let Ok(client) = IpcClient::connect(&endpoint).await {
                    return Ok(Self { endpoint, client });
                }
            }
        }

        let client = IpcClient::connect(&endpoint).await?;
        Ok(Self { endpoint, client })
    }

    pub fn endpoint(&self) -> &IpcEndpoint {
        &self.endpoint
    }

    pub async fn ping(&mut self) -> Result<DaemonPingResult, BridgeError> {
        Ok(self.client.call("daemon.ping", &json!({})).await?)
    }

    pub async fn discover_devices(&mut self) -> Result<Value, BridgeError> {
        Ok(self.client.call("device.discover", &json!({})).await?)
    }

    pub async fn start_session(
        &mut self,
        params: &SessionStartParams,
    ) -> Result<SessionSummary, BridgeError> {
        Ok(self.client.call("session.start", params).await?)
    }

    pub async fn list_sessions(&mut self) -> Result<Vec<SessionSummary>, BridgeError> {
        Ok(self.client.call("session.list", &json!({})).await?)
    }

    pub async fn subscribe_preview(
        &mut self,
        session_id: SessionId,
        target_fps: u32,
        with_roi_overlay: bool,
    ) -> Result<(PreviewSubscribeResult, SharedTextureBridge), BridgeError> {
        let sub: PreviewSubscribeResult = self
            .client
            .call(
                "preview.subscribe",
                &PreviewSubscribeParams {
                    session_id,
                    target_fps,
                    with_roi_overlay,
                },
            )
            .await?;
        let texture = SharedTextureBridge::attach(&sub)?;
        Ok((sub, texture))
    }

    pub async fn unsubscribe_preview(&mut self, session_id: SessionId) -> Result<(), BridgeError> {
        let _: Value = self
            .client
            .call("preview.unsubscribe", &SessionIdParams { session_id })
            .await?;
        Ok(())
    }

    /// Detaches GUI cleanly: stops all preview SHM copying while keeping `ephemerisd` alive!
    pub async fn detach_gui_keep_daemon(&mut self) -> Result<(), BridgeError> {
        let _: Value = self
            .client
            .call("preview.unsubscribe_all", &json!({}))
            .await?;
        Ok(())
    }

    pub async fn panic_stop_all(
        &mut self,
        reason: impl Into<String>,
    ) -> Result<PanicStopAllResult, BridgeError> {
        Ok(self
            .client
            .call(
                "session.panic_stop_all",
                &PanicStopAllParams {
                    reason: reason.into(),
                },
            )
            .await?)
    }
}

fn spawn_detached_daemon(bin: &Path, endpoint: &IpcEndpoint) -> Result<(), BridgeError> {
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("--managed")
        .arg("--endpoint")
        .arg(endpoint.display_string());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }

    cmd.spawn()
        .map_err(|e| BridgeError::SpawnFailed(format!("{}: {e}", bin.display())))?;
    tracing::info!(daemon = %bin.display(), "auto-spawned managed ephemerisd");
    Ok(())
}

/// Spawns a background thread registering Windows global hotkey `F12` (`VK_F12 = 0x7B`)
/// and invoking `on_panic()` whenever the user presses `F12` from any window.
pub fn spawn_global_f12_hotkey_listener<F>(on_panic: F) -> Result<(), BridgeError>
where
    F: Fn() + Send + 'static,
{
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};
        const HOTKEY_ID_PANIC: i32 = 1;
        const VK_F12: u32 = 0x7B;

        std::thread::Builder::new()
            .name("ephemeris-f12-hotkey".into())
            .spawn(move || unsafe {
                if RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID_PANIC, 0, VK_F12) == 0 {
                    tracing::error!("RegisterHotKey(F12) failed");
                    return;
                }
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_HOTKEY && msg.wParam as i32 == HOTKEY_ID_PANIC {
                        on_panic();
                    }
                }
                UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID_PANIC);
            })
            .map_err(|e| BridgeError::HotkeyFailed(e.to_string()))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = on_panic;
        tracing::debug!("global F12 hotkey listener is a Windows-only desktop feature");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_ipc::{format_shm_name, ShmRingWriter};

    #[test]
    fn shared_texture_bridge_exposes_zero_copy_rgba_descriptor() {
        let shm_name = format_shm_name(&format!("bridge_{}", std::process::id()));
        let mut writer = ShmRingWriter::create(&shm_name, 32, 16).unwrap();
        writer.add_subscriber();
        let pixels = vec![0x7Fu8; 32 * 16 * 4];
        writer.write_frame_if_subscribed(&pixels).unwrap();

        let sub = PreviewSubscribeResult {
            shm_name,
            width: 32,
            height: 16,
            slot_count: 3,
            stride: 128,
        };
        let bridge = SharedTextureBridge::attach(&sub).unwrap();
        let desc = bridge.acquire_latest_descriptor();
        assert_eq!(desc.width, 32);
        assert_eq!(desc.height, 16);
        assert_eq!(desc.frame_seq, 1);
        assert_eq!(desc.byte_len, 32 * 16 * 4);
        assert!(!desc.rgba_ptr.is_null());
    }
}
