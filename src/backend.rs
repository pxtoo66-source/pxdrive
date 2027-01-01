//! Everything the window can ask for. Each action runs on the async runtime and reports through `Ui`.
use crate::config::{self, Config};
use crate::core::drive::Drive;
use crate::mount::{self, Mounted};
use crate::signin;
use crate::state::Shared;
use crate::transfers::Transfers;
use crate::webdav::{self, Dav};
use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use tokio::runtime::Handle;

pub struct Backend {
    pub rt: Handle,
    pub ui: Shared,
    pub ctx: eframe::egui::Context,
    pub cfg: Mutex<Config>,
    pub drive: RwLock<Option<Arc<Drive>>>,
    pub transfers: Arc<Transfers>,
    mounted: Mutex<Option<(char, Mounted, tokio::task::JoinHandle<()>)>>,
}

impl Backend {
    pub fn new(rt: Handle, ui: Shared, ctx: eframe::egui::Context) -> Arc<Self> {
        let transfers = Transfers::new(ui.clone(), ctx.clone());
        let b = Arc::new(Self { rt, ui, ctx, cfg: Mutex::new(Config::load()), drive: RwLock::new(None), transfers, mounted: Mutex::new(None) });
        b.look_for_tools();
        b.setup_tools();
        if b.cfg.lock().unwrap().signed_in() {
            b.connect();
        }
        b
    }

    pub fn look_for_tools(&self) {
        let mut u = self.ui.lock().unwrap();
        u.rclone_found = mount::rclone_path().is_some();
        u.winfsp_found = mount::winfsp_installed();
    }

