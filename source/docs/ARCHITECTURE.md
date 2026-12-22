# Architecture

## Process model

```
 ┌──────────────┐  Native Messaging  ┌───────────────┐
 │ Browser ext. │ ◄────stdio───────► │ vdm-nmhost.exe│
 └──────────────┘                    └──────┬────────┘
                                            │ named pipe (user-only DACL)
 ┌──────────────┐   named pipe       ┌──────▼──────────────────────────────┐
 │ Velocity.exe │ ◄────────────────► │ vdmcore.exe                         │
 │  (WPF UI)    │   events/commands  │  ipc ─ queue mgr ─ scheduler        │
 └──────────────┘                    │   │        │                        │
                                     │  engine (segments, connections)     │
                                     │   │  media pipeline (HLS/DASH,ffmpeg)│
                                     │   │  grabber (crawler)              │
                                     │  store (SQLite WAL)  config  updater│
                                     │  tray icon, notifications           │
                                     └─────────────────────────────────────┘
```

`vdmcore` is the single owner of state. The UI and the native-messaging host are
stateless clients. If the UI crashes or is closed, downloads continue and the tray
icon remains. If `vdmcore` crashes, it restarts on next launch (UI, tray, or
browser) and recovers every download from SQLite.

## Modules (all independently testable)

| Module | Crate / project | Responsibility |
|---|---|---|
| Download coordinator | `vdm-engine::download` | Per-download state machine, probing, completion checks |
| Dynamic segmentation | `vdm-engine::segment` | Segment table, splitting largest remaining range, work stealing |
| Connection workers | `vdm-engine::download` | One thread + libcurl easy handle per connection (reused across segments), retries/backoff |
| Recovery | `vdm-engine::download` (`prepare_resume`) | Validators (If-Range, ETag, total size), 16 KiB overlap check, checkpoint replay |
| Limits | `vdm-engine::limits` | Speed limits (global, per download), connections per host |
| Proxies | `vdm-engine::proxy` | Manual and Windows system proxy (incl. PAC), bypass rules |
| Disk writes | `vdm-engine::download`, `fsutil` | 1 MiB buffers, positioned writes, sparse preallocation, flush-then-checkpoint |
| Download and queue manager | `vdm-core::manager` | Owns all downloads: adding, start/pause, queues (parallel limit, order), quota, history clean-up, waiting for missing drives |
| Scheduler | `vdm-core::schedule`, `actions` | One-time / daily / weekly schedules; actions when a queue finishes |
| IPC server, tray | `vdm-core::ipc`, `tray` | Named-pipe server; tray icon, notifications, clipboard monitoring |
| Browser integration | `vdm-nmhost`, `extension/` | Interception, context menus, media sniffing, auth handoff |
| Media engine | `vdm-engine::media` | HLS/DASH parsing, stream selection, segment download, ffmpeg muxing |
| Video sites | `vdm-core::ytdlp`, `vdm-engine::media::site` | Runs yt-dlp to read a page; plans the streams Velocity downloads itself |
| Website grabber | `vdm-core::grabber` | Crawl, filter, preview, link rewriting, project persistence |
| Store | `vdm-store` | SQLite schema, migrations, crash-safe transactions |
| Security | `vdm-engine::sanitize`, `vdm-core::{motw,scan,creds}` | Path guard, filename sanitizing, Mark of the Web, virus scan, Credential Manager |
| Settings | `vdm-core::settings` | Defaults, validation, categories (SQLite `settings` table) |
| Updater | `vdm-core::update`, `vdm-update` | Signed manifest fetch, Ed25519 verification, verified installer start |
| Translations | `vdm-core::i18n`, `Strings/*.resx`, `extension/locales` | Display texts of the service, Velocity and the extension |
| GUI | `ui/Velocity.App` | All windows (XAML + code-behind); virtualized download grid; toolbar skins |
| UI library | `ui/Velocity.Core` | IPC client, batch patterns, list import/export, settings backup, connection presets, skin checks |
| Installer | `installer/velocity.iss` | Install/upgrade/uninstall, NM host registration |

## Dynamic segmentation algorithm

1. Probe: a ranged request `bytes=0-` returns status, length, validators, and whether
   `Accept-Ranges`/206 is supported. The probe's connection becomes segment 0.
2. If ranges are supported and length is known, new connections are opened up to
   the per-download limit (default 8, also bounded by per-host limit).
3. Each new connection takes an **unowned unfinished segment**, or else splits the
   segment with the most *unreserved* bytes at its midpoint (aligned to 64 KiB,
   each half at least 256 KiB) and requests the upper half with a bounded range
   `bytes=mid-(end-1)`. The owner of the lower half gets a smaller end offset and
   stops when it reaches it, without making a new request. A split never moves an end below
   bytes a connection has already received (`reserved`), so accepted data is
   always writable.
4. When a connection finishes its segment it repeats step 3, so idle connections
   always steal from the largest remaining work until nothing is left. Bounded
   ranges let a connection that finishes its range cleanly reuse its TCP/TLS
   connection for the next segment.
5. Failed connections return their remaining range to the pool; retries use
   exponential backoff with jitter (and `Retry-After`). An extra connection that
   gets 429/503 retires instead of retrying, so a server's connection limit is respected.
6. Servers without range support get a single connection. On error the
   download restarts from byte 0, since mixing data is never allowed.

## Crash-safety contract

- Data is written with positioned writes into `<name>.<id>.vdmpart` (in the
  destination folder by default, so completion is an instant rename).
- Every checkpoint (default 2 s, and on pause/stop): snapshot of the segment
  positions, `FlushFileBuffers` on the part file, **then** a single SQLite
  transaction updating all segment offsets.
  Therefore the DB can under-report but never over-report progress.
- On resume: validators are compared (`If-Range` with ETag, else Last-Modified).
  If the server offers none, 16 KiB before each resume point is re-downloaded and
  compared byte-for-byte; any mismatch means the file changed and the user decides
  (restart or abort). Versions are never mixed silently.
- Completion requires: total bytes == expected length (when known), all segments
  closed, optional checksum match. Then rename to final name (atomic within volume,
  a write-through copy and delete across volumes), apply Mark of the Web, optional AV scan.

## Security boundaries

- Named pipe ACL: only the current user's SID. Clients also present a 256-bit
  token read from a user-only file in `%LOCALAPPDATA%\Velocity\`.
- Native Messaging manifests list only the known extension IDs in
  `allowed_origins` / `allowed_extensions`.
- Cookies from the browser are only sent when the user enabled "Send the
  browser's cookies"; libcurl drops them when a redirect leads to another host.
  Referrer and user agent are always passed on.
- External processes (ffmpeg, yt-dlp, virus scanner, post-queue program) are spawned with an
  argument vector, never through a shell.
