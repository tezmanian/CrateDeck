// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 CrateDeck contributors
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, either version 3 of the License, or (at your option) any later
// version. It is distributed WITHOUT ANY WARRANTY; see the LICENSE file.

//! CrateDeck – cross-platform DJ software.
//!
//! Usage:
//! ```text
//! cratedeck                       start normally
//! cratedeck --screenshot out.png  start with demo content, render ~120 frames,
//!                                save a screenshot and exit
//! ```

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod ai_stems;
mod airplay_app;
mod app;
mod automix;
mod beatmatch;
mod broadcast;
mod broadcast_app;
mod config;
mod control;
mod controller;
mod covers;
mod crash;
mod demo;
mod drives;
mod file_state;
mod grid_edit;
mod hid_app;
mod i18n_en;
mod key_shift;
mod library_io;
mod library_ops;
mod library_windows;
mod link;
mod live_input;
mod mcp;
mod mcp_tools;
mod midi_clock;
mod midi_targets;
mod migrate;
mod mix_link;
mod mixxx_host;
mod mixxx_update;
mod netspeakers;
mod pads;
mod playhead;
mod preview_player;
mod rt_timing;
mod sample_rec;
mod sampler;
mod sampler_banks;
mod samples;
mod sandbox_app;
mod selection;
mod shortcuts;
mod stems_cache;
mod tag_editor;
mod ui;
mod upnp_app;
mod workers;

use std::path::PathBuf;
use std::sync::Mutex;

use eframe::egui;
use tracing_subscriber::prelude::*;

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "info,wgpu_core=warn,wgpu_hal=warn,naga=warn,eframe=warn,egui_wgpu=warn",
        )
    });
    let dir = config::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::File::create(dir.join(format!("{}.log", config::APP_ID))).ok();
    let stderr_layer = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(stderr_layer);
    match file {
        Some(f) => {
            let file_layer = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(Mutex::new(f));
            let _ = registry.with(file_layer).try_init();
        }
        None => {
            let _ = registry.try_init();
        }
    }
}

fn parse_args() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    let mut shot = None;
    while let Some(a) = args.next() {
        if a == "--screenshot" {
            shot = args.next().map(PathBuf::from);
        } else if let Some(p) = a.strip_prefix("--screenshot=") {
            shot = Some(PathBuf::from(p));
        }
    }
    shot
}

/// Window/taskbar icon (all systems), from the embedded 256 px PNG.
fn app_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!(
        "../assets/branding/png/cratedeck-icon-256.png"
    ))
    .unwrap_or_default()
}

fn options(screenshot: bool, renderer: eframe::Renderer) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(config::APP_NAME)
        .with_icon(std::sync::Arc::new(app_icon()))
        .with_inner_size([1600.0, 1000.0])
        .with_min_inner_size([1100.0, 720.0])
        .with_drag_and_drop(true);
    if screenshot {
        // Don't steal focus from whatever the person is doing.
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }

    let mut opts = eframe::NativeOptions {
        viewport,
        renderer,
        vsync: true,
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    if screenshot {
        opts.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_activate_ignoring_other_apps(false);
        }));
    }
    // Strict VSync (FIFO): one frame per display refresh, presented in order.
    opts.wgpu_options.present_mode = eframe::wgpu::PresentMode::Fifo;
    opts.wgpu_options.desired_maximum_frame_latency = Some(2);
    opts
}

fn run(screenshot: Option<PathBuf>, renderer: eframe::Renderer) -> eframe::Result {
    let shot = screenshot.clone();
    eframe::run_native(
        config::APP_NAME,
        options(shot.is_some(), renderer),
        Box::new(move |cc| Ok(Box::new(app::CrateDeckApp::new(cc, screenshot)))),
    )
}

fn main() {
    // `cratedeck --mcp-stdio [--port N]`: stdio ↔ HTTP bridge to the running
    // app for MCP clients that start a local program. No window, no logging
    // on stdout (stdout carries the protocol).
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--mcp-stdio") {
        let _ = migrate::run();
        let port = args
            .iter()
            .position(|a| a == "--port")
            .and_then(|i| args.get(i + 1))
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| config::AppConfig::load().mcp_port);
        mcp::run_stdio_bridge(port);
        return;
    }
    let migrated = migrate::run();
    crash::check_previous_run();
    init_logging();
    crash::install_hook();
    let screenshot = parse_args();
    if screenshot.is_some() {
        crash::disable_marker();
    }
    tracing::info!("{} {} startet", config::APP_NAME, env!("CARGO_PKG_VERSION"));
    migrate::log(&migrated);
    // Renderer choice: on Windows the OpenGL path presents frames evenly at
    // the display refresh (measured: 16.7 ms, max 17 ms), while wgpu's Vulkan
    // path showed irregular presentation (up to 53 ms) that made the scrolling
    // waveforms stutter. Elsewhere wgpu is the default. CRATEDECK_RENDERER=
    // wgpu|gl overrides; the other renderer is the fallback.
    let prefer_gl = match std::env::var("CRATEDECK_RENDERER").ok().as_deref() {
        Some("wgpu") => false,
        Some("gl") | Some("glow") | Some("opengl") => true,
        _ => cfg!(target_os = "windows"),
    };
    let (first, second) = if prefer_gl {
        (eframe::Renderer::Glow, eframe::Renderer::Wgpu)
    } else {
        (eframe::Renderer::Wgpu, eframe::Renderer::Glow)
    };
    if let Err(e) = run(screenshot.clone(), first) {
        tracing::warn!("Renderer {first:?} nicht verfügbar ({e}), versuche {second:?}");
        if let Err(e) = run(screenshot, second) {
            tracing::error!("Fenster konnte nicht geöffnet werden: {e}");
            std::process::exit(1);
        }
    }
}
