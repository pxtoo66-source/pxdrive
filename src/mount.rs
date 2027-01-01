//! Turns the local WebDAV server into a drive letter.
//! Main way: rclone + WinFsp (fast, cached, no size limit). Fallback: the Windows WebDAV client (50 MB per file).
use crate::config;
use anyhow::{bail, Result};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

const NO_WINDOW: u32 = 0x0800_0000;

pub fn rclone_path() -> Option<PathBuf> {
    let mut c = vec![config::dir().join("rclone.exe")];
    if let Ok(e) = std::env::current_exe() {
        if let Some(d) = e.parent() {
            c.push(d.join("rclone.exe"));
        }
    }
    c.into_iter().find(|p| p.exists())
}

pub fn winfsp_installed() -> bool {
    ["C:\\Program Files (x86)\\WinFsp\\bin\\winfsp-x64.dll", "C:\\Program Files\\WinFsp\\bin\\winfsp-x64.dll"].iter().any(|p| std::path::Path::new(p).exists())
}

/// Drive letters D..Z that nothing uses yet.
pub fn free_letters() -> Vec<char> {
    let used = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    ('D'..='Z').filter(|c| used & (1 << (*c as u32 - 'A' as u32)) == 0).collect()
}

pub fn letter_in_use(l: char) -> bool {
    let used = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    used & (1 << (l.to_ascii_uppercase() as u32 - 'A' as u32)) != 0
}

pub fn open_winfsp_page() {
    let _ = Command::new("cmd").args(["/c", "start", "", "https://winfsp.dev/rel/"]).creation_flags(NO_WINDOW).spawn();
}

