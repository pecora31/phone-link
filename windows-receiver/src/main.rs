#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod clipboard;
mod config;
mod discovery;
mod gui;
mod notify;
mod server;
mod storage;
mod tray_menu;
mod updater;

use crate::config::{AppConfig, ImageClipboardMode};
use crate::server::{build_router, collect_candidate_ips, AppState, OutboxItem};
use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use tracing::{error, info};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "transfile_receiver=info,tower_http=info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    let headless = args.iter().any(|a| a == "--headless");
    let start_hidden = args.iter().any(|a| a == "--minimized");
    let open_pair_on_start = args.iter().any(|a| a == "--pair");

    updater::cleanup_old_executable();
    let config = Arc::new(AppConfig::load_or_create()?);
    let _ = storage::cleanup_old_cache(&config.clipboard_cache_dir, 7);

    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string());
    let ips = collect_candidate_ips();

    info!("TransFile Receiver v{}", env!("CARGO_PKG_VERSION"));
    info!("Save directory: {}", config.save_dir.display());
    info!("Pairing QR page: http://127.0.0.1:{}/pair", config.port);
    for ip in &ips {
        info!("Listening LAN/VPN: http://{ip}:{}", config.port);
    }

    let image_as_bitmap = Arc::new(AtomicBool::new(
        config.image_clipboard_mode == ImageClipboardMode::Bitmap,
    ));
    let last_activity = Arc::new(Mutex::new(String::new()));
    let outbox: Arc<Mutex<Vec<OutboxItem>>> = Arc::new(Mutex::new(Vec::new()));

    let bg_config = Arc::clone(&config);
    let bg_hostname = hostname.clone();
    let bg_bitmap = Arc::clone(&image_as_bitmap);
    let bg_activity = Arc::clone(&last_activity);
    let bg_outbox = Arc::clone(&outbox);
    let server_handle = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");

        rt.block_on(async move {
            let disc_port = bg_config.discovery_port;
            let http_port = bg_config.port;
            tokio::spawn(async move {
                discovery::run_discovery_responder(disc_port, http_port).await;
            });

            let state = AppState {
                config: bg_config,
                hostname: bg_hostname,
                image_as_bitmap: bg_bitmap,
                last_activity: bg_activity,
                outbox: bg_outbox,
            };
            let app = build_router(state);
            let addr = SocketAddr::from(([0, 0, 0, 0], http_port));
            match tokio::net::TcpListener::bind(addr).await {
                Ok(listener) => {
                    info!("HTTP server bound on 0.0.0.0:{http_port}");
                    if let Err(e) = axum::serve(
                        listener,
                        app.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .await
                    {
                        error!("HTTP server error: {e}");
                    }
                }
                Err(e) => {
                    error!("Failed to bind 0.0.0.0:{http_port}: {e}");
                }
            }
        });
    });

    if open_pair_on_start {
        let _ = open::that(format!("http://127.0.0.1:{}/pair", config.port));
    }

    if headless {
        let _ = server_handle.join();
        return Ok(());
    }

    gui::run_gui(
        config,
        hostname,
        image_as_bitmap,
        last_activity,
        outbox,
        start_hidden,
    )
}
