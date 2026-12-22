# ADR 0003: SQLite storage, named-pipe IPC, Inno Setup, signed update manifests

Status: Accepted (2026-12-10)

Implementation note (2026-12-22): the start-up integrity check is built, but the
automatic backup restore is not: vdmcore refuses to open a damaged database.
Since 0.2.0, video sites are read by the bundled yt-dlp (FEATURE_MATRIX V16).

- **Storage**: SQLite (bundled via `rusqlite`), WAL mode, `synchronous=FULL` for
  checkpoint transactions. One DB at `%LOCALAPPDATA%\Velocity\velocity.db`.
  Versioned migrations; integrity check on startup with automatic backup restore.
- **IPC**: Windows named pipe, user-only DACL + token file. Frames are a 4-byte LE
  length followed by UTF-8 JSON. Requests carry an `id`, and responses and events are
  distinguished by `type`. No TCP listener, so no localhost attack surface.
- **Installer**: Inno Setup 6 (mature, free, scriptable, supports per-user and
  per-machine installs and upgrades). Output `DownloadManager_Setup_x64.exe`.
- **Updates**: JSON manifest at a configurable HTTPS URL, signed with Ed25519
  (public key compiled into `vdmcore`). Packages are verified by SHA-256 listed in
  the signed manifest before running the installer silently. Off unless the user enables it
  or clicks "Check now"; the default URL is empty until a release server is configured.
- **Media**: FFmpeg LGPL shared build shipped as `ffmpeg.exe`, invoked with
  argument vectors; stream-copy remux directly to the final output file.
- **DRM**: Streams protected by Widevine/PlayReady/FairPlay/SAMPLE-AES are detected
  and refused. No site-specific signature deciphering.
