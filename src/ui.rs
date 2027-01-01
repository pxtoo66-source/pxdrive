//! The window. Looks like Ghost Hand: light side bar, dark navy cards, coral and green accents.
use crate::backend::Backend;
use crate::core::model;
use crate::mount;
use crate::state::{Kind, Shared};
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, UiBuilder, Vec2};
use std::sync::Arc;

// The "Night" palette of Ghost Hand.
const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
const SIDE: Color32 = hex(0xB8B9BE);
const SIDE_INK: Color32 = hex(0x262836);
const SIDE_PICK: Color32 = hex(0xFAFAFC);
const BG: Color32 = hex(0x222432);
const DEEP: Color32 = hex(0x1B1C28);
const PANEL: Color32 = hex(0x303246);
const PANEL_2: Color32 = hex(0x3A3C52);
const LINE: Color32 = hex(0x42445C);
const INK: Color32 = hex(0xF4F4F8);
const DIM: Color32 = hex(0xA6A8BE);
const WARM: Color32 = hex(0xF5AC78);
const CORAL: Color32 = hex(0xFF6B61);
const CORAL_CARD: Color32 = hex(0xCB453D);
const GREEN: Color32 = hex(0x4DB69D);
const GREEN_CARD: Color32 = hex(0x2C8672);
const GREY_CARD: Color32 = hex(0x444652);

const PAGES: [&str; 4] = ["Drive", "Files", "Transfers", "Settings"];
const SIDE_W: f32 = 140.0;

pub struct App {
    b: Arc<Backend>,
    ui: Shared,
    page: usize,
    // sign-in
    api_id: String,
    api_hash: String,
    phone: String,
    answer: String,
    // files
    folder: String,
    new_folder: String,
    confirm_delete: Option<i32>,
    // settings
    down_kb: String,
    up_kb: String,
    loaded_settings: bool,
    startup_on: bool,
    hide_frames: u8,
    _tray: Option<tray_icon::TrayIcon>,
}

pub fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.override_text_color = Some(INK);
    v.extreme_bg_color = DEEP;
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.inactive.bg_fill = PANEL_2;
    v.widgets.inactive.weak_bg_fill = PANEL_2;
    v.widgets.hovered.bg_fill = LINE;
    v.widgets.hovered.weak_bg_fill = LINE;
    v.widgets.active.bg_fill = LINE;
    v.widgets.active.weak_bg_fill = LINE;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(9);
        w.bg_stroke = Stroke::NONE;
    }
    v.selection.bg_fill = GREEN_CARD;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 5.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
    });
}

impl App {
    pub fn new(b: Arc<Backend>, ui: Shared, tray: Option<tray_icon::TrayIcon>) -> Self {
        let (api_id, folder) = {
            let c = b.cfg.lock().unwrap();
            (c.api_id.clone(), "/".to_string())
        };
        Self { b, ui, page: 0, api_id, api_hash: String::new(), phone: String::new(), answer: String::new(), folder, new_folder: String::new(), confirm_delete: None, down_kb: String::new(), up_kb: String::new(), loaded_settings: false, startup_on: crate::startup::is_on(), hide_frames: if std::env::args().any(|a| a == "--hidden") && tray.is_some() { 6 } else { 0 }, _tray: tray }
    }
}

fn card(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

fn title(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).size(14.0).color(GREEN).strong());
}

fn dim(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).size(12.0).color(DIM));
}

fn big_button(ui: &mut Ui, text: &str, fill: Color32) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(13.5).strong().color(Color32::WHITE)).fill(fill).corner_radius(CornerRadius::same(8)).min_size(Vec2::new(90.0, 28.0)))
}

fn small_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(12.5)).fill(PANEL_2).corner_radius(CornerRadius::same(8)))
}

fn human(n: u64) -> String {
    let n = n as f64;
    if n >= 1073741824.0 {
        format!("{:.2} GB", n / 1073741824.0)
    } else if n >= 1048576.0 {
        format!("{:.1} MB", n / 1048576.0)
    } else if n >= 1024.0 {
        format!("{:.0} KB", n / 1024.0)
    } else {
        format!("{n:.0} B")
    }
}

