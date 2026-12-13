use clap::Parser;
use core_ipc::IpcEndpoint;
use ephemerisd::{DaemonConfig, EphemerisDaemon};
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "ephemerisd",
    version,
    about = "Ephemeris headless background automation daemon"
)]
struct Cli {
    /// Custom IPC endpoint path (Unix socket path or Windows Named Pipe).
    #[arg(long)]
    endpoint: Option<String>,

    /// Indicates the daemon was spawned by the desktop UI in managed background mode.
    #[arg(long, default_value_t = false)]
    managed: bool,

    /// Enable developer mode (permits unsigned local .epkg plugins).
    #[arg(long, default_value_t = false)]
    dev_mode: bool,

    /// Log filter directive (e.g. "info", "ephemerisd=debug").
    #[arg(long, default_value = "info")]
    log_level: String,

    /// Persistent SQLite ledger & audit snapshot directory (defaults to `<exe_dir>/ephemeris_data`).
    #[arg(long)]
    data_dir: Option<PathBuf>,
}

fn resolve_default_data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("EPHEMERIS_DATA_DIR") {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("ephemeris_data");
        }
    }
    PathBuf::from("ephemeris_data")
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(cli.log_level.clone()));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let endpoint = match cli.endpoint {
        Some(raw) => IpcEndpoint::from_str_path(&raw),
        None => IpcEndpoint::default_user_endpoint(),
    };

    let data_dir = cli.data_dir.unwrap_or_else(resolve_default_data_dir);
    tracing::info!(
        managed = cli.managed,
        data_dir = %data_dir.display(),
        "starting ephemerisd"
    );

    let daemon = EphemerisDaemon::new(DaemonConfig {
        endpoint,
        dev_mode: cli.dev_mode,
        data_dir: Some(data_dir),
        ..Default::default()
    });

    let shutdown = daemon.shutdown_trigger();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            tracing::info!("received Ctrl-C, requesting graceful shutdown");
            let _ = shutdown.send(true);
        }
    });

    daemon.run().await
}
