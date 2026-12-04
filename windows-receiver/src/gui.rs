use crate::clipboard;
use crate::config::{AppConfig, ImageClipboardMode};
use crate::server::{collect_candidate_ips, OutboxItem};
use crate::storage;
use crate::updater::{self, UpdateOutcome};
use eframe::egui::{
    self, Align, Color32, ColorImage, Layout, RichText, Rounding, Sense, Stroke, TextureHandle,
    TextureOptions, Vec2,
};
use image::GenericImageView;
use qrcode::{Color as QrColor, QrCode};
use rand::{distributions::Alphanumeric, Rng};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SetForegroundWindow, ShowWindow, SW_HIDE, SW_RESTORE, SW_SHOW,
};

use crate::tray_menu::{show_vercel_tray_menu, TrayAction};

#[derive(Serialize)]
struct PairPayload {
    v: u8,
    name: String,
    hosts: Vec<String>,
    port: u16,
    token: String,
}

#[derive(Clone)]
struct StagedFile {
    path: PathBuf,
    name: String,
    is_image: bool,
}

enum AppCommand {
    ShowWindow,
    OpenFolder,
    CheckUpdate,
    UpdateFinished(String),
    StagedPicked(Vec<PathBuf>),
    ThumbReady(PathBuf, ColorImage),
    Quit,
}

pub fn create_monochrome_badge_rgba(size: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; size * size * 4];
    let scale = size as f32 / 48.0;
    for y in 0..size {
        for x in 0..size {
            let idx = (y * size + x) * 4;
            let fx = x as f32 / scale;
            let fy = y as f32 / scale;

            let dx = (fx - 23.5).abs();
            let dy = (fy - 23.5).abs();
            let in_box = dx <= 22.0
                && dy <= 22.0
                && (dx <= 14.0 || dy <= 14.0 || (dx - 14.0).hypot(dy - 14.0) <= 8.0);
            if !in_box {
                continue;
            }

            let arrow_head = fy >= 10.0
                && fy <= 21.0
                && (fx - 24.0).abs() <= (fy - 10.0) * 0.92;
            let stem = (fx - 24.0).abs() <= 3.0 && fy >= 18.0 && fy <= 31.0;
            let base_bar = fy >= 34.0 && fy <= 37.5 && (fx - 24.0).abs() <= 10.0;

            if arrow_head || stem || base_bar {
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 16;
                rgba[idx + 1] = 16;
                rgba[idx + 2] = 16;
                rgba[idx + 3] = 255;
            }
        }
    }
    rgba
}

fn build_qr_image(payload: &str) -> ColorImage {
    let Ok(code) = QrCode::new(payload.as_bytes()) else {
        return ColorImage::new([64, 64], Color32::WHITE);
    };
    let width = code.width();
    let quiet = 3usize;
    let scale = 6usize;
    let total = (width + quiet * 2) * scale;
    let mut pixels = vec![Color32::WHITE; total * total];

    for y in 0..width {
        for x in 0..width {
            if code[(x, y)] == QrColor::Dark {
                let px0 = (x + quiet) * scale;
                let py0 = (y + quiet) * scale;
                for dy in 0..scale {
                    for dx in 0..scale {
                        pixels[(py0 + dy) * total + (px0 + dx)] = Color32::BLACK;
                    }
                }
            }
        }
    }
    ColorImage {
        size: [total, total],
        pixels,
    }
}

fn restore_window(hwnd_holder: &AtomicIsize, ctx_holder: &Arc<Mutex<Option<egui::Context>>>) {
    let raw = hwnd_holder.load(Ordering::SeqCst);
    if raw != 0 {
        let hwnd = raw as HWND;
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
    if let Ok(guard) = ctx_holder.lock() {
        if let Some(ctx) = guard.as_ref() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }
}

fn apply_dark_titlebar(hwnd: HWND) {
    unsafe {
        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, 20, (&dark as *const u32) as *const _, 4);
        let black: u32 = 0x00000000;
        let _ = DwmSetWindowAttribute(hwnd, 35, (&black as *const u32) as *const _, 4);
    }
}

