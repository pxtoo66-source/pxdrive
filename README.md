# PxDrive

Your Telegram as a Windows drive letter. Rust, one exe.

- Transfer engine: SkyStash (8 download connections, 4 upload parts, FLOOD-wait retry, pause/resume, files over 1.9 GB split).
- Window style: Ghost Hand (Night palette).
- Drive letter: a local WebDAV server (127.0.0.1) mounted by rclone + WinFsp (fast, any size) or by the Windows WebDAV client (50 MB per file).
- Credit: see "Based on" below.

Build: `cargo build --release` -> `target/release/pxdrive.exe`.
Data: %APPDATA%\PxDrive (config, hash and login locked with Windows DPAPI), cache in %LOCALAPPDATA%\PxDrive\cache.

## Based on

PxDrive is a Rust rebuild (a new code base, not a code copy) of the idea and behaviour of:

- [Tele2Drive](https://github.com/dimzfrantic/Tele2Drive) by dimzfrantic, an English fork of
- [Xerife TeleDisco](https://github.com/XerifeTech-code/xerife-teledisco) by **Xerife Tech**.

Created by Xerife Tech. Their licence: free for personal use, must keep the credit, must not be sold or bundled in paid packages, and modified versions must not be passed off as the original. PxDrive keeps to that: it is a separate project with its own name, it is not the original, and it is not for sale.
