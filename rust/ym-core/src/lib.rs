pub mod crypto;
pub mod downloader;
pub mod models;
pub mod musixmatch;
pub mod palette;
pub mod server;
pub mod storage;
pub mod ui_assets;
pub mod yandex_api;

use server::{build_router, AppState};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;

pub struct EngineHandle {
    pub port: u16,
    pub state: Arc<AppState>,
}

/// Boots the local Rust HTTP + WebSocket + AES-CTR Audio Proxy engine on `127.0.0.1:<bind_port>`.
/// Pass `bind_port = 0` on Android to claim an ephemeral free localhost port automatically.
pub async fn start_engine(
    data_dir: PathBuf,
    music_dir: PathBuf,
    bind_port: u16,
) -> Result<EngineHandle, std::io::Error> {
    let state = AppState::new(data_dir, music_dir);
    let app = build_router(state.clone());

    let addr = SocketAddr::from(([127, 0, 0, 1], bind_port));
    let listener = TcpListener::bind(addr).await?;
    let actual_port = listener.local_addr()?.port();

    tokio::spawn(async move {
        if let Err(err) = axum::serve(listener, app).await {
            tracing::error!("ym-core server error: {}", err);
        }
    });

    Ok(EngineHandle {
        port: actual_port,
        state,
    })
}