    /// Fetches rclone and installs WinFsp in the background when they are missing (fast-drive mode only).
    pub fn setup_tools(self: &Arc<Self>) {
        if self.cfg.lock().unwrap().mode != "rclone" {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            if mount::rclone_path().is_none() {
                me.ui.lock().unwrap().say("Downloading rclone...");
                me.ctx.request_repaint();
                match mount::get_rclone() {
                    Ok(()) => me.ui.lock().unwrap().say("rclone is ready."),
                    Err(e) => me.ui.lock().unwrap().say(e.to_string()),
                }
                me.look_for_tools();
                me.ctx.request_repaint();
            }
            if !mount::winfsp_installed() {
                me.ui.lock().unwrap().say("Downloading and installing WinFsp (Windows will ask once to allow it)...");
                me.ctx.request_repaint();
                match mount::install_winfsp() {
                    Ok(()) => me.ui.lock().unwrap().say("WinFsp is installed."),
                    Err(e) => me.ui.lock().unwrap().say(e.to_string()),
                }
                me.look_for_tools();
                me.ctx.request_repaint();
            }
        });
    }

    fn task<F>(self: &Arc<Self>, label: &'static str, f: F)
    where
        F: std::future::Future<Output = Result<()>> + Send + 'static,
    {
        let me = self.clone();
        self.rt.spawn(async move {
            if let Err(e) = f.await {
                let m = e.to_string();
                if m != "cancelled" && m != "CANCELLED" {
                    me.ui.lock().unwrap().error = format!("{label}: {m}");
                    me.ui.lock().unwrap().say(format!("{label} failed: {m}"));
                }
            }
            me.ctx.request_repaint();
        });
    }

    pub fn drive(&self) -> Option<Arc<Drive>> {
        self.drive.read().unwrap().clone()
    }

    pub fn save_key(&self, api_id: &str, api_hash: &str) {
        let mut c = self.cfg.lock().unwrap();
        c.api_id = api_id.trim().to_string();
        if !api_hash.trim().is_empty() {
            c.set_hash(api_hash.trim());
        }
        c.save();
    }

    pub fn has_key(&self) -> bool {
        let c = self.cfg.lock().unwrap();
        c.api_id.trim().parse::<i32>().is_ok() && !c.hash().is_empty()
    }

    // ---------- sign-in ----------

    pub fn sign_in(self: &Arc<Self>, phone: String) {
        let me = self.clone();
        let (api_id, hash, old) = {
            let c = me.cfg.lock().unwrap();
            let old = match (c.channel_id.parse::<i64>(), c.channel_hash.parse::<i64>()) {
                (Ok(i), Ok(h)) => Some((i, h)),
                _ => None,
            };
            (c.api_id.parse::<i32>().unwrap_or(0), c.hash(), old)
        };
        {
            let mut u = self.ui.lock().unwrap();
            u.busy = true;
            u.error.clear();
            u.login_error.clear();
            u.say("Signing in…");
        }
        self.task("Sign-in", async move {
            let r = signin::login(me.ui.clone(), me.ctx.clone(), api_id, hash, phone.clone(), old).await;
            {
                let mut u = me.ui.lock().unwrap();
                u.busy = false;
                u.prompt = None;
            }
            let d = r?;
            {
                let mut c = me.cfg.lock().unwrap();
                c.set_login(&d.login);
                c.channel_id = d.channel_id.to_string();
                c.channel_hash = d.channel_hash.to_string();
                c.phone = phone;
                c.save();
            }
            me.ui.lock().unwrap().me = d.me;
            me.connect();
            Ok(())
        });
    }

    pub fn answer(&self, v: String) {
        if let Some(tx) = self.ui.lock().unwrap().prompt_tx.take() {
            let _ = tx.send(v.trim().to_string());
        }
    }

    pub fn cancel_sign_in(&self) {
        let mut u = self.ui.lock().unwrap();
        u.prompt_tx = None;
        u.prompt = None;
        u.busy = false;
    }

    pub fn sign_out(self: &Arc<Self>) {
        self.unmount();
        *self.drive.write().unwrap() = None;
        {
            let mut c = self.cfg.lock().unwrap();
            c.session.clear();
            c.save();
        }
        let mut u = self.ui.lock().unwrap();
        u.signed_in = false;
        u.files.clear();
        u.folders.clear();
        u.me.clear();
        u.say("Signed out. Your files stay in Telegram.");
    }

    // ---------- the drive ----------

    pub fn connect(self: &Arc<Self>) {
        let me = self.clone();
        self.ui.lock().unwrap().say("Connecting to Telegram…");
        self.task("Connect", async move {
            let (login, api_id, cid, chash, down, up, auto) = {
                let c = me.cfg.lock().unwrap();
                (c.login(), c.api_id.parse::<i32>()?, c.channel_id.parse::<i64>()?, c.channel_hash.parse::<i64>()?, c.down_kb, c.up_kb, c.auto_mount)
            };
            if login.is_empty() {
                return Err(anyhow!("The saved login cannot be read. Sign in again."));
            }
            // When Windows starts PxDrive the network may not be up yet: keep trying for a few minutes.
            let hidden = std::env::args().any(|a| a == "--hidden");
            let tries = if hidden { 12 } else { 1 };
            let mut attempt = 0;
            let d = loop {
                attempt += 1;
                let r: Result<Arc<Drive>> = async {
                    let d = Arc::new(Drive::open(&login, api_id, cid, chash).await?);
                    d.limiter.down.store(down, std::sync::atomic::Ordering::SeqCst);
                    d.limiter.up.store(up, std::sync::atomic::Ordering::SeqCst);
                    d.refresh().await?;
                    Ok(d)
                }
                .await;
                match r {
                    Ok(d) => break d,
                    Err(e) if attempt < tries => {
                        me.ui.lock().unwrap().say(format!("Waiting for the network ({e}). Trying again in 15 s..."));
                        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    }
                    Err(e) => return Err(e),
                }
            };
            *me.drive.write().unwrap() = Some(d);
            me.publish();
            me.ui.lock().unwrap().signed_in = true;
            me.ui.lock().unwrap().say("Connected.");
            if want_auto_mount(auto, hidden) {
                me.mount();
            }
            Ok(())
        });
    }

    /// Copies the drive's list into what the window shows.
    pub fn publish(&self) {
        if let Some(d) = self.drive() {
            let mut files = d.files();
            files.sort_by(|a, b| a.folder.cmp(&b.folder).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            let mut u = self.ui.lock().unwrap();
            u.files = files;
            u.folders = d.folders();
        }
        self.ctx.request_repaint();
    }

    pub fn refresh(self: &Arc<Self>) {
        let me = self.clone();
        self.task("Refresh", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Not connected."))?;
            d.refresh().await?;
            me.publish();
            Ok(())
        });
    }

    pub fn upload(self: &Arc<Self>, paths: Vec<PathBuf>, folder: String) {
        let me = self.clone();
        self.task("Upload", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Not connected."))?;
            let mut files = vec![];
            for p in paths {
                collect(&p, &mut files);
            }
            for p in files {
                let tr = me.transfers.clone();
                let d = d.clone();
                let f = folder.clone();
                let me2 = me.clone();
                tokio::spawn(async move {
                    let _ = tr.upload(&d, &p, None, &f, vec![]).await;
                    me2.publish();
                });
            }
            Ok(())
        });
    }

    pub fn upload_folder_tree(self: &Arc<Self>, dir: PathBuf, into: String) {
        // Keeps the folder structure: files go to <into>/<dir name>/<sub path>.
        let me = self.clone();
        self.task("Upload", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Not connected."))?;
            let root = crate::core::model::join_folder(&into, &dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "folder".into()));
            let mut files = vec![];
            collect(&dir, &mut files);
            for p in files {
                let rel = p.parent().and_then(|x| x.strip_prefix(&dir).ok()).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                let target = crate::core::model::join_folder(&root, &rel);
                let _ = d.ensure_folder(&target).await;
                let (tr, d, me2) = (me.transfers.clone(), d.clone(), me.clone());
                tokio::spawn(async move {
                    let _ = tr.upload(&d, &p, None, &target, vec![]).await;
                    me2.publish();
                });
            }
            Ok(())
        });
    }

    pub fn download(self: &Arc<Self>, id: i32, dest: PathBuf) {
        let me = self.clone();
        self.task("Download", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Not connected."))?;
            let p = me.transfers.download(&d, id, &dest).await?;
            me.ui.lock().unwrap().say(format!("Saved {}", p.display()));
            Ok(())
        });
    }

    pub fn delete(self: &Arc<Self>, ids: Vec<i32>) {
        let me = self.clone();
        self.task("Delete", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Not connected."))?;
            d.delete_files(&ids).await?;
            me.publish();
            Ok(())
        });
    }

    pub fn new_folder(self: &Arc<Self>, parent: String, name: String) {
        let me = self.clone();
        self.task("New folder", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Not connected."))?;
            d.create_folder(&parent, &name).await?;
            me.publish();
            Ok(())
        });
    }

    pub fn set_limits(&self, down_kb: u64, up_kb: u64) {
        {
            let mut c = self.cfg.lock().unwrap();
            c.down_kb = down_kb;
            c.up_kb = up_kb;
            c.save();
        }
        if let Some(d) = self.drive() {
            d.limiter.down.store(down_kb, std::sync::atomic::Ordering::SeqCst);
            d.limiter.up.store(up_kb, std::sync::atomic::Ordering::SeqCst);
            d.limiter.reset();
        }
    }

    // ---------- the drive letter ----------

    pub fn mount(self: &Arc<Self>) {
        let me = self.clone();
        self.task("Mount", async move {
            let d = me.drive().ok_or_else(|| anyhow!("Sign in first."))?;
            if me.mounted.lock().unwrap().is_some() {
                return Ok(());
            }
            let (letter, mode, game, gb, stream, cpath) = {
                let c = me.cfg.lock().unwrap();
                (c.letter.chars().next().unwrap_or('T'), c.mode.clone(), c.game_mode, c.cache_gb, c.stream_mode, c.cache_path.clone())
            };
            let dav = Dav::new(d, me.transfers.clone(), me.ui.clone());
            let (port, handle) = webdav::serve(dav).await?;
            match tokio::task::block_in_place(|| mount::mount(letter, port, &mode, game, gb, stream, &cpath)) {
                Ok(m) => {
                    *me.mounted.lock().unwrap() = Some((letter, m, handle));
                    {
                        let mut u = me.ui.lock().unwrap();
                    u.mount_note = if mode == "rclone" { "Mounted with rclone and WinFsp.".into() } else { "Mounted with the Windows WebDAV client (50 MB limit per file).".into() };
                    u.mounted = Some(format!("{}:", letter.to_ascii_uppercase()));
                    u.say(format!("Drive {}: is ready in Explorer.", letter.to_ascii_uppercase()));
                    }
                    // Wait a moment so the letter really exists, then open it.
                    for _ in 0..40 {
                        if mount::letter_in_use(letter) {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                    Ok(())
                }
                Err(e) => {
                    handle.abort();
                    Err(e)
                }
            }
        });
    }

    pub fn unmount(&self) {
        if let Some((l, m, h)) = self.mounted.lock().unwrap().take() {
            mount::unmount(l, m);
            h.abort();
            let mut u = self.ui.lock().unwrap();
            u.mounted = None;
            u.say(format!("Drive {}: removed.", l.to_ascii_uppercase()));
        }
        webdav::trim_cache(10 * 1024 * 1024 * 1024);
    }

    pub fn is_mounted(&self) -> bool {
        self.mounted.lock().unwrap().is_some()
    }
}

fn collect(p: &std::path::Path, out: &mut Vec<PathBuf>) {
    if p.is_dir() {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                collect(&e.path(), out);
            }
        }
    } else if p.is_file() {
        out.push(p.to_path_buf());
    }
}

#[allow(dead_code)]
pub fn data_dir() -> PathBuf {
    config::dir()
}

/// Whether to mount right after connecting: the setting, or a start by Windows (`--hidden`).
pub fn want_auto_mount(setting: bool, started_hidden: bool) -> bool {
    setting || started_hidden
}

#[cfg(test)]
mod tests {
    use super::want_auto_mount;

    #[test]
    fn windows_startup_mounts_even_when_setting_is_off() {
        assert!(want_auto_mount(false, true), "started hidden by Windows must mount");
    }

    #[test]
    fn normal_start_follows_the_setting() {
        assert!(!want_auto_mount(false, false));
        assert!(want_auto_mount(true, false));
    }
}
