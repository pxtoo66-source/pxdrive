//! "Start with Windows": one value in the current user's Run list, started hidden in the tray.
use std::os::windows::process::CommandExt;
use std::process::Command;

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

pub fn set(on: bool) -> bool {
    if on {
        let Ok(exe) = std::env::current_exe() else { return false };
        let value = format!("\"{}\" --hidden", exe.display());
        Command::new("reg").args(["add", KEY, "/v", "PxDrive", "/t", "REG_SZ", "/d", &value, "/f"]).creation_flags(0x0800_0000).output().map(|o| o.status.success()).unwrap_or(false)
    } else {
        // Fine if the value is already gone.
        let _ = Command::new("reg").args(["delete", KEY, "/v", "PxDrive", "/f"]).creation_flags(0x0800_0000).output();
        true
    }
}

pub fn is_on() -> bool {
    Command::new("reg").args(["query", KEY, "/v", "PxDrive"]).creation_flags(0x0800_0000).output().map(|o| o.status.success()).unwrap_or(false)
}
