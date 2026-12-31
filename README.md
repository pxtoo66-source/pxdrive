# PxDrive

Your Telegram as a Windows drive letter. Rust, one exe.

- Transfer engine: SkyStash (8 download connections, 4 upload parts, FLOOD-wait retry, pause/resume, files over 1.9 GB split).
- Window style: Ghost Hand (Night palette).
- Drive letter: a local WebDAV server (127.0.0.1) mounted by rclone + WinFsp (fast, any size) or by the Windows WebDAV client (50 MB per file).
- Credit: PxDrive is a Rust rebuild based on Tele2Drive by dimzfrantic, an English fork of Xerife TeleDisco by Xerife Tech (free for personal use, not for sale).

Build: `cargo build --release` -> `target/release/pxdrive.exe`.
Data: %APPDATA%\PxDrive (config, hash and login locked with Windows DPAPI), cache in %LOCALAPPDATA%\PxDrive\cache.
