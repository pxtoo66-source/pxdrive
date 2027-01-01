//! Deletes wait here and go to Telegram in batches. Explorer removes a folder one file at a time;
//! one round trip per file made a game folder take minutes.
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

/// True while deletes are still on their way to Telegram. Quitting waits for it.
pub static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub struct DeleteQueue {
    ids: Vec<i32>,
    folders: BTreeSet<String>,
    running: bool,
    fails: u32,
}

pub struct Batch {
    pub ids: Vec<i32>,
    pub folders: BTreeSet<String>,
}

impl DeleteQueue {
    /// Adds a delete. True when the caller must start the background sender.
    pub fn push(&mut self, ids: Vec<i32>, folders: impl IntoIterator<Item = String>) -> bool {
        self.ids.extend(ids);
        self.folders.extend(folders);
        BUSY.store(true, Ordering::SeqCst);
        !std::mem::replace(&mut self.running, true)
    }

    /// Everything waiting, or None (and the sender stops) when nothing is.
    pub fn take(&mut self) -> Option<Batch> {
        if self.ids.is_empty() && self.folders.is_empty() {
            self.running = false;
            BUSY.store(false, Ordering::SeqCst);
            return None;
        }
        Some(Batch { ids: std::mem::take(&mut self.ids), folders: std::mem::take(&mut self.folders) })
    }

    /// A folder was deleted on purpose: do not bring its marker back afterwards.
    pub fn forget_folder(&mut self, folder: &str) {
        self.folders.retain(|f| !(f == folder || f.starts_with(&format!("{}/", folder.trim_end_matches('/')))));
    }

    /// Telegram refused a batch. Tries again, but gives up after three failures in a row.
    pub fn failed(&mut self, ids: Vec<i32>) {
        self.fails += 1;
        if self.fails < 3 {
            self.ids.extend(ids);
        }
    }

    pub fn worked(&mut self) {
        self.fails = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thousand_single_deletes_leave_in_ten_calls() {
        let mut q = DeleteQueue::default();
        let mut starts = 0;
        for i in 0..1000 {
            if q.push(vec![i], ["/Games/X".to_string()]) {
                starts += 1;
            }
        }
        assert_eq!(starts, 1, "only one background sender");
        let b = q.take().expect("work waiting");
        assert_eq!(b.ids.len(), 1000, "all ids in one take");
        assert_eq!(b.ids.chunks(100).count(), 10, "Telegram takes 100 ids per call");
        assert_eq!(b.folders.len(), 1);
        assert!(q.take().is_none(), "then the sender stops");
        assert!(q.push(vec![1], []), "and a later delete starts it again");
    }

    #[test]
    fn a_deleted_folder_is_not_brought_back() {
        let mut q = DeleteQueue::default();
        q.push(vec![1], ["/Games/X".to_string(), "/Games/X/sub".to_string(), "/Games/Xtra".to_string()]);
        q.forget_folder("/Games/X");
        let b = q.take().unwrap();
        assert_eq!(b.folders.into_iter().collect::<Vec<_>>(), vec!["/Games/Xtra".to_string()]);
    }

    #[test]
    fn a_failing_batch_is_retried_then_dropped() {
        let mut q = DeleteQueue::default();
        q.push(vec![], []);
        q.failed(vec![7]);
        q.failed(vec![7]);
        assert_eq!(q.take().unwrap().ids, vec![7, 7]);
        q.failed(vec![7]);
        assert!(q.take().is_none(), "third failure in a row gives up");
    }
}
