//! Settings kept in %APPDATA%\PxDrive\config.json. The api_hash and the Telegram login are
//! locked with Windows DPAPI, so the file is useless on another PC or another Windows account.
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub api_id: String,
    /// DPAPI-locked.
    pub api_hash: String,
    /// DPAPI-locked GramJS-format login string.
    pub session: String,
    pub channel_id: String,
    pub channel_hash: String,
    pub phone: String,
    pub letter: String,
    pub down_kb: u64,
    pub up_kb: u64,
    pub auto_mount: bool,
    /// "rclone" (fast, needs WinFsp) or "windows" (built-in client, 50 MB per file).
    pub mode: String,
    /// The window's X button hides it to the tray instead of quitting.
    #[serde(default = "yes")]
    pub close_to_tray: bool,
    /// Game mode: the drive looks like a normal hard disk and keeps a big local cache.
    #[serde(default = "yes")]
    pub game_mode: bool,
    /// Size of the local cache in GB (game mode).
    #[serde(default = "fifty")]
    pub cache_gb: u32,
    /// Streaming: read straight from Telegram, keep almost nothing on disk (slower, needs a good connection).
    #[serde(default)]
    pub stream_mode: bool,
    /// Folder for the local cache. Empty = inside %LOCALAPPDATA%.
    #[serde(default)]
    pub cache_path: String,
}

fn yes() -> bool {
    true
}

fn fifty() -> u32 {
    50
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("PxDrive");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("PxDrive").join("cache");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Config {
    pub fn load() -> Config {
        let mut c: Config = std::fs::read_to_string(dir().join("config.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if !dir().join("config.json").exists() {
            c.close_to_tray = true;
            c.game_mode = true;
        }
        if c.cache_gb == 0 {
            c.cache_gb = 50;
        }
        if c.letter.is_empty() {
            c.letter = "T".into();
        }
        if c.mode.is_empty() {
            c.mode = "rclone".into();
        }
        c
    }
    pub fn save(&self) {
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let tmp = dir().join("config.json.tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(&tmp, dir().join("config.json"));
            }
        }
    }
    pub fn hash(&self) -> String {
        unlock(&self.api_hash).unwrap_or_default()
    }
    pub fn login(&self) -> String {
        unlock(&self.session).unwrap_or_default()
    }
    pub fn set_hash(&mut self, h: &str) {
        self.api_hash = lock(h);
    }
    pub fn set_login(&mut self, s: &str) {
        self.session = lock(s);
    }
    pub fn signed_in(&self) -> bool {
        !self.session.is_empty() && !self.channel_id.is_empty()
    }
}

#[cfg(windows)]
pub fn lock(plain: &str) -> String {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};
    if plain.is_empty() {
        return String::new();
    }
    unsafe {
        let mut input = CRYPT_INTEGER_BLOB { cbData: plain.len() as u32, pbData: plain.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptProtectData(&mut input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 {
            return String::new();
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        format!("dp:{}", B64.encode(v))
    }
}

#[cfg(windows)]
pub fn unlock(s: &str) -> Result<String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let Some(b) = s.strip_prefix("dp:") else { return Ok(String::new()) };
    let mut data = B64.decode(b)?;
    unsafe {
        let mut input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(&mut input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out) == 0 {
            return Err(anyhow!("This saved login belongs to another Windows account."));
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Ok(String::from_utf8(v)?)
    }
}
