//! Cross-platform local IPC transport (`T1-09`):
//! - Unix (Linux/macOS): Unix Domain Socket at `$XDG_RUNTIME_DIR/ephemeris/ephemerisd-v1.sock`
//!   with directory mode `0700` and socket file permissions `0600`.
//! - Windows: Named Pipe `\\.\pipe\ephemerisd-v1-<user_hash>`.

use crate::protocol::{
    read_frame, write_frame, IpcError, RpcNotification, RpcRequest, RpcResponse, RpcWireMessage,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Platform-appropriate local IPC endpoint address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcEndpoint {
    UnixSocket(PathBuf),
    WindowsNamedPipe(String),
}

impl IpcEndpoint {
    /// Returns the default per-user endpoint mandated by `ipc-and-plugin-abi.md` §1.1.
    pub fn default_user_endpoint() -> Self {
        #[cfg(unix)]
        {
            if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
                if !xdg.is_empty() {
                    let candidate = PathBuf::from(xdg)
                        .join("ephemeris")
                        .join("ephemerisd-v1.sock");
                    if candidate.as_os_str().len() < 100 {
                        return Self::UnixSocket(candidate);
                    }
                }
            }
            let uid = unsafe { libc::geteuid() };
            Self::UnixSocket(
                PathBuf::from(format!("/tmp/ephemeris-{uid}")).join("ephemerisd-v1.sock"),
            )
        }
        #[cfg(windows)]
        {
            let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
            let hash = fnv1a_64(user.as_bytes());
            Self::WindowsNamedPipe(format!(r"\\.\pipe\ephemerisd-v1-{hash:016x}"))
        }
    }

    /// Parses an explicit CLI/config endpoint string.
    pub fn from_str_path(raw: &str) -> Self {
        #[cfg(windows)]
        {
            if raw.starts_with(r"\\.\pipe\") {
                return Self::WindowsNamedPipe(raw.to_owned());
            }
            Self::WindowsNamedPipe(format!(r"\\.\pipe\{raw}"))
        }
        #[cfg(unix)]
        {
            Self::UnixSocket(PathBuf::from(raw))
        }
    }

    pub fn display_string(&self) -> String {
        match self {
            Self::UnixSocket(p) => p.display().to_string(),
            Self::WindowsNamedPipe(name) => name.clone(),
        }
    }
}

#[cfg(windows)]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

// ============================================================================
// Unix Domain Socket Implementation (0600 permissions)
// ============================================================================

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::{UnixListener, UnixStream};

    pub type PlatformStream = UnixStream;

    pub struct PlatformListener {
        listener: UnixListener,
        socket_path: PathBuf,
    }

    impl PlatformListener {
        pub fn bind(endpoint: &IpcEndpoint) -> Result<Self, IpcError> {
            let IpcEndpoint::UnixSocket(path) = endpoint else {
                return Err(IpcError::Protocol(
                    "Unix platform requires a UnixSocket endpoint".into(),
                ));
            };
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
            }
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }
            let listener = UnixListener::bind(path)?;
            // Enforce strict owner-only 0600 permissions per ipc-and-plugin-abi.md §1.1
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self {
                listener,
                socket_path: path.clone(),
            })
        }

        pub async fn accept(&mut self) -> Result<PlatformStream, IpcError> {
            let (stream, _) = self.listener.accept().await?;
            Ok(stream)
        }
    }

    impl Drop for PlatformListener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.socket_path);
        }
    }

    pub async fn connect(endpoint: &IpcEndpoint) -> Result<PlatformStream, IpcError> {
        let IpcEndpoint::UnixSocket(path) = endpoint else {
            return Err(IpcError::Protocol(
                "Unix platform requires a UnixSocket endpoint".into(),
            ));
        };
        Ok(UnixStream::connect(path).await?)
    }
}

// ============================================================================
// Windows Named Pipe Implementation
// ============================================================================

