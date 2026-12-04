mod clipboard;
mod config;
mod discovery;
mod notify;
mod server;
mod storage;
mod updater;

use crate::config::AppConfig;
use crate::server::{build_router, collect_candidate_ips, AppState};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::{error, info};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

#[derive(Debug, Clone)]
enum UserEvent {
    Menu(MenuId),
    Quit,
}

struct TrayApp {
    _tray: Option<TrayIcon>,
    id_pair: MenuId,
    id_folder: MenuId,
    id_update: MenuId,
    id_quit: MenuId,
    config: Arc<AppConfig>,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
}

impl ApplicationHandler<UserEvent> for TrayApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Quit => event_loop.exit(),
            UserEvent::Menu(id) => {
                if id == self.id_pair {
                    let url = format!("http://127.0.0.1:{}/pair", self.config.port);
                    let _ = open::that(url);
                } else if id == self.id_folder {
                    let _ = self.config.ensure_dirs();
                    let _ = open::that(&self.config.save_dir);
                } else if id == self.id_update {
                    let proxy = self.proxy.clone();
                    updater::check_in_background((*self.config).clone(), move || {
                        let _ = proxy.send_event(UserEvent::Quit);
                    });
                } else if id == self.id_quit {
                    event_loop.exit();
                }
            }
        }
    }
}

fn create_tray_icon_image() -> Icon {
    // 32x32 monochrome Vercel-style badge: pure black rounded square with white upward arrow + base bar
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let dx = (x as f32 - 15.5).abs();
            let dy = (y as f32 - 15.5).abs();
            let in_box = dx <= 14.5
                && dy <= 14.5
                && (dx <= 10.0 || dy <= 10.0 || (dx - 10.0).hypot(dy - 10.0) <= 4.5);

            if !in_box {
                continue;
            }

            let arrow_head = y >= 6
                && y <= 14
                && (x as isize - 15).abs() <= (y as isize - 6)
                && (x as isize - 16).abs() <= (y as isize - 6);
            let stem = (x == 15 || x == 16) && y >= 10 && y <= 21;
            let base_bar = y >= 24 && y <= 26 && x >= 9 && x <= 22;

            if arrow_head || stem || base_bar {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 0;
                rgba[idx + 1] = 0;
                rgba[idx + 2] = 0;
                rgba[idx + 3] = 255;
            }
        }
    }
    Icon::from_rgba(rgba, size as u32, size as u32).expect("valid 32x32 icon")
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "transfile_receiver=info,tower_http=info".into()),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    let headless = args.iter().any(|a| a == "--headless");
    let open_pair_on_start = args.iter().any(|a| a == "--pair");

    updater::cleanup_old_executable();
    let config = Arc::new(AppConfig::load_or_create()?);
    let _ = storage::cleanup_old_cache(&config.clipboard_cache_dir, 7);

    let hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".to_string());
    let ips = collect_candidate_ips();

    info!("TransFile Receiver v{}", env!("CARGO_PKG_VERSION"));
    info!("Save directory: {}", config.save_dir.display());
    info!("Clipboard cache: {}", config.clipboard_cache_dir.display());
    info!("Config file: {}", AppConfig::config_file_path().display());
    info!("Pairing QR page: http://127.0.0.1:{}/pair", config.port);
    for ip in &ips {
        info!("Listening LAN/VPN: http://{ip}:{}", config.port);
    }

    let bg_config = Arc::clone(&config);
    let bg_hostname = hostname.clone();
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

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();

    let menu = Menu::new();
    let status_item = MenuItem::new(
        format!("v{} · :{}", env!("CARGO_PKG_VERSION"), config.port),
        false,
        None,
    );
    let pair_item = MenuItem::new("Pair QR", true, None);
    let folder_item = MenuItem::new("Phone files", true, None);
    let update_item = MenuItem::new("Check update", true, None);
    let quit_item = MenuItem::new("Quit", true, None);

    let id_pair = pair_item.id().clone();
    let id_folder = folder_item.id().clone();
    let id_update = update_item.id().clone();
    let id_quit = quit_item.id().clone();

    menu.append(&status_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&pair_item)?;
    menu.append(&folder_item)?;
    menu.append(&update_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit_item)?;

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        let _ = menu_proxy.send_event(UserEvent::Menu(ev.id));
    }));

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(format!("TransFile · :{}", config.port))
        .with_icon(create_tray_icon_image())
        .build()?;

    let mut app = TrayApp {
        _tray: Some(tray),
        id_pair,
        id_folder,
        id_update,
        id_quit,
        config,
        proxy,
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}
