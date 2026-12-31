//! What the window shows. Background tasks write here and ask the window to repaint.
use crate::core::model::LogicalFile;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

#[derive(Clone, PartialEq)]
pub enum Kind {
    Up,
    Down,
}

#[derive(Clone)]
pub struct Transfer {
    pub id: u64,
    pub kind: Kind,
    pub name: String,
    pub done: u64,
    pub total: u64,
    pub state: String, // "running" | "paused" | "done" | "failed" | "cancelled"
    pub note: String,
}

#[derive(Default)]
pub struct Ui {
    pub status: String,
    pub error: String,
    pub busy: bool,
    pub signed_in: bool,
    pub me: String,
    pub files: Vec<LogicalFile>,
    pub folders: Vec<String>,
    pub transfers: Vec<Transfer>,
    pub mounted: Option<String>,
    pub mount_note: String,
    pub rclone_found: bool,
    pub winfsp_found: bool,
    /// "phone" | "code" | "password" while the sign-in waits for the window.
    pub prompt: Option<String>,
    pub prompt_tx: Option<oneshot::Sender<String>>,
    pub login_error: String,
    pub log: Vec<String>,
}

pub type Shared = Arc<Mutex<Ui>>;

impl Ui {
    pub fn say(&mut self, s: impl Into<String>) {
        let s = s.into();
        self.status = s.clone();
        self.log.push(format!("{}  {}", chrono::Local::now().format("%H:%M:%S"), s));
        if self.log.len() > 200 {
            self.log.remove(0);
        }
    }
}