#[cfg(windows)]
mod platform {
    use super::*;
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };

    pub type PlatformStream = WindowsPipeStream;

    pub enum WindowsPipeStream {
        Server(NamedPipeServer),
        Client(NamedPipeClient),
    }

    impl tokio::io::AsyncRead for WindowsPipeStream {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            match &mut *self {
                Self::Server(s) => std::pin::Pin::new(s).poll_read(cx, buf),
                Self::Client(c) => std::pin::Pin::new(c).poll_read(cx, buf),
            }
        }
    }

    impl tokio::io::AsyncWrite for WindowsPipeStream {
        fn poll_write(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            match &mut *self {
                Self::Server(s) => std::pin::Pin::new(s).poll_write(cx, buf),
                Self::Client(c) => std::pin::Pin::new(c).poll_write(cx, buf),
            }
        }

        fn poll_flush(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            match &mut *self {
                Self::Server(s) => std::pin::Pin::new(s).poll_flush(cx),
                Self::Client(c) => std::pin::Pin::new(c).poll_flush(cx),
            }
        }

        fn poll_shutdown(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            match &mut *self {
                Self::Server(s) => std::pin::Pin::new(s).poll_shutdown(cx),
                Self::Client(c) => std::pin::Pin::new(c).poll_shutdown(cx),
            }
        }
    }

    pub struct PlatformListener {
        pipe_name: String,
        next_server: Option<NamedPipeServer>,
    }

    impl PlatformListener {
        pub fn bind(endpoint: &IpcEndpoint) -> Result<Self, IpcError> {
            let IpcEndpoint::WindowsNamedPipe(name) = endpoint else {
                return Err(IpcError::Protocol(
                    "Windows platform requires a WindowsNamedPipe endpoint".into(),
                ));
            };
            let first = ServerOptions::new()
                .first_pipe_instance(true)
                .create(name)?;
            Ok(Self {
                pipe_name: name.clone(),
                next_server: Some(first),
            })
        }

        pub async fn accept(&mut self) -> Result<PlatformStream, IpcError> {
            let server = match self.next_server.take() {
                Some(s) => s,
                None => ServerOptions::new().create(&self.pipe_name)?,
            };
            server.connect().await?;
            // Immediately prepare the next pipe instance so concurrent clients never hit ERROR_PIPE_BUSY.
            self.next_server = Some(ServerOptions::new().create(&self.pipe_name)?);
            Ok(WindowsPipeStream::Server(server))
        }
    }

    pub async fn connect(endpoint: &IpcEndpoint) -> Result<PlatformStream, IpcError> {
        let IpcEndpoint::WindowsNamedPipe(name) = endpoint else {
            return Err(IpcError::Protocol(
                "Windows platform requires a WindowsNamedPipe endpoint".into(),
            ));
        };
        let client = ClientOptions::new().open(name)?;
        Ok(WindowsPipeStream::Client(client))
    }
}

pub use platform::PlatformStream as IpcStream;

/// Cross-platform IPC server accepting length-prefixed JSON-RPC 2.0 connections.
pub struct IpcListener {
    inner: platform::PlatformListener,
}

impl IpcListener {
    pub fn bind(endpoint: &IpcEndpoint) -> Result<Self, IpcError> {
        Ok(Self {
            inner: platform::PlatformListener::bind(endpoint)?,
        })
    }

    pub async fn accept(&mut self) -> Result<IpcStream, IpcError> {
        self.inner.accept().await
    }
}

/// Async JSON-RPC 2.0 client over the local IPC endpoint.
pub struct IpcClient {
    stream: IpcStream,
    next_id: AtomicU64,
    buffered_notifications: Vec<RpcNotification>,
}

impl IpcClient {
    pub async fn connect(endpoint: &IpcEndpoint) -> Result<Self, IpcError> {
        let stream = platform::connect(endpoint).await?;
        Ok(Self {
            stream,
            next_id: AtomicU64::new(1),
            buffered_notifications: Vec::new(),
        })
    }

    /// Consumes the client and returns the underlying full-duplex IPC stream.
    pub fn into_stream(self) -> IpcStream {
        self.stream
    }

