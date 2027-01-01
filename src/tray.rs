//! Tray icon: left click opens the window, right click shows Open / Quit.
use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Set when the user really wants to leave (tray "Quit" or Settings "Quit"), so the close button hiding to the tray is skipped.
pub static QUIT: AtomicBool = AtomicBool::new(false);

pub fn show(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

pub fn quit(ctx: &egui::Context) {
    QUIT.store(true, Ordering::SeqCst);
    // Let deletes that are still on their way reach Telegram (10 seconds at most).
    for _ in 0..100 {
        if !crate::core::delq::BUSY.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    ctx.request_repaint();
}

pub fn build(ctx: &egui::Context) -> Option<TrayIcon> {
    let data = eframe::icon_data::from_png_bytes(include_bytes!("../assets/tray.png")).ok()?;
    let icon = Icon::from_rgba(data.rgba, data.width, data.height).ok()?;
    let menu = Menu::new();
    let open = MenuItem::with_id("open", "Open PxDrive", true, None);
    let quit_item = MenuItem::with_id("quit", "Quit PxDrive", true, None);
    menu.append_items(&[&open, &quit_item]).ok()?;
    let tray = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_tooltip("PxDrive").with_icon(icon).build().ok()?;
    let c = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            show(&c);
        }
    }));
    let c = ctx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| match e.id.0.as_str() {
        "open" => show(&c),
        "quit" => quit(&c),
        _ => {}
    })));
    Some(tray)
}
