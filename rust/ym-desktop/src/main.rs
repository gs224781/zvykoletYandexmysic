use std::path::PathBuf;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();

    let port: u16 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(18473);

    let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let data_dir = base.join(".ym-data");
    let music_dir = data_dir.join("downloads");

    let handle = ym_core::start_engine(data_dir, music_dir, port)
        .await
        .expect("Failed to start ym-core engine");

    println!(
        "Звуколёт (Rust by gs224781) running at http://127.0.0.1:{}",
        handle.port
    );

    tokio::signal::ctrl_c()
        .await
        .expect("Failed to listen for Ctrl+C");
}
