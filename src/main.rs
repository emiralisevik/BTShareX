#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! BTShareX - Better ShareX.
//! Copyright (C) 2026 Emir Ali Sevik. Based on ShareX (https://github.com/ShareX/ShareX),
//! Copyright (C) 2007-2026 ShareX Team. Licensed under the GNU GPL v3 or later with an
//! additional attribution term (see LICENSE).

mod app;
mod update;
mod audio;
mod capture;
mod codec;
mod config;
mod editor;
mod effects;
mod history;
mod hotkeys;
mod i18n;
mod icon;
mod lottie;
mod mfenc;
mod namepattern;
mod ocr;
mod paths;
mod platform;
mod record;
mod setup;
mod stickers;
mod tools;
mod tray;
mod upload;

use std::time::{Duration, Instant};

fn main() {
    let boot = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Warm start: another instance is already running (usually in the tray).
    // Hand over the arguments and exit immediately — the running instance reacts instantly.
    // installer / uninstaller modes (setup.exe runs the extracted copy with --setup)
    if args.first().map(|a| a == "--setup").unwrap_or(false) {
        platform::init_dpi_awareness();
        config::log::install_bridge();
        std::panic::set_hook(Box::new(|info| config::log::error(&format!("PANIC (setup): {info}"))));
        if std::env::var_os("WGPU_BACKEND").is_none() {
            std::env::set_var("WGPU_BACKEND", "vulkan");
        }
        setup::run(std::env::current_exe().unwrap_or_default());
        return;
    }
    if args.first().map(|a| a == "--uninstall").unwrap_or(false) {
        setup::uninstall();
        return;
    }
    let relaunch = args.iter().any(|a| a.starts_with("--renderer="));
    let mut first_instance = platform::acquire_single_instance();
    if !first_instance && relaunch {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(100));
            if platform::acquire_single_instance() {
                first_instance = true;
                break;
            }
        }
    }
    if !first_instance {
        platform::send_to_running_instance(&args);
        return;
    }

    platform::init_dpi_awareness();
    config::log::install_bridge();
    std::panic::set_hook(Box::new(|info| {
        config::log::error(&format!("PANIC: {info}"));
    }));

    let cfg = config::Config::load(&paths::config_file());
    let silent = args.iter().any(|a| a.eq_ignore_ascii_case("-silent") || a.eq_ignore_ascii_case("/silent") || a.eq_ignore_ascii_case("-s"));
    let start_hidden = silent || cfg.general.start_minimized;
    let action_args: Vec<String> = args.iter().filter(|a| !a.eq_ignore_ascii_case("-silent") && !a.eq_ignore_ascii_case("/silent") && !a.eq_ignore_ascii_case("-s") && !a.starts_with("--renderer=")).cloned().collect();
    let forced = args.iter().find_map(|a| a.strip_prefix("--renderer=")).map(|s| s.to_ascii_lowercase());
    let start_hidden = start_hidden || !action_args.is_empty();

    let mut vb = egui::ViewportBuilder::default()
        .with_title("BTShareX")
        .with_app_id("BTShareX")
        .with_inner_size(cfg.ui.window_size)
        .with_min_inner_size([600.0, 420.0])
        .with_icon(app::theme::icon_data())
        .with_drag_and_drop(true);
    if start_hidden {
        // start off-screen and out of the taskbar: no flash when launched to the tray
        vb = vb.with_position([-12000.0, -12000.0]).with_inner_size([600.0, 420.0]).with_taskbar(false);
    } else if let Some(p) = cfg.ui.window_pos {
        vb = vb.with_position(p);
    }
    // Vulkan through wgpu by default; integrated GPU first so
    // laptops don't wake the discrete GPU. OpenGL is an automatic fallback.
    match forced.as_deref() {
        Some("dx12") => std::env::set_var("WGPU_BACKEND", "dx12"),
        Some("vulkan") => std::env::set_var("WGPU_BACKEND", "vulkan"),
        None if std::env::var_os("WGPU_BACKEND").is_none() => std::env::set_var("WGPU_BACKEND", "vulkan"),
        _ => {}
    }
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        std::env::set_var("WGPU_POWER_PREF", "low");
    }
    let first = match forced.as_deref() {
        Some("glow") | Some("opengl") => eframe::Renderer::Glow,
        Some(_) => eframe::Renderer::Wgpu,
        // Vulkan by default: OpenGL can present a blank window on hybrid-GPU laptops
        None if cfg.ui.renderer == config::Renderer::Glow => eframe::Renderer::Glow,
        None => eframe::Renderer::Wgpu,
    };
    // Watchdog: a broken GPU driver can hang device creation forever. If the UI is not up
    // within 6 s, restart on the next renderer (Vulkan -> OpenGL).
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    {
        let next = match (first, forced.as_deref()) {
            (eframe::Renderer::Wgpu, Some("dx12")) => Some("vulkan"),
            (eframe::Renderer::Wgpu, _) => Some("glow"),
            _ => None,
        };
        if let Some(next) = next {
            std::thread::spawn(move || {
                if matches!(ready_rx.recv_timeout(Duration::from_secs(6)), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
                    config::log::warn(&format!("UI did not start in time; restarting with --renderer={next}"));
                    if let Ok(exe) = std::env::current_exe() {
                        let mut a: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--renderer=")).collect();
                        a.push(format!("--renderer={next}"));
                        let _ = std::process::Command::new(exe).args(a).spawn();
                    }
                    std::process::exit(3);
                }
            });
        }
    }
    let mut last_err = String::new();
    for renderer in [first, if first == eframe::Renderer::Wgpu { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu }] {
        let options = eframe::NativeOptions {
            viewport: vb.clone(),
            renderer,
            vsync: cfg.ui.vsync,
            multisampling: 0,
            depth_buffer: 0,
            stencil_buffer: 0,
            hardware_acceleration: eframe::HardwareAcceleration::Preferred,
            persist_window: false,
            wgpu_options: app::theme::wgpu_options(),
            ..Default::default()
        };
        let (cfg2, args2) = (cfg.clone(), action_args.clone());
        let ready = ready_tx.clone();
        match eframe::run_native("BTShareX", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, cfg2, start_hidden, args2, boot, ready))))) {
            Ok(()) => return,
            Err(e) => {
                config::log::error(&format!("Renderer {renderer:?} failed: {e}"));
                last_err = e.to_string();
            }
        }
    }
    drop(ready_tx);
    rfd::MessageDialog::new().set_title("BTShareX").set_description(format!("BTShareX could not start its window.

{last_err}")).show();
}
