<p align="center"><img src="source/assets/velocity-256.png" width="128" alt="Velocity logo: a green globe with golden continents"></p>

<h1 align="center">Velocity Download Manager</h1>

<p align="center">A free, open-source download manager for Windows with browser integration, video downloads and a classic layout.</p>

![Main window](source/docs/screenshots/main-window.png)

## Features

- **Fast downloads**: splits a file over several connections, and pauses, resumes and recovers after errors or restarts.
- **Takes over browser downloads** from Chrome, Edge, Brave, Opera, Vivaldi and Firefox. The browser's own copy is stopped.
- **Video and audio**: a *Download this video* button on pages with a player, a choice of quality, and HLS, DASH and MMS streams.
- **Queues and scheduler**: start and stop times, download quotas, and what to do when finished.
- **Speed limits**, proxies, site logins (kept in Windows Credential Manager), FTP.
- **Site grabber** with sign-in, schedule and templates, batch downloads, categories, import and export.
- **Nine languages** (add your own), command line, light and dark theme, toolbar skins.
- **Private**: no telemetry and no background connections other than the ones you turn on.

| Download file info | Progress |
|---|---|
| ![Download file info](source/docs/screenshots/add-download.png) | ![Download progress](source/docs/screenshots/progress.png) |

## Install

Windows 10 (1809 or later) or Windows 11, 64-bit. Nothing else needs to be installed.

1. Download `DownloadManager_Setup_x64.exe` from this repository's **Releases** page.
2. Run it. It is not code-signed, so Windows may warn: **More info → Run anyway**.
3. Add the browser extension from the install folder.

Full steps, including the browser extension: **[installer/README.md](installer/README.md)**

## Build from source

Rust, .NET 10, Node.js and Inno Setup on Windows. Steps: **[source/README.md](source/README.md)**

## What is in this repository

| Folder | Contents |
|---|---|
| [`installer/`](installer/) | Instructions for users. The installer itself is on the Releases page, because it is too large for git |
| [`source/`](source/) | All source code, tests, build scripts and developer documentation |

More: [changes](source/CHANGELOG.md) · [feature list](source/FEATURE_MATRIX.md) · [architecture](source/docs/ARCHITECTURE.md) · [making skins](source/docs/SKINS.md)

## Please note

- Download only what you are allowed to download. DRM-protected services are not supported.
- Velocity is an independent project. It is not affiliated with or endorsed by Internet Download Manager or Tonec Inc., and contains none of their code or artwork. Product names belong to their owners.

## License

[MIT](LICENSE). The installer also contains FFmpeg (LGPL), yt-dlp (Unlicense), Node.js (MIT and others) and the .NET runtime (MIT); their licenses are installed with them.
