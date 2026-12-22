# Building Velocity from source

To just use Velocity, see [../installer/README.md](../installer/README.md).

Run every command below in PowerShell **in this `source` folder**.

## 1. Install the tools

Windows 10 or 11, 64-bit.

| Tool | Used for |
|---|---|
| Visual Studio Build Tools with *Desktop development with C++* (MSVC and a Windows SDK) | linking Rust, building libcurl and SQLite |
| [Rust](https://rustup.rs) stable, `x86_64-pc-windows-msvc` | download service, browser bridge |
| .NET SDK 10 | the window (WPF) |
| Node.js 24 or later | browser extension |
| Inno Setup 6 | the installer (step 4 only) |
| FFmpeg, an **LGPL** build | the installer (step 4 only); GPL builds are refused |

## 2. Build and run

```powershell
cargo build --workspace
dotnet build ui/Velocity.slnx
cd extension; npm ci; npm run build; cd ..
```

Start it with its own data folder, so an installed Velocity is not touched:

```powershell
$env:VDM_DATA_DIR = "$env:TEMP\velocity-dev"
$env:VDM_PIPE_NAME = "velocity-dev"
$env:VDM_CORE_PATH = "$PWD\target\debug\vdmcore.exe"
.\ui\Velocity.App\bin\Debug\net10.0-windows\Velocity.exe
```

## 3. Test

```powershell
./scripts/test-all.ps1
```

This runs the Rust, .NET and extension tests, formatting, lints and the policy
check. Run `cargo build --workspace` first: the .NET tests start the real service.

## 4. Build the installer

```powershell
./scripts/get-tools.ps1
./scripts/build-release.ps1
```

`get-tools.ps1` downloads yt-dlp and Node.js and checks their SHA-256.
`build-release.ps1` uses the `ffmpeg.exe` on PATH, or the one given with
`-FfmpegPath`. The result is `../installer/DownloadManager_Setup_x64.exe` and
`SHA256SUMS.txt`.

## 5. Publish a release

Git does not take files this large (GitHub's limit is 100 MB). On GitHub:
**Releases → Draft a new release**, create a tag such as `v0.6.3`, and attach
`DownloadManager_Setup_x64.exe` and `SHA256SUMS.txt`.

The version number is in `Cargo.toml`, `ui/Velocity.App/Velocity.App.csproj`,
`extension/package.json` and `core/crates/vdm-core/res/vdmcore.rc`.

## Folders

| Folder | Contents |
|---|---|
| `core/` | Rust: download engine, background service, browser bridge, command line |
| `ui/` | C# WPF window and its tests |
| `extension/` | browser extension (TypeScript) |
| `installer/` | Inno Setup script |
| `scripts/` | build, test and release scripts |
| `tools/` | test server and fuzzing helper |
| `docs/` | [architecture](docs/ARCHITECTURE.md), [browser integration](docs/BROWSER_INTEGRATION.md), [skins](docs/SKINS.md), decisions |