fn downloads_dir() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE").map(|p| std::path::PathBuf::from(p).join("Downloads")).unwrap_or_else(|| std::path::PathBuf::from("."))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Files dropped on the window go to the folder that is open.
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && self.b.drive().is_some() {
            self.b.upload(dropped, self.folder.clone());
            self.page = 2;
        }
        // Started with --hidden (Windows startup): keep the window hidden in the tray.
        if self.hide_frames > 0 {
            self.hide_frames -= 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.request_repaint();
        }
        // The X button hides the window to the tray when that option is on.
        if ctx.input(|i| i.viewport().close_requested()) && !crate::tray::QUIT.load(std::sync::atomic::Ordering::SeqCst) && self._tray.is_some() && self.b.cfg.lock().unwrap().close_to_tray {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        let (signed_in, busy) = {
            let u = self.ui.lock().unwrap();
            (u.signed_in, u.busy)
        };
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG)).show_inside(ui, |ui| {
            let all = ui.max_rect();
            let side = egui::Rect::from_min_size(all.min, Vec2::new(SIDE_W, all.height()));
            let main = egui::Rect::from_min_max(egui::pos2(side.right(), all.top()), all.max);
            // The top moves the window, like a title bar.
            let bar = egui::Rect::from_min_size(all.min, Vec2::new(all.width(), 44.0));
            if ui.interact(bar, ui.id().with("bar"), Sense::click_and_drag()).drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            ui.painter().rect_filled(side, CornerRadius::ZERO, SIDE);
            self.side(ui, side);
            let inside = main.shrink2(Vec2::new(14.0, 10.0));
            ui.scope_builder(UiBuilder::new().max_rect(inside), |ui| {
                self.top(ui, signed_in);
                ui.add_space(2.0);
                if !signed_in {
                    self.sign_in(ui, busy);
                } else {
                    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.page {
                        0 => self.drive_page(ui),
                        1 => self.files_page(ui),
                        2 => self.transfers_page(ui),
                        _ => self.settings_page(ui),
                    });
                }
            });
        });
        if busy || self.b.ui.lock().unwrap().transfers.iter().any(|t| t.state == "running") {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn on_exit(&mut self) {
        self.b.unmount();
    }
}

impl App {
    fn side(&mut self, ui: &mut Ui, side: egui::Rect) {
        let p = ui.painter().clone();
        p.circle_filled(egui::pos2(side.left() + 26.0, side.top() + 26.0), 13.0, SIDE_INK);
        p.text(egui::pos2(side.left() + 26.0, side.top() + 26.0), egui::Align2::CENTER_CENTER, "Px", FontId::proportional(11.0), SIDE);
        p.text(egui::pos2(side.left() + 46.0, side.top() + 26.0), egui::Align2::LEFT_CENTER, "PxDrive", FontId::proportional(15.0), SIDE_INK);
        let signed_in = self.ui.lock().unwrap().signed_in;
        for (i, name) in PAGES.iter().enumerate() {
            let r = egui::Rect::from_min_size(egui::pos2(side.left() + 8.0, side.top() + 60.0 + i as f32 * 34.0), Vec2::new(SIDE_W - 16.0, 30.0));
            let resp = ui.interact(r, ui.id().with(("page", i)), Sense::click());
            let on = self.page == i;
            if on {
                p.rect_filled(r, CornerRadius::same(8), SIDE_PICK);
            } else if resp.hovered() {
                p.rect_filled(r, CornerRadius::same(8), Color32::from_rgba_unmultiplied(255, 255, 255, 60));
            }
            p.text(egui::pos2(r.left() + 12.0, r.center().y), egui::Align2::LEFT_CENTER, name, FontId::proportional(13.5), SIDE_INK);
            if resp.clicked() && signed_in {
                self.page = i;
            }
        }
        let u = self.ui.lock().unwrap();
        let (txt, col) = match (&u.mounted, u.signed_in) {
            (Some(m), _) => (format!("Drive {m} is on"), GREEN_CARD),
            (None, true) => ("Drive is off".to_string(), SIDE_INK),
            _ => ("Not signed in".to_string(), SIDE_INK),
        };
        p.circle_filled(egui::pos2(side.left() + 16.0, side.bottom() - 22.0), 4.0, col);
        p.text(egui::pos2(side.left() + 28.0, side.bottom() - 22.0), egui::Align2::LEFT_CENTER, txt, FontId::proportional(12.0), SIDE_INK);
        if !u.me.is_empty() {
            p.text(egui::pos2(side.left() + 16.0, side.bottom() - 42.0), egui::Align2::LEFT_CENTER, &u.me, FontId::proportional(12.0), SIDE_INK);
        }
    }