    /// Sends a JSON-RPC request and awaits its matching response, buffering any
    /// server-pushed notifications received while waiting.
    pub async fn call<P, R>(&mut self, method: &str, params: &P) -> Result<R, IpcError>
    where
        P: Serialize,
        R: DeserializeOwned,
    {
        let id_num = self.next_id.fetch_add(1, Ordering::Relaxed);
        let id = Value::from(id_num);
        let req = RpcRequest::new(id.clone(), method, serde_json::to_value(params)?);
        write_frame(&mut self.stream, &req).await?;

        loop {
            let msg: RpcWireMessage = read_frame(&mut self.stream).await?;
            match msg {
                RpcWireMessage::Response(resp) => {
                    if resp.id != id {
                        return Err(IpcError::Protocol(format!(
                            "mismatched response id: expected {id}, got {}",
                            resp.id
                        )));
                    }
                    if let Some(err) = resp.error {
                        return Err(IpcError::RemoteRpc {
                            code: err.code,
                            message: err.message,
                            data: err.data,
                        });
                    }
                    let val = resp.result.unwrap_or(Value::Null);
                    return Ok(serde_json::from_value(val)?);
                }
                RpcWireMessage::Notification(notif) => {
                    self.buffered_notifications.push(notif);
                }
                RpcWireMessage::Request(_) => {
                    return Err(IpcError::Protocol(
                        "unexpected server-to-client request frame".into(),
                    ));
                }
            }
        }
    }

    /// Reads the next server-pushed notification (draining any buffered ones first).
    pub async fn next_notification(&mut self) -> Result<RpcNotification, IpcError> {
        if !self.buffered_notifications.is_empty() {
            return Ok(self.buffered_notifications.remove(0));
        }
        let msg: RpcWireMessage = read_frame(&mut self.stream).await?;
        match msg {
            RpcWireMessage::Notification(n) => Ok(n),
            other => Err(IpcError::Protocol(format!(
                "expected notification frame, got {other:?}"
            ))),
        }
    }

    /// Drains any notifications received while awaiting RPC responses.
    pub fn drain_buffered_notifications(&mut self) -> Vec<RpcNotification> {
        std::mem::take(&mut self.buffered_notifications)
    }
}

/// Helper to read a single RPC request from an accepted server stream.
pub async fn read_rpc_request(stream: &mut IpcStream) -> Result<RpcRequest, IpcError> {
    read_frame(stream).await
}

/// Helper to write a single RPC response to a server stream.
pub async fn write_rpc_response(
    stream: &mut IpcStream,
    resp: &RpcResponse,
) -> Result<(), IpcError> {
    write_frame(stream, resp).await
}

/// Helper to push a server-initiated notification to a client stream.
pub async fn write_rpc_notification(
    stream: &mut IpcStream,
    notif: &RpcNotification,
) -> Result<(), IpcError> {
    write_frame(stream, notif).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_ipc_enforces_0600_and_roundtrips_json_rpc() {
        use std::os::unix::fs::PermissionsExt;

        let sock_path = PathBuf::from(format!("/tmp/eph-ipc-{}/t.sock", std::process::id()));
        let endpoint = IpcEndpoint::UnixSocket(sock_path.clone());
        let mut listener = IpcListener::bind(&endpoint).unwrap();

        let mode = std::fs::metadata(&sock_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "UDS socket permissions must be 0600");

        let server_task = tokio::spawn(async move {
            let mut stream = listener.accept().await.unwrap();
            let req = read_rpc_request(&mut stream).await.unwrap();
            assert_eq!(req.method, "daemon.ping");
            let resp = RpcResponse::ok(req.id, serde_json::json!({ "ok": true }));
            write_rpc_response(&mut stream, &resp).await.unwrap();
        });

        let mut client = IpcClient::connect(&endpoint).await.unwrap();
        let res: Value = client
            .call("daemon.ping", &serde_json::json!({}))
            .await
            .unwrap();
        assert_eq!(res["ok"], true);
        server_task.await.unwrap();
    }
}