/// Downloads rclone.exe from rclone.org into the app folder.
pub fn get_rclone() -> Result<()> {
    let dir = config::dir();
    let script = format!(
        "$ErrorActionPreference='Stop'; $t=Join-Path $env:TEMP 'pxdrive-rclone'; Remove-Item $t -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $t | Out-Null; \
         Invoke-WebRequest -UseBasicParsing 'https://downloads.rclone.org/rclone-current-windows-amd64.zip' -OutFile \"$t\\r.zip\"; Expand-Archive \"$t\\r.zip\" -DestinationPath $t; \
         $exe=Get-ChildItem $t -Recurse -Filter rclone.exe | Select-Object -First 1; Copy-Item $exe.FullName '{}\\rclone.exe' -Force; Remove-Item $t -Recurse -Force",
        dir.display()
    );
    let out = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(NO_WINDOW).output()?;
    if !out.status.success() {
        bail!("Could not download rclone: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Downloads the official WinFsp installer from its GitHub releases and installs it quietly.
/// Windows shows one "allow changes" question (UAC), because a drive driver needs admin rights.
pub fn install_winfsp() -> Result<()> {
    let script = "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; \
         $r=Invoke-RestMethod -UseBasicParsing -Uri 'https://api.github.com/repos/winfsp/winfsp/releases/latest' -Headers @{'User-Agent'='PxDrive'}; \
         $a=$r.assets | Where-Object { $_.name -like '*.msi' } | Select-Object -First 1; if(-not $a){ throw 'no installer found' }; \
         $f=Join-Path $env:TEMP $a.name; Invoke-WebRequest -UseBasicParsing -Uri $a.browser_download_url -OutFile $f; \
         $p=Start-Process msiexec.exe -ArgumentList '/i',('\"'+$f+'\"'),'/qn','/norestart' -Verb RunAs -Wait -PassThru; \
         Remove-Item $f -Force -ErrorAction SilentlyContinue; if($p.ExitCode -ne 0 -and $p.ExitCode -ne 3010){ throw ('installer exit code '+$p.ExitCode) }";
    let out = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).creation_flags(NO_WINDOW).output()?;
    if !out.status.success() {
        bail!("Could not install WinFsp: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    if !winfsp_installed() {
        bail!("WinFsp did not install (was the Windows question declined?).");
    }
    Ok(())
}

pub enum Mounted {
    Rclone(Child),
    Windows,
}

/// The cache part of the rclone command line.
/// Game mode: the drive looks like a normal hard disk (launchers and installers refuse network
/// drives), the cache is as big as the user chose, and files stay cached for a year.
/// Streaming (game mode plus stream): see the first branch.
/// `--file-perms 0777` matters: rclone's default has no execute bit, and Windows then answers
/// "Access is denied" when a program is started from the drive.
pub fn cache_flags(game_mode: bool, cache_gb: u32, stream: bool) -> Vec<String> {
    if game_mode && stream {
        // Streaming: read-only files are read straight from Telegram and not stored. Only files
        // the game writes (saves) touch the disk. The read-ahead lives in memory, not on disk.
        return ["--vfs-cache-mode", "minimal", "--vfs-cache-max-size", "2G", "--vfs-cache-max-age", "1h", "--buffer-size", "128M", "--file-perms", "0777"].map(String::from).to_vec();
    }
    let mut f: Vec<String> = ["--vfs-cache-mode", "full"].map(String::from).to_vec();
    if game_mode {
        let gb = cache_gb.clamp(5, 2000);
        f.extend(["--vfs-cache-max-size".into(), format!("{gb}G"), "--vfs-cache-max-age".into(), "8760h".into()]);
        f.extend(["--vfs-read-ahead", "128M", "--buffer-size", "64M", "--vfs-cache-min-free-space", "2G", "--file-perms", "0777"].map(String::from));
    } else {
        f.extend(["--vfs-cache-max-size", "4G", "--vfs-cache-max-age", "12h", "--network-mode"].map(String::from));
    }
    f
}

#[cfg(test)]
mod tests {
    use super::cache_flags;

    fn after(f: &[String], k: &str) -> Option<String> {
        f.iter().position(|x| x == k).and_then(|i| f.get(i + 1)).cloned()
    }

    #[test]
    fn game_mode_is_a_fixed_disk_with_a_big_long_cache() {
        let f = cache_flags(true, 80, false);
        assert!(!f.iter().any(|x| x == "--network-mode"), "games refuse network drives");
        assert_eq!(after(&f, "--vfs-cache-max-size").as_deref(), Some("80G"));
        assert_eq!(after(&f, "--vfs-cache-max-age").as_deref(), Some("8760h"));
        assert_eq!(after(&f, "--vfs-cache-mode").as_deref(), Some("full"));
        assert_eq!(after(&f, "--file-perms").as_deref(), Some("0777"), "without the execute bit Windows says Access is denied when a game starts");
    }

    #[test]
    fn streaming_keeps_almost_nothing_on_disk_but_still_starts_programs() {
        let f = cache_flags(true, 80, true);
        assert_eq!(after(&f, "--vfs-cache-mode").as_deref(), Some("minimal"), "minimal = read-only files are streamed, not stored");
        assert!(!f.iter().any(|x| x == "--network-mode"));
        assert_eq!(after(&f, "--file-perms").as_deref(), Some("0777"));
        assert_eq!(after(&f, "--vfs-cache-max-size").as_deref(), Some("2G"), "the 80 GB game cache must not apply");
        assert_eq!(after(&f, "--vfs-cache-max-age").as_deref(), Some("1h"));
    }

    #[test]
    fn normal_mode_keeps_the_old_small_cache() {
        let f = cache_flags(false, 80, false);
        assert!(f.iter().any(|x| x == "--network-mode"));
        assert_eq!(after(&f, "--vfs-cache-max-size").as_deref(), Some("4G"));
    }
}

pub fn mount(letter: char, port: u16, mode: &str, game_mode: bool, cache_gb: u32, stream: bool, cache_path: &str) -> Result<Mounted> {
    let l = letter.to_ascii_uppercase();
    if letter_in_use(l) {
        bail!("Drive {l}: is already used. Pick another letter.");
    }
    if mode == "rclone" {
        let Some(rc) = rclone_path() else { bail!("rclone is missing. Press \"Get rclone\" first.") };
        if !winfsp_installed() {
            bail!("WinFsp is not installed. Install it first, then mount again.");
        }
        let cache = if cache_path.trim().is_empty() { config::cache_dir().join("rclone") } else { std::path::PathBuf::from(cache_path.trim()).join("PxDrive cache") };
        let _ = std::fs::create_dir_all(&cache);
        let log_path = config::dir().join("rclone.log");
        let log = std::fs::File::create(&log_path).ok();
        let mut child = Command::new(rc)
            .arg("mount")
            .arg(format!(":webdav,url='http://127.0.0.1:{port}',vendor=other:"))
            .arg(format!("{l}:"))
            .args(cache_flags(game_mode, cache_gb, stream))
            .args(["--vfs-write-back", "2s", "--dir-cache-time", "20s", "--timeout", "2h", "--contimeout", "1m"])
            .args(["--volname", "PxDrive", "--log-level", "NOTICE", "--cache-dir"])
            .arg(cache)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log.map(Stdio::from).unwrap_or_else(Stdio::null))
            .creation_flags(NO_WINDOW)
            .spawn()?;
        // Wait until the drive letter really shows up, or rclone gives up.
        for _ in 0..60 {
            if letter_in_use(l) {
                return Ok(Mounted::Rclone(child));
            }
            if let Ok(Some(_)) = child.try_wait() {
                let text = std::fs::read_to_string(&log_path).unwrap_or_default();
                let last = text.lines().rev().find(|x| x.contains("CRITICAL") || x.contains("ERROR") || x.contains("Fatal")).unwrap_or("rclone stopped").to_string();
                bail!("rclone could not mount the drive: {last}");
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let _ = child.kill();
        bail!("The drive letter did not appear after 15 seconds. See {}", log_path.display());
    } else {
        let out = Command::new("net").args(["use", &format!("{l}:"), &format!("http://127.0.0.1:{port}/"), "/persistent:no"]).creation_flags(NO_WINDOW).output()?;
        if !out.status.success() {
            bail!("Windows could not map the drive. Make sure the \"WebClient\" service is running. ({})", String::from_utf8_lossy(&out.stdout).trim());
        }
        Ok(Mounted::Windows)
    }
}

pub fn unmount(letter: char, m: Mounted) {
    match m {
        Mounted::Rclone(mut c) => {
            let _ = c.kill();
            let _ = c.wait();
        }
        Mounted::Windows => {
            let _ = Command::new("net").args(["use", &format!("{}:", letter.to_ascii_uppercase()), "/delete", "/y"]).creation_flags(NO_WINDOW).output();
        }
    }
}
