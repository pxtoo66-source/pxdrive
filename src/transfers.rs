//! Runs uploads and downloads with the SkyStash logic and keeps the list the window shows.
use crate::core::drive::{Ctl, Drive, Progress, Stop, UploadJob};
use crate::state::{Kind, Shared, Transfer};
use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub struct Transfers {
    ui: Shared,
    ctx: eframe::egui::Context,
    next: AtomicU64,
    ctls: Mutex<HashMap<u64, Arc<Ctl>>>,
    paused: Mutex<HashMap<u64, Vec<UploadJob>>>,
}

impl Transfers {
    pub fn new(ui: Shared, ctx: eframe::egui::Context) -> Arc<Self> {
        Arc::new(Self { ui, ctx, next: AtomicU64::new(1), ctls: Mutex::new(HashMap::new()), paused: Mutex::new(HashMap::new()) })
    }

    fn begin(&self, kind: Kind, name: &str, total: u64) -> (u64, Arc<Ctl>) {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let ctl = Arc::new(Ctl::default());
        self.ctls.lock().unwrap().insert(id, ctl.clone());
        self.ui.lock().unwrap().transfers.push(Transfer { id, kind, name: name.into(), done: 0, total, state: "running".into(), note: String::new() });
        self.ctx.request_repaint();
        (id, ctl)
    }

    fn set(&self, id: u64, f: impl FnOnce(&mut Transfer)) {
        if let Some(t) = self.ui.lock().unwrap().transfers.iter_mut().find(|t| t.id == id) {
            f(t);
        }
        self.ctx.request_repaint();
    }

    fn progress(self: &Arc<Self>, id: u64, before: u64) -> Progress {
        let me = self.clone();
        Arc::new(move |d, t| {
            let _ = t;
            me.set(id, |x| x.done = before + d);
        })
    }

    pub fn cancel(&self, id: u64) {
        if let Some(c) = self.ctls.lock().unwrap().get(&id) {
            c.cancel.store(true, Ordering::SeqCst);
        }
        if self.paused.lock().unwrap().remove(&id).is_some() {
            self.set(id, |t| t.state = "cancelled".into());
        }
    }

    pub fn pause(&self, id: u64) {
        if let Some(c) = self.ctls.lock().unwrap().get(&id) {
            c.pause.store(true, Ordering::SeqCst);
        }
    }

    pub fn clear_finished(&self) {
        self.ui.lock().unwrap().transfers.retain(|t| t.state == "running" || t.state == "paused");
    }

    fn finish(&self, id: u64, r: &Result<()>) {
        self.ctls.lock().unwrap().remove(&id);
        match r {
            Ok(()) => self.set(id, |t| {
                t.state = "done".into();
                t.done = t.total;
            }),
            Err(e) => {
                let text = e.to_string();
                self.set(id, |t| {
                    if text == "CANCELLED" {
                        t.state = "cancelled".into();
                    } else {
                        t.state = "failed".into();
                        t.note = text;
                    }
                });
            }
        }
    }

    /// Uploads one local file (in pieces when it is over 1.9 GB). `replaces` are older copies to remove.
    pub async fn upload(self: &Arc<Self>, drive: &Arc<Drive>, path: &Path, name: Option<&str>, folder: &str, replaces: Vec<i32>) -> Result<()> {
        let mut jobs = UploadJob::for_file(path, folder, None)?;
        for j in jobs.iter_mut() {
            j.replaces = replaces.clone();
            if let Some(n) = name {
                j.file_name = n.to_string();
            }
        }
        let total: u64 = jobs.iter().map(|j| j.size).sum();
        let name = jobs[0].file_name.clone();
        let (id, ctl) = self.begin(Kind::Up, &name, total);
        self.run_upload(drive, id, ctl, jobs).await
    }

    pub async fn resume(self: &Arc<Self>, drive: &Arc<Drive>, id: u64) -> Result<()> {
        let Some(jobs) = self.paused.lock().unwrap().remove(&id) else { return Ok(()) };
        let ctl = Arc::new(Ctl::default());
        self.ctls.lock().unwrap().insert(id, ctl.clone());
        self.set(id, |t| t.state = "running".into());
        self.run_upload(drive, id, ctl, jobs).await
    }

    async fn run_upload(self: &Arc<Self>, drive: &Arc<Drive>, id: u64, ctl: Arc<Ctl>, jobs: Vec<UploadJob>) -> Result<()> {
        let mut before: u64 = self.ui.lock().unwrap().transfers.iter().find(|t| t.id == id).map(|t| t.done).unwrap_or(0);
        let mut rest = jobs;
        let r: Result<()> = async {
            while !rest.is_empty() {
                let size = rest[0].size;
                let done_in_job = rest[0].done as u64 * crate::core::drive::PART_SIZE as u64;
                before = before.saturating_sub(done_in_job);
                let res = drive.upload(&mut rest[0], &ctl, Some(self.progress(id, before))).await;
                match res {
                    Ok(_) => {
                        before += size;
                        rest.remove(0);
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = &r {
            if e.downcast_ref::<Stop>() == Some(&Stop::Paused) {
                self.paused.lock().unwrap().insert(id, rest);
                self.ctls.lock().unwrap().remove(&id);
                self.set(id, |t| t.state = "paused".into());
                return Ok(());
            }
        }
        self.finish(id, &r);
        r
    }

    /// Downloads a file into `dest_dir` with 8 connections; returns where it was saved.
    pub async fn download(self: &Arc<Self>, drive: &Arc<Drive>, file_id: i32, dest_dir: &Path) -> Result<PathBuf> {
        let f = drive.file(file_id).ok_or_else(|| anyhow::anyhow!("That file no longer exists."))?;
        let (id, ctl) = self.begin(Kind::Down, &f.name, f.size.max(0) as u64);
        let r = drive.download(file_id, dest_dir, &ctl, Some(self.progress(id, 0))).await;
        match &r {
            Ok(_) => self.finish(id, &Ok(())),
            Err(e) => self.finish(id, &Err(anyhow::anyhow!("{e}"))),
        }
        r
    }
}