pub fn run_gui(
    config: Arc<AppConfig>,
    hostname: String,
    image_as_bitmap: Arc<AtomicBool>,
    last_activity: Arc<Mutex<String>>,
    outbox: Arc<Mutex<Vec<OutboxItem>>>,
    start_hidden: bool,
) -> anyhow::Result<()> {
    let icon_rgba = create_monochrome_badge_rgba(32);
    let tray_icon_img = Icon::from_rgba(icon_rgba.clone(), 32, 32)?;
    let viewport_icon = egui::IconData {
        rgba: icon_rgba,
        width: 32,
        height: 32,
    };

    let tray = TrayIconBuilder::new()
        .with_tooltip(format!("TransFile · :{}", config.port))
        .with_icon(tray_icon_img)
        .build()?;

    let (cmd_tx, cmd_rx) = mpsc::channel::<AppCommand>();
    let egui_ctx_holder: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
    let hwnd_holder = Arc::new(AtomicIsize::new(0));

    {
        let tx = cmd_tx.clone();
        let ctx_ref = Arc::clone(&egui_ctx_holder);
        let hwnd_ref = Arc::clone(&hwnd_holder);
        let header = format!("v{} · :{}", env!("CARGO_PKG_VERSION"), config.port);
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                match button {
                    MouseButton::Left => {
                        restore_window(&hwnd_ref, &ctx_ref);
                        let _ = tx.send(AppCommand::ShowWindow);
                    }
                    MouseButton::Right => {
                        let tx2 = tx.clone();
                        let ctx2 = Arc::clone(&ctx_ref);
                        let hwnd2 = Arc::clone(&hwnd_ref);
                        show_vercel_tray_menu(header.clone(), move |action| match action {
                            TrayAction::Open => {
                                restore_window(&hwnd2, &ctx2);
                                let _ = tx2.send(AppCommand::ShowWindow);
                            }
                            TrayAction::PhoneFiles => {
                                let _ = tx2.send(AppCommand::OpenFolder);
                                if let Ok(g) = ctx2.lock() {
                                    if let Some(c) = g.as_ref() {
                                        c.request_repaint();
                                    }
                                }
                            }
                            TrayAction::CheckUpdate => {
                                restore_window(&hwnd2, &ctx2);
                                let _ = tx2.send(AppCommand::CheckUpdate);
                            }
                            TrayAction::Quit => {
                                let _ = tx2.send(AppCommand::Quit);
                                std::process::exit(0);
                            }
                        });
                    }
                    _ => {}
                }
            }
        }));
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([680.0, 412.0])
            .with_resizable(false)
            .with_visible(!start_hidden)
            .with_icon(viewport_icon),
        ..Default::default()
    };

    let hwnd_setup = Arc::clone(&hwnd_holder);
    eframe::run_native(
        "TransFile",
        options,
        Box::new(move |cc| {
            apply_vercel_style(&cc.egui_ctx);
            if let Ok(mut guard) = egui_ctx_holder.lock() {
                *guard = Some(cc.egui_ctx.clone());
            }
            if let Ok(wh) = cc.window_handle() {
                if let RawWindowHandle::Win32(h) = wh.as_raw() {
                    let hwnd = h.hwnd.get() as HWND;
                    hwnd_setup.store(hwnd as isize, Ordering::SeqCst);
                    apply_dark_titlebar(hwnd);
                }
            }

            let hosts = collect_candidate_ips();
            let payload = PairPayload {
                v: 1,
                name: hostname.clone(),
                hosts: hosts.clone(),
                port: config.port,
                token: config.token.clone(),
            };
            let qr_json = serde_json::to_string(&payload).unwrap_or_default();
            let qr_tex = cc.egui_ctx.load_texture(
                "pair_qr",
                build_qr_image(&qr_json),
                TextureOptions::NEAREST,
            );
            let logo_rgba = create_monochrome_badge_rgba(48);
            let logo_tex = cc.egui_ctx.load_texture(
                "logo_mono",
                ColorImage::from_rgba_unmultiplied([48, 48], &logo_rgba),
                TextureOptions::LINEAR,
            );

            Ok(Box::new(TransFileGui {
                _tray: tray,
                config,
                hosts,
                image_as_bitmap,
                last_activity,
                outbox,
                hwnd_holder: hwnd_setup,
                cmd_tx,
                cmd_rx,
                qr_tex,
                logo_tex,
                staged: Vec::new(),
                thumbs: HashMap::new(),
                checking_update: false,
                status_override: None,
                allow_exit: false,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}

fn apply_vercel_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::BLACK;
    visuals.window_fill = Color32::BLACK;
    visuals.extreme_bg_color = Color32::from_rgb(20, 20, 20);
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(20, 20, 20);
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(136, 136, 136));
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(22, 22, 22);
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(237, 237, 237));
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(36, 36, 36);
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.active.bg_fill = Color32::from_rgb(48, 48, 48);
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.selection.bg_fill = Color32::WHITE;
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::BLACK);
    ctx.set_visuals(visuals);
}

struct TransFileGui {
    _tray: TrayIcon,
    config: Arc<AppConfig>,
    hosts: Vec<String>,
    image_as_bitmap: Arc<AtomicBool>,
    last_activity: Arc<Mutex<String>>,
    outbox: Arc<Mutex<Vec<OutboxItem>>>,
    hwnd_holder: Arc<AtomicIsize>,
    cmd_tx: Sender<AppCommand>,
    cmd_rx: Receiver<AppCommand>,
    qr_tex: TextureHandle,
    logo_tex: TextureHandle,
    staged: Vec<StagedFile>,
    thumbs: HashMap<PathBuf, TextureHandle>,
    checking_update: bool,
    status_override: Option<String>,
    allow_exit: bool,
}

impl TransFileGui {
    fn open_file_picker(&self, ctx: &egui::Context) {
        let tx = self.cmd_tx.clone();
        let ctx_clone = ctx.clone();
        std::thread::spawn(move || {
            if let Some(paths) = rfd::FileDialog::new().pick_files() {
                let _ = tx.send(AppCommand::StagedPicked(paths));
                ctx_clone.request_repaint();
            }
        });
    }

    fn stage_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        for p in paths {
            if !p.is_file() || self.staged.iter().any(|s| s.path == p) {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            let is_image = storage::is_supported_raster_image(&p);
            if is_image && !self.thumbs.contains_key(&p) {
                let tx = self.cmd_tx.clone();
                let ctx_clone = ctx.clone();
                let path_clone = p.clone();
                std::thread::spawn(move || {
                    if let Ok(img) = image::open(&path_clone) {
                        let thumb = img.thumbnail(144, 144);
                        let (w, h) = thumb.dimensions();
                        let rgba = thumb.to_rgba8();
                        let color_img =
                            ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                        let _ = tx.send(AppCommand::ThumbReady(path_clone, color_img));
                        ctx_clone.request_repaint();
                    }
                });
            }
            self.staged.push(StagedFile {
                path: p,
                name,
                is_image,
            });
        }
    }

    fn send_staged_to_phone(&mut self) {
        if self.staged.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = self.staged.iter().map(|s| s.path.clone()).collect();
        let added = queue_files_to_outbox(&self.outbox, &paths);
        self.staged.clear();
        if added > 0 {
            self.status_override = Some(format!("Ready for phone · {added}"));
        }
    }

    fn trigger_update(&mut self, ctx: egui::Context) {
        if self.checking_update {
            return;
        }
        self.checking_update = true;
        self.status_override = Some("Checking update...".into());
        let cfg = (*self.config).clone();
        let tx = self.cmd_tx.clone();
        std::thread::spawn(move || {
            match updater::check_and_apply(&cfg) {
                Ok(UpdateOutcome::UpToDate(v)) => {
                    let _ = tx.send(AppCommand::UpdateFinished(format!("Up to date · {v}")));
                }
                Ok(UpdateOutcome::OpenedBrowser(msg)) => {
                    let _ = tx.send(AppCommand::UpdateFinished(msg));
                }
                Ok(UpdateOutcome::Restarting) => {
                    let _ = tx.send(AppCommand::Quit);
                }
                Err(e) => {
                    let _ = tx.send(AppCommand::UpdateFinished(format!("Error · {e}")));
                }
            }
            ctx.request_repaint();
        });
    }

    fn process_commands(&mut self, ctx: &egui::Context) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            match cmd {
                AppCommand::ShowWindow => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppCommand::OpenFolder => {
                    let _ = self.config.ensure_dirs();
                    let _ = open::that(&self.config.save_dir);
                }
                AppCommand::CheckUpdate => {
                    self.trigger_update(ctx.clone());
                }
                AppCommand::UpdateFinished(msg) => {
                    self.checking_update = false;
                    self.status_override = Some(msg);
                }
                AppCommand::StagedPicked(paths) => {
                    self.stage_paths(ctx, paths);
                }
                AppCommand::ThumbReady(path, color_img) => {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", path.display()),
                        color_img,
                        TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(path, tex);
                }
                AppCommand::Quit => {
                    self.allow_exit = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

impl eframe::App for TransFileGui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_commands(ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            let raw = self.hwnd_holder.load(Ordering::SeqCst);
            if raw != 0 {
                unsafe {
                    ShowWindow(raw as HWND, SW_HIDE);
                }
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }

        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            let paths: Vec<PathBuf> = dropped.into_iter().filter_map(|f| f.path).collect();
            self.stage_paths(ctx, paths);
        }

        let primary_host = self
            .hosts
            .first()
            .cloned()
            .unwrap_or_else(|| "127.0.0.1".into());
        let addr_label = format!("{primary_host}:{}", self.config.port);

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::BLACK).inner_margin(22.0))
            .show(ctx, |ui| {
                // Top bar
                ui.horizontal(|ui| {
                    ui.image((self.logo_tex.id(), Vec2::splat(26.0)));
                    ui.add_space(6.0);

                    let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().circle_filled(
                        dot_rect.center(),
                        3.5,
                        Color32::from_rgb(34, 197, 94),
                    );
                    ui.label(
                        RichText::new(&addr_label)
                            .size(13.0)
                            .color(Color32::from_rgb(161, 161, 170)),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let upd_label = if self.checking_update {
                            "Checking..."
                        } else {
                            "Update"
                        };
                        let upd_btn = egui::Button::new(
                            RichText::new(upd_label)
                                .size(12.0)
                                .color(Color32::from_rgb(237, 237, 237)),
                        )
                        .fill(Color32::from_rgb(22, 22, 22))
                        .rounding(Rounding::same(8.0))
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(68.0, 30.0));

                        if ui.add_enabled(!self.checking_update, upd_btn).clicked() {
                            self.trigger_update(ctx.clone());
                        }
                    });
                });

                ui.add_space(18.0);

                let total_w = ui.available_width();
                let left_w = 224.0_f32;
                let right_w = (total_w - left_w - 20.0).max(240.0);

                ui.horizontal(|ui| {
                    // Left column: QR + Copy URL/Token + Phone files/Web UI
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, 320.0),
                        Layout::top_down(Align::Center),
                        |ui| {
                            egui::Frame::none()
                                .fill(Color32::WHITE)
                                .rounding(Rounding::same(12.0))
                                .inner_margin(8.0)
                                .show(ui, |ui| {
                                    ui.image((self.qr_tex.id(), Vec2::splat(176.0)));
                                });

                            ui.add_space(10.0);

                            let half_left = (left_w - 8.0) * 0.5;
                            ui.horizontal(|ui| {
                                let copy_url_btn = egui::Button::new(
                                    RichText::new("Copy URL")
                                        .size(12.0)
                                        .color(Color32::from_rgb(212, 212, 216)),
                                )
                                .fill(Color32::from_rgb(20, 20, 20))
                                .rounding(Rounding::same(8.0))
                                .stroke(Stroke::NONE)
                                .min_size(Vec2::new(half_left, 34.0));
                                if ui.add(copy_url_btn).clicked() {
                                    let url = format!("http://{addr_label}");
                                    let _ = clipboard::set_text(&url);
                                    self.status_override = Some("Copied URL".into());
                                }

                                ui.add_space(8.0);

                                let copy_tok_btn = egui::Button::new(
                                    RichText::new("Copy token")
                                        .size(12.0)
                                        .color(Color32::from_rgb(212, 212, 216)),
                                )
                                .fill(Color32::from_rgb(20, 20, 20))
                                .rounding(Rounding::same(8.0))
                                .stroke(Stroke::NONE)
                                .min_size(Vec2::new(half_left, 34.0));
                                if ui.add(copy_tok_btn).clicked() {
                                    let _ = clipboard::set_text(&self.config.token);
                                    self.status_override = Some("Copied token".into());
                                }
                            });

                            ui.add_space(8.0);

                            ui.horizontal(|ui| {
                                let folder_btn = egui::Button::new(
                                    RichText::new("Phone files")
                                        .size(12.0)
                                        .color(Color32::from_rgb(237, 237, 237)),
                                )
                                .fill(Color32::from_rgb(22, 22, 22))
                                .rounding(Rounding::same(8.0))
                                .stroke(Stroke::NONE)
                                .min_size(Vec2::new(half_left, 34.0));
                                if ui.add(folder_btn).clicked() {
                                    let _ = self.config.ensure_dirs();
                                    let _ = open::that(&self.config.save_dir);
                                }

                                ui.add_space(8.0);

                                let web_btn = egui::Button::new(
                                    RichText::new("Web UI")
                                        .size(12.0)
                                        .color(Color32::from_rgb(237, 237, 237)),
                                )
                                .fill(Color32::from_rgb(22, 22, 22))
                                .rounding(Rounding::same(8.0))
                                .stroke(Stroke::NONE)
                                .min_size(Vec2::new(half_left, 34.0));
                                if ui.add(web_btn).clicked() {
                                    let _ = open::that(format!("http://127.0.0.1:{}/", self.config.port));
                                }
                            });
                        },
                    );

                    ui.add_space(20.0);

                    // Right column: Drop/Grid preview -> Send to phone -> Paste as image + status
                    ui.allocate_ui_with_layout(
                        Vec2::new(right_w, 320.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            let is_hovering_drop = ctx.input(|i| !i.raw.hovered_files.is_empty());

                            if self.staged.is_empty() {
                                let drop_bg = if is_hovering_drop {
                                    Color32::from_rgb(28, 28, 28)
                                } else {
                                    Color32::from_rgb(17, 17, 17)
                                };
                                let (drop_rect, drop_resp) = ui.allocate_exact_size(
                                    Vec2::new(right_w, 184.0),
                                    Sense::click(),
                                );
                                ui.painter().rect_filled(
                                    drop_rect,
                                    Rounding::same(12.0),
                                    drop_bg,
                                );

                                let center = drop_rect.center();
                                let plus_c = egui::pos2(center.x, center.y - 14.0);
                                ui.painter().circle_filled(
                                    plus_c,
                                    19.0,
                                    Color32::from_rgb(28, 28, 28),
                                );
                                ui.painter().line_segment(
                                    [egui::pos2(plus_c.x - 7.0, plus_c.y), egui::pos2(plus_c.x + 7.0, plus_c.y)],
                                    Stroke::new(2.0_f32, Color32::WHITE),
                                );
                                ui.painter().line_segment(
                                    [egui::pos2(plus_c.x, plus_c.y - 7.0), egui::pos2(plus_c.x, plus_c.y + 7.0)],
                                    Stroke::new(2.0_f32, Color32::WHITE),
                                );
                                ui.painter().text(
                                    egui::pos2(center.x, center.y + 20.0),
                                    egui::Align2::CENTER_CENTER,
                                    "Drop files or click to select",
                                    egui::FontId::proportional(12.5),
                                    Color32::from_rgb(161, 161, 170),
                                );

                                if drop_resp.clicked() {
                                    self.open_file_picker(ctx);
                                }
                            } else {
                                // 4-column thumbnail grid inside #111111 container
                                let mut remove_idx: Option<usize> = None;
                                let mut add_clicked = false;
                                let cols = 4usize;
                                let gap = 8.0_f32;
                                let inner_w = right_w - 20.0;
                                let tile_sz = ((inner_w - gap * (cols as f32 - 1.0)) / cols as f32)
                                    .floor()
                                    .max(48.0);

                                egui::Frame::none()
                                    .fill(Color32::from_rgb(17, 17, 17))
                                    .rounding(Rounding::same(12.0))
                                    .inner_margin(10.0)
                                    .show(ui, |ui| {
                                        egui::ScrollArea::vertical()
                                            .max_height(164.0)
                                            .min_scrolled_height(164.0)
                                            .show(ui, |ui| {
                                                let total_tiles = self.staged.len() + 1;
                                                let rows = (total_tiles + cols - 1) / cols;
                                                for r in 0..rows {
                                                    ui.horizontal(|ui| {
                                                        for c in 0..cols {
                                                            let idx = r * cols + c;
                                                            if idx >= total_tiles {
                                                                break;
                                                            }
                                                            if c > 0 {
                                                                ui.add_space(gap);
                                                            }
                                                            if idx == self.staged.len() {
                                                                // '+' Add more tile
                                                                let (rect, resp) = ui.allocate_exact_size(
                                                                    Vec2::splat(tile_sz),
                                                                    Sense::click(),
                                                                );
                                                                ui.painter().rect_filled(
                                                                    rect,
                                                                    Rounding::same(8.0),
                                                                    Color32::from_rgb(24, 24, 24),
                                                                );
                                                                let ctr = rect.center();
                                                                ui.painter().line_segment(
                                                                    [egui::pos2(ctr.x - 6.0, ctr.y), egui::pos2(ctr.x + 6.0, ctr.y)],
                                                                    Stroke::new(1.8_f32, Color32::from_rgb(161, 161, 170)),
                                                                );
                                                                ui.painter().line_segment(
                                                                    [egui::pos2(ctr.x, ctr.y - 6.0), egui::pos2(ctr.x, ctr.y + 6.0)],
                                                                    Stroke::new(1.8_f32, Color32::from_rgb(161, 161, 170)),
                                                                );
                                                                if resp.clicked() {
                                                                    add_clicked = true;
                                                                }
                                                            } else {
                                                                let item = &self.staged[idx];
                                                                let (rect, _) = ui.allocate_exact_size(
                                                                    Vec2::splat(tile_sz),
                                                                    Sense::hover(),
                                                                );
                                                                ui.painter().rect_filled(
                                                                    rect,
                                                                    Rounding::same(8.0),
                                                                    Color32::from_rgb(26, 26, 26),
                                                                );

                                                                if item.is_image {
                                                                    if let Some(tex) = self.thumbs.get(&item.path) {
                                                                        ui.painter().image(
                                                                            tex.id(),
                                                                            rect.shrink(2.0),
                                                                            egui::Rect::from_min_max(
                                                                                egui::pos2(0.0, 0.0),
                                                                                egui::pos2(1.0, 1.0),
                                                                            ),
                                                                            Color32::WHITE,
                                                                        );
                                                                    }
                                                                } else {
                                                                    // File icon + short name
                                                                    let ctr = rect.center();
                                                                    ui.painter().rect_stroke(
                                                                        egui::Rect::from_center_size(
                                                                            egui::pos2(ctr.x, ctr.y - 8.0),
                                                                            Vec2::new(18.0, 22.0),
                                                                        ),
                                                                        Rounding::same(3.0),
                                                                        Stroke::new(1.5_f32, Color32::from_rgb(161, 161, 170)),
                                                                    );
                                                                    let short: String = item.name.chars().take(10).collect();
                                                                    ui.painter().text(
                                                                        egui::pos2(ctr.x, rect.bottom() - 12.0),
                                                                        egui::Align2::CENTER_CENTER,
                                                                        short,
                                                                        egui::FontId::proportional(10.0),
                                                                        Color32::from_rgb(212, 212, 216),
                                                                    );
                                                                }

                                                                // Top-right 'x' remove badge
                                                                let rm_center = egui::pos2(rect.right() - 10.0, rect.top() + 10.0);
                                                                let rm_rect = egui::Rect::from_center_size(
                                                                    rm_center,
                                                                    Vec2::splat(16.0),
                                                                );
                                                                let rm_resp = ui.interact(
                                                                    rm_rect,
                                                                    ui.id().with(("rm", idx)),
                                                                    Sense::click(),
                                                                );
                                                                ui.painter().circle_filled(
                                                                    rm_center,
                                                                    8.0,
                                                                    Color32::from_rgba_unmultiplied(0, 0, 0, 200),
                                                                );
                                                                ui.painter().text(
                                                                    rm_center,
                                                                    egui::Align2::CENTER_CENTER,
                                                                    "×",
                                                                    egui::FontId::proportional(11.0),
                                                                    Color32::WHITE,
                                                                );
                                                                if rm_resp.clicked() {
                                                                    remove_idx = Some(idx);
                                                                }
                                                            }
                                                        }
                                                    });
                                                    ui.add_space(gap);
                                                }
                                            });
                                    });

                                if let Some(idx) = remove_idx {
                                    self.staged.remove(idx);
                                }
                                if add_clicked {
                                    self.open_file_picker(ctx);
                                }
                            }

                            ui.add_space(10.0);

                            // Prominent Send to phone button
                            let has_staged = !self.staged.is_empty();
                            let outbox_count = self.outbox.lock().map(|g| g.len()).unwrap_or(0);
                            let send_w = if outbox_count > 0 {
                                right_w - 78.0
                            } else {
                                right_w
                            };

                            ui.horizontal(|ui| {
                                let (bg, fg) = if has_staged {
                                    (Color32::WHITE, Color32::BLACK)
                                } else {
                                    (Color32::from_rgb(28, 28, 28), Color32::from_rgb(82, 82, 91))
                                };
                                let label = if has_staged {
                                    format!("Send to phone ({})", self.staged.len())
                                } else {
                                    "Send to phone".to_string()
                                };
                                let send_btn = egui::Button::new(
                                    RichText::new(label).size(13.5).strong().color(fg),
                                )
                                .fill(bg)
                                .rounding(Rounding::same(9.0))
                                .stroke(Stroke::NONE)
                                .min_size(Vec2::new(send_w, 40.0));

                                if ui.add_enabled(has_staged, send_btn).clicked() {
                                    self.send_staged_to_phone();
                                }

                                if outbox_count > 0 {
                                    ui.add_space(8.0);
                                    let clear_btn = egui::Button::new(
                                        RichText::new("Clear")
                                            .size(12.5)
                                            .color(Color32::from_rgb(161, 161, 170)),
                                    )
                                    .fill(Color32::from_rgb(22, 22, 22))
                                    .rounding(Rounding::same(9.0))
                                    .stroke(Stroke::NONE)
                                    .min_size(Vec2::new(70.0, 40.0));
                                    if ui.add(clear_btn).clicked() {
                                        if let Ok(mut g) = self.outbox.lock() {
                                            g.clear();
                                        }
                                        self.status_override = Some("Cleared queue".into());
                                    }
                                }
                            });

                            ui.add_space(12.0);

                            let mut as_bitmap = self.image_as_bitmap.load(Ordering::Relaxed);
                            if ui
                                .checkbox(
                                    &mut as_bitmap,
                                    RichText::new("Paste as image")
                                        .size(13.0)
                                        .color(Color32::from_rgb(161, 161, 170)),
                                )
                                .changed()
                            {
                                self.image_as_bitmap.store(as_bitmap, Ordering::Relaxed);
                                let mut updated = (*self.config).clone();
                                updated.image_clipboard_mode = if as_bitmap {
                                    ImageClipboardMode::Bitmap
                                } else {
                                    ImageClipboardMode::File
                                };
                                let _ = updated.save();
                            }

                            ui.add_space(4.0);

                            let footer_text = if outbox_count > 0 {
                                format!("Waiting for phone · {outbox_count} queued")
                            } else {
                                self.status_override
                                    .clone()
                                    .or_else(|| self.last_activity.lock().ok().map(|g| g.clone()))
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| format!("v{} · Ready", env!("CARGO_PKG_VERSION")))
                            };

                            ui.label(
                                RichText::new(footer_text)
                                    .size(12.0)
                                    .color(Color32::from_rgb(113, 113, 122)),
                            );
                        },
                    );
                });
            });
    }
}

fn queue_files_to_outbox(outbox: &Arc<Mutex<Vec<OutboxItem>>>, paths: &[PathBuf]) -> usize {
    let mut added = 0usize;
    let Ok(mut guard) = outbox.lock() else {
        return 0;
    };
    for p in paths {
        if !p.is_file() {
            continue;
        }
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let id: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(12)
            .map(char::from)
            .collect();
        guard.push(OutboxItem {
            id,
            name,
            size,
            is_text: false,
            text: None,
            path: Some(p.clone()),
        });
        added += 1;
    }
    added
}
