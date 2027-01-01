#![windows_subsystem = "windows"]
mod backend;
mod config;
mod core;
mod mount;
mod signin;
mod startup;
mod state;
mod transfers;
mod tray;
mod ui;
mod webdav;

use eframe::egui;
use std::sync::{Arc, Mutex};

fn main() -> eframe::Result {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("async runtime");
    let handle = rt.handle().clone();
    let shared: state::Shared = Arc::new(Mutex::new(state::Ui::default()));
    let hidden = std::env::args().any(|a| a == "--hidden");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).expect("icon"))).with_inner_size([760.0, 500.0]).with_min_inner_size([620.0, 400.0]).with_decorations(false).with_drag_and_drop(true).with_visible(!hidden),
        centered: true,
        ..Default::default()
    };
    let r = eframe::run_native(
        "PxDrive",
        options,
        Box::new(move |cc| {
            ui::style(&cc.egui_ctx);
            let b = backend::Backend::new(handle, shared.clone(), cc.egui_ctx.clone());
            let tray = tray::build(&cc.egui_ctx);
            Ok(Box::new(ui::App::new(b, shared, tray)))
        }),
    );
    drop(rt);
    r
}