    fn top(&mut self, ui: &mut Ui, signed_in: bool) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(if signed_in { PAGES[self.page] } else { "Welcome" }).size(19.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_button(ui, "  X  ").on_hover_text("Close (keeps running in the tray)").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if small_button(ui, "  _  ").on_hover_text("Minimize").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                let s = self.ui.lock().unwrap().status.clone();
                if !s.is_empty() {
                    ui.label(RichText::new(s).size(13.0).color(DIM));
                }
            });
        });
        let err = self.ui.lock().unwrap().error.clone();
        if !err.is_empty() {
            card(ui, CORAL_CARD, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(err).color(Color32::WHITE));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_button(ui, "Dismiss").clicked() {
                            self.ui.lock().unwrap().error.clear();
                        }
                    });
                });
            });
        }
    }

    // ---------- sign-in ----------

    fn sign_in(&mut self, ui: &mut Ui, busy: bool) {
        let has_key = self.b.has_key();
        let prompt = self.ui.lock().unwrap().prompt.clone();
        let login_error = self.ui.lock().unwrap().login_error.clone();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            card(ui, PANEL, |ui| {
                title(ui, "1. Your Telegram app key");
                dim(ui, "Telegram gives every app its own key. Open my.telegram.org, sign in, choose \"API development tools\" and create an app. Paste the two values here.");
                ui.horizontal(|ui| {
                    ui.label("api_id");
                    ui.add(egui::TextEdit::singleline(&mut self.api_id).desired_width(150.0));
                    ui.label("api_hash");
                    ui.add(egui::TextEdit::singleline(&mut self.api_hash).password(true).hint_text(if has_key { "saved (type to replace)" } else { "paste it here" }).desired_width(240.0));
                });
                ui.horizontal(|ui| {
                    if big_button(ui, "Save key", GREEN_CARD).clicked() {
                        self.b.save_key(&self.api_id, &self.api_hash);
                        self.api_hash.clear();
                    }
                    if small_button(ui, "Open my.telegram.org").clicked() {
                        let _ = std::process::Command::new("cmd").args(["/c", "start", "", "https://my.telegram.org/apps"]).spawn();
                    }
                    if has_key {
                        ui.label(RichText::new("Key saved on this PC (locked with your Windows login).").color(GREEN));
                    }
                });
            });
            ui.add_space(2.0);
            card(ui, PANEL, |ui| {
                title(ui, "2. Sign in with your phone");
                if !has_key {
                    dim(ui, "Save the key first.");
                    return;
                }
                match prompt.as_deref() {
                    Some(step) => {
                        let (label, hint) = match step {
                            "phone" => ("Phone number", "+33 6 12 34 56 78"),
                            "code" => ("Code Telegram sent you (in the Telegram app)", "12345"),
                            _ => ("Your two-step verification password", ""),
                        };
                        ui.label(label);
                        let r = ui.add(egui::TextEdit::singleline(&mut self.answer).password(step == "password").hint_text(hint).desired_width(240.0));
                        if !login_error.is_empty() {
                            ui.label(RichText::new(&login_error).color(CORAL));
                        }
                        ui.horizontal(|ui| {
                            let go = big_button(ui, "Continue", GREEN_CARD).clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                            if go && !self.answer.trim().is_empty() {
                                self.b.answer(std::mem::take(&mut self.answer));
                            }
                            if big_button(ui, "Cancel", GREY_CARD).clicked() {
                                self.b.cancel_sign_in();
                            }
                        });
                    }
                    None => {
                        ui.label("Phone number");
                        ui.add(egui::TextEdit::singleline(&mut self.phone).hint_text("+33 6 12 34 56 78").desired_width(240.0));
                        if !login_error.is_empty() {
                            ui.label(RichText::new(&login_error).color(CORAL));
                        }
                        ui.add_enabled_ui(!busy && !self.phone.trim().is_empty(), |ui| {
                            if big_button(ui, "Send me a code", GREEN_CARD).clicked() {
                                self.b.sign_in(self.phone.trim().to_string());
                            }
                        });
                        dim(ui, "PxDrive makes one private channel called \"PxDrive Storage\" in your Telegram. Your files live there.");
                    }
                }
            });
        });
    }

    // ---------- pages ----------

    fn drive_page(&mut self, ui: &mut Ui) {
        let (mounted, note, rclone, winfsp) = {
            let u = self.ui.lock().unwrap();
            (u.mounted.clone(), u.mount_note.clone(), u.rclone_found, u.winfsp_found)
        };
        let mode = self.b.cfg.lock().unwrap().mode.clone();
        card(ui, if mounted.is_some() { GREEN_CARD } else { PANEL }, |ui| {
            ui.label(RichText::new(match &mounted {
                Some(m) => format!("Drive {m} is in Explorer"),
                None => "Your Telegram as a drive".to_string(),
            }).size(17.0).strong().color(Color32::WHITE));
            ui.label(RichText::new(if mounted.is_some() { note.clone() } else { "Press Mount and a new disk appears in This PC. Files you put in it go to Telegram.".to_string() }).color(Color32::from_rgb(235, 240, 240)));
            ui.horizontal(|ui| {
                if mounted.is_none() {
                    if big_button(ui, "Mount drive", GREEN).clicked() {
                        self.b.mount();
                    }
                } else {
                    if big_button(ui, "Open in Explorer", GREY_CARD).clicked() {
                        let _ = std::process::Command::new("explorer").arg(mounted.clone().unwrap_or_default() + "\\").spawn();
                    }
                    if big_button(ui, "Unmount", CORAL_CARD).clicked() {
                        self.b.unmount();
                    }
                }
            });
        });
        if mode == "rclone" && (!rclone || !winfsp) {
            card(ui, PANEL, |ui| {
                title(ui, "Two small helpers for the fast drive (PxDrive sets them up by itself)");
                ui.horizontal(|ui| {
                    ui.label(if winfsp { "WinFsp: installed" } else { "WinFsp: not installed" });
                    if (!winfsp || !rclone) && small_button(ui, "Install now").clicked() {
                        self.b.setup_tools();
                    }
                    if small_button(ui, "Check again").clicked() {
                        self.b.look_for_tools();
                    }
                });
                dim(ui, "WinFsp is the Windows driver that makes real drive letters. rclone is the program that connects it to PxDrive. If setup failed, press Install now.");
            });
        }
        let log = self.ui.lock().unwrap().log.clone();
        card(ui, PANEL, |ui| {
            title(ui, "Activity");
            if log.is_empty() {
                dim(ui, "Nothing yet.");
            }
            for l in log.iter().rev().take(12) {
                ui.label(RichText::new(l).size(12.5).color(DIM));
            }
        });
    }

    fn files_page(&mut self, ui: &mut Ui) {
        let (files, folders) = {
            let u = self.ui.lock().unwrap();
            (u.files.clone(), u.folders.clone())
        };
        ui.horizontal_wrapped(|ui| {
            if small_button(ui, "Upload files").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_files() {
                    self.b.upload(p, self.folder.clone());
                    self.page = 2;
                }
            }
            if small_button(ui, "Upload folder").clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.b.upload_folder_tree(p, self.folder.clone());
                    self.page = 2;
                }
            }
            if small_button(ui, "Refresh").clicked() {
                self.b.refresh();
            }
            ui.add(egui::TextEdit::singleline(&mut self.new_folder).hint_text("New folder name").desired_width(170.0));
            if small_button(ui, "Create folder").clicked() && !self.new_folder.trim().is_empty() {
                self.b.new_folder(self.folder.clone(), std::mem::take(&mut self.new_folder));
            }
        });
        dim(ui, "You can also drag files from Explorer onto this window.");
        card(ui, PANEL, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Folder:").color(DIM));
                if small_button(ui, "Top").clicked() {
                    self.folder = "/".into();
                }
                let mut acc = String::new();
                for part in self.folder.clone().split('/').filter(|s| !s.is_empty()) {
                    acc = format!("{acc}/{part}");
                    ui.label(">");
                    if small_button(ui, part).clicked() {
                        self.folder = acc.clone();
                    }
                }
            });
            ui.separator();
            let mut any = false;
            let here = self.folder.clone();
            for d in folders.iter().filter(|d| model::parent_of(d) == here && **d != here) {
                any = true;
                let name = d.rsplit('/').next().unwrap_or("").to_string();
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new(format!("[ ] {name}")).color(WARM).size(14.0)).fill(Color32::TRANSPARENT)).clicked() {
                        self.folder = d.clone();
                    }
                });
            }
            for f in files.iter().filter(|f| f.folder == self.folder) {
                any = true;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&f.name).size(14.0));
                    if f.split && f.complete != Some(true) {
                        ui.label(RichText::new("(unfinished)").color(CORAL));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.confirm_delete == Some(f.id) {
                            if small_button(ui, "Really delete").clicked() {
                                self.b.delete(vec![f.id]);
                                self.confirm_delete = None;
                            }
                        } else if small_button(ui, "Delete").clicked() {
                            self.confirm_delete = Some(f.id);
                        }
                        if small_button(ui, "Download").clicked() {
                            self.b.download(f.id, downloads_dir());
                            self.page = 2;
                        }
                        ui.label(RichText::new(human(f.size.max(0) as u64)).color(DIM));
                    });
                });
            }
            if !any {
                dim(ui, "This folder is empty.");
            }
        });
    }

    fn transfers_page(&mut self, ui: &mut Ui) {
        let list = self.ui.lock().unwrap().transfers.clone();
        ui.horizontal(|ui| {
            if small_button(ui, "Clear finished").clicked() {
                self.b.transfers.clear_finished();
            }
            dim(ui, "Downloads use 8 connections at once, uploads 4. Paused uploads continue where they stopped.");
        });
        if list.is_empty() {
            dim(ui, "No transfers yet.");
        }
        for t in list.iter().rev() {
            card(ui, PANEL, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if t.kind == Kind::Up { "UP" } else { "DOWN" }).color(if t.kind == Kind::Up { WARM } else { GREEN }).strong());
                    ui.label(RichText::new(&t.name).size(14.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        match t.state.as_str() {
                            "running" => {
                                if t.kind == Kind::Up && small_button(ui, "Pause").clicked() {
                                    self.b.transfers.pause(t.id);
                                }
                                if small_button(ui, "Cancel").clicked() {
                                    self.b.transfers.cancel(t.id);
                                }
                            }
                            "paused" => {
                                if small_button(ui, "Cancel").clicked() {
                                    self.b.transfers.cancel(t.id);
                                }
                                if small_button(ui, "Resume").clicked() {
                                    if let Some(d) = self.b.drive() {
                                        let (tr, id) = (self.b.transfers.clone(), t.id);
                                        self.b.rt.spawn(async move {
                                            let _ = tr.resume(&d, id).await;
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                        ui.label(RichText::new(match t.state.as_str() {
                            "done" => "Done".to_string(),
                            "failed" => "Failed".to_string(),
                            "cancelled" => "Cancelled".to_string(),
                            "paused" => "Paused".to_string(),
                            _ => format!("{} / {}", human(t.done), human(t.total)),
                        }).color(match t.state.as_str() {
                            "failed" => CORAL,
                            "done" => GREEN,
                            _ => DIM,
                        }));
                    });
                });
                let f = if t.total == 0 { 0.0 } else { (t.done as f32 / t.total as f32).clamp(0.0, 1.0) };
                ui.add(egui::ProgressBar::new(f).fill(if t.kind == Kind::Up { WARM } else { GREEN }).corner_radius(CornerRadius::same(6)));
                if !t.note.is_empty() {
                    ui.label(RichText::new(&t.note).size(12.5).color(CORAL));
                }
            });
        }
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        if !self.loaded_settings {
            let c = self.b.cfg.lock().unwrap();
            self.down_kb = c.down_kb.to_string();
            self.up_kb = c.up_kb.to_string();
            self.loaded_settings = true;
        }
        card(ui, PANEL, |ui| {
            title(ui, "Drive");
            let free = mount::free_letters();
            let mut c = self.b.cfg.lock().unwrap();
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label("Drive letter");
                let mut cur = c.letter.chars().next().unwrap_or('T');
                egui::ComboBox::from_id_salt("letter").selected_text(format!("{cur}:")).show_ui(ui, |ui| {
                    let mut all: std::collections::BTreeSet<char> = free.iter().copied().collect();
                    all.insert(cur);
                    for l in all {
                        if ui.selectable_value(&mut cur, l, format!("{l}:")).changed() {
                            changed = true;
                        }
                    }
                });
                c.letter = cur.to_string();
            });
            ui.horizontal(|ui| {
                ui.label("Mount with");
                let mut m = c.mode.clone();
                changed |= ui.radio_value(&mut m, "rclone".to_string(), "rclone + WinFsp (fast, any file size)").changed();
                changed |= ui.radio_value(&mut m, "windows".to_string(), "Windows built-in (no helpers, 50 MB per file)").changed();
                c.mode = m;
            });
            changed |= ui.checkbox(&mut c.auto_mount, "Mount the drive whenever PxDrive starts (always on when Windows starts it)").changed();
            if changed {
                c.save();
            }
        });
        card(ui, PANEL, |ui| {
            title(ui, "Games on the drive");
            let mut c = self.b.cfg.lock().unwrap();
            let mut changed = ui.checkbox(&mut c.game_mode, "Game mode: the drive looks like a normal hard disk, with a big local cache").changed();
            if c.game_mode {
                changed |= ui.checkbox(&mut c.stream_mode, "Streaming: play straight from Telegram and keep almost nothing on this PC (slower, needs good internet)").changed();
            }
            if c.game_mode && !c.stream_mode {
                ui.horizontal(|ui| {
                    ui.label("Cache size");
                    changed |= ui.add(egui::DragValue::new(&mut c.cache_gb).range(5..=2000).suffix(" GB")).changed();
                });
                ui.horizontal(|ui| {
                    ui.label("Cache folder");
                    let shown = if c.cache_path.trim().is_empty() { "default (AppData)".to_string() } else { c.cache_path.clone() };
                    ui.label(shown);
                    if small_button(ui, "Change").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_title("Pick a folder on a disk with free space").pick_folder() {
                            c.cache_path = p.display().to_string();
                            changed = true;
                        }
                    }
                    if !c.cache_path.is_empty() && small_button(ui, "Default").clicked() {
                        c.cache_path.clear();
                        changed = true;
                    }
                });
            }
            if changed {
                c.save();
            }
            if c.game_mode && c.stream_mode {
                dim(ui, "Nothing is saved for next time, so every read goes to Telegram again. Expect slow loading and stutter. Small games work best.");
            }
            dim(ui, "A game runs from the cache on your PC, and new files go up to Telegram in the background. Unmount and mount again after changing this. Steam and anti-cheat games may still refuse it.");
        });
        card(ui, PANEL, |ui| {
            title(ui, "Window");
            let mut c = self.b.cfg.lock().unwrap();
            let mut changed = ui.checkbox(&mut c.close_to_tray, "The X button keeps PxDrive running in the tray").changed();
            if ui.checkbox(&mut self.startup_on, "Start PxDrive when Windows starts (hidden in the tray)").changed() {
                if !crate::startup::set(self.startup_on) {
                    self.startup_on = crate::startup::is_on();
                }
            }
            if changed {
                c.save();
                changed = false;
            }
            let _ = changed;
            drop(c);
            if small_button(ui, "Quit PxDrive").clicked() {
                crate::tray::quit(ui.ctx());
            }
            dim(ui, "Click the tray icon to open the window. Right click it for Open and Quit.");
        });
        card(ui, PANEL, |ui| {
            title(ui, "Speed limits (KB per second, 0 = no limit)");
            ui.horizontal(|ui| {
                ui.label("Download");
                ui.add(egui::TextEdit::singleline(&mut self.down_kb).desired_width(80.0));
                ui.label("Upload");
                ui.add(egui::TextEdit::singleline(&mut self.up_kb).desired_width(80.0));
                if small_button(ui, "Apply").clicked() {
                    self.b.set_limits(self.down_kb.trim().parse().unwrap_or(0), self.up_kb.trim().parse().unwrap_or(0));
                }
            });
        });
        card(ui, PANEL, |ui| {
            title(ui, "Account");
            ui.horizontal(|ui| {
                if big_button(ui, "Sign out", CORAL_CARD).clicked() {
                    self.b.sign_out();
                }
                if small_button(ui, "Open data folder").clicked() {
                    let _ = std::process::Command::new("explorer").arg(crate::config::dir()).spawn();
                }
            });
            dim(ui, "Signing out keeps your files in Telegram. Sign in again with the same account to see them.");
        });
        card(ui, PANEL, |ui| {
            title(ui, "About");
            dim(ui, "PxDrive is based on Tele2Drive by dimzfrantic, which is an English fork of Xerife TeleDisco. Created by Xerife Tech. Free for personal use, not for sale.");
            dim(ui, "Transfer engine from SkyStash: 8 parallel download connections, 4 parallel upload parts, automatic retry after Telegram FLOOD waits, pause and resume.");
        });
    }
}
