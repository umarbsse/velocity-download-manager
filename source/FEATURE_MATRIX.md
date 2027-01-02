# Feature Matrix — Velocity Download Manager vs IDM 6.43

Reference: IDM 6.43 Build 20 (released 2026-12-03), from internetdownloadmanager.com
features page, release history, and the requirements in the project brief.

**IDM column**: ✔ = publicly documented in IDM; ~ = partially or implicitly documented; — = not in IDM (our extra).
**Impl / Test status**: `Planned` → `In progress` → `Done` (Impl) / `Planned` → `Passing` (Test).
Also used: Impl `Partial` (some variants verified) and `Unverified` (code written, its test
not run yet, e.g. it needs FFmpeg); Test `Unit` (unit tests only), `Not run` (test exists, was skipped).
A feature is `Done` only with a passing automated test or a recorded manual test
(recorded in PROJECT_STATUS.md). Some older rows are `Done` with Test `Planned`: the code is
complete, but no automated test covers it yet. **M** = target milestone.

Libraries shorthand: **curl** = libcurl via `curl` crate (Schannel, SSPI, nghttp2);
**sqlite** = rusqlite (bundled); **ff** = FFmpeg (LGPL, external exe);
**win** = `windows-sys` crate (Win32 APIs); **wpf** = .NET 10 WPF.

## 1. Download engine

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| E1 | HTTP/HTTPS downloads | ✔ | One libcurl easy handle per connection thread | curl | 1 | Done | Passing | HTTPS verified manually against a public server |
| E2 | FTP downloads | ✔ | libcurl FTP, REST for ranges | curl | 4 | Done | Passing | Segmented FTP via REST; size + MDTM checked on resume (real FTP test server) |
| E3 | FTPS (explicit/implicit) | ~ | libcurl `ftps://` + `use_ssl` | curl | 4 | Done | Planned | ftps:// (implicit TLS) supported through libcurl; no TLS FTP test server yet |
| E4 | HTTP/1.1 | ✔ | libcurl | curl | 1 | Done | Passing | |
| E5 | HTTP/2 | ~ | libcurl + nghttp2 (one connection per thread, no multiplexing; ADR 0004) | curl | 1 | Done | Planned | Built with nghttp2; no HTTP/2 test server yet |
| E6 | HTTP/3 | — | Optional curl build with ngtcp2 | curl | 7 | Planned | Planned | Schannel lacks QUIC; may remain unsupported |
| E7 | MMS / legacy protocols | ✔ | `mms://`, `mmsh://`, `mmst://` read by FFmpeg | ff | 10 | Done | Passing | MMS over HTTP tested against the test server; MMST untested. Cannot be resumed |
| E8 | Multi-connection downloading | ✔ | N connections per download, configurable (1–32) | curl | 1 | Done | Passing | |
| E9 | Dynamic segmentation (split largest remaining) | ✔ | `segment` module work-stealing, see ARCHITECTURE | — | 1 | Done | Passing | |
| E10 | Adaptive re-splitting during download | ✔ | Idle conns steal from largest/slowest segment | — | 1 | Done | Passing | |
| E11 | Connection reuse (no re-login) | ✔ | Each connection thread keeps its libcurl handle (and its connection) across segments | curl | 1 | Done | Planned | Each connection keeps one libcurl handle; reuse not yet asserted by a test |
| E12 | Per-domain connection limits | ~ | Host limiter shared by all downloads (`vdm-engine::limits`) | — | 1 | Done | Passing | Shared across all downloads (Options → Connection, default 16) |
| E13 | Max connections setting | ✔ | Global + per-download setting | — | 1 | Done | Passing | 1–32 per download: default in Options → General, per download in the Add dialog |
| E14 | Parallel downloads | ✔ | Queue concurrency | — | 1 | Done | Passing | Max simultaneous downloads setting (1–32); UI smoke test runs 3 at once |
| E15 | Range support detection + single-conn fallback | ✔ | Probe 206 vs 200, Accept-Ranges | curl | 1 | Done | Passing | |
| E16 | Efficient buffered disk writes | ~ | Positioned writes from each connection thread, 1 MiB buffers | win | 1 | Done | Passing | 1 MiB per-connection buffer, written at least every 0.5 s so slow connections show progress (engine test `slow_connection_reports_progress`) |
| E17 | Files > 100 GB | ~ | 64-bit offsets, sparse preallocation | win | 1 | Done | Partial | 64-bit offsets, sparse prealloc and >4 GiB DB values tested; no full 100 GB run yet |
| E18 | Unknown content length | ✔ | Single stream until EOF / chunked | curl | 1 | Done | Passing | Not resumable unless server supports ranges |
| E19 | Filename detection | ✔ | Content-Disposition (RFC 6266/5987), final URL, MIME→ext | — | 1 | Done | Passing | |
| E20 | Duplicate download detection | ✔ | Same address (original or final) already in the list → prompt | sqlite | 2 | Done | Passing | Same address in the list → ask to download again (numbered name) |
| E21 | Redirect handling | ✔ | libcurl follow, max 20, cross-origin header stripping | curl | 1 | Done | Passing | |
| E22 | Retries with exponential backoff + jitter | ✔ | Per-connection retry policy | — | 1 | Done | Passing | Honours Retry-After (seconds form) |
| E23 | Connect/read timeouts | ✔ | CURLOPT_CONNECTTIMEOUT, low-speed limit | curl | 1 | Done | Planned | Stall timeout implemented via libcurl low-speed limit; not yet tested |
| E24 | Global speed limiter | ✔ | Token bucket across all transfers | — | 4 | Done | Passing | Token bucket, changeable while downloading |
| E25 | Per-download speed limit | ✔ | Per-download bucket | — | 4 | Done | Passing | Progress window → Limit speed; changeable while running |
| E26 | Download priorities | ~ | Queue ordering (no separate priority field) | — | 4 | Done | Passing | Order within a queue (move up/down, drag and drop) and queue order |
| E27 | Download quotas (MB per N hours) | ✔ | Sliding window accounting in vdmcore | — | 4 | Done | Passing | X MB per Y hours sliding window; downloads wait and continue automatically |
| E28 | Network change detection | ~ | `NotifyIpInterfaceChange` → retry stalled conns | win | 4 | Done | Passing | NotifyIpInterfaceChange wakes waiting retries (engine wake-up tested) |
| E29 | IPv4 / IPv6 | ~ | libcurl happy-eyeballs; setting to force | curl | 1 | Done | Planned | Force-IPv4/IPv6 exists only in the engine configuration (untested); there is no setting for it in Options |
| E30 | Benchmarks vs controlled network | — | `vdm-testserver` throttling + bench harness; large-history benchmark | — | 7 | Done | Passing | `bench-local.ps1` and `bench-scale.ps1`; see docs/PERFORMANCE.md. No IDM comparison (needs a licensed IDM) |

## 2. Resume & recovery

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| R1 | Pause / resume | ✔ | Engine state machine | — | 1 | Done | Passing | Engine, service and UI (toolbar, menu, tray) |
| R2 | Pause all / resume all | ✔ | Core command | — | 2 | Done | Planned | Toolbar, menu and tray; no automated test of the all-variants yet |
| R3 | Resume after connection loss | ✔ | Retry loop + offsets | — | 1 | Done | Passing | |
| R4 | Resume after app crash / power loss / restart | ✔ | Flush-then-commit checkpoints | sqlite | 1 | Done | Passing | Verified by hard-killing vdm.exe (TerminateProcess) mid-download |
| R5 | Partial file recovery + segment table persistence | ✔ | `segments` table | sqlite | 1 | Done | Passing | |
| R6 | ETag / Last-Modified validation (If-Range) | ~ | Store validators, compare on resume | — | 1 | Done | Passing | |
| R7 | Changed-remote-file detection without validators | — | 16 KiB overlap re-download compare | — | 1 | Done | Passing | Cannot detect changes beyond the overlap if size is equal and no validators |
| R8 | Expired URL refresh ("Refresh download address") | ✔ | Replace URL; must match size + validators | — | 3 | Done | Passing | File → Refresh download address opens the page and takes the address the browser sends for the same file (service test, real Chrome, ui-menus); an address can also be pasted. Not for streams |
| R9 | Insufficient disk space handling | ~ | Preflight `GetDiskFreeSpaceEx`, pause with error on ENOSPC | win | 2 | Done | Planned | Preflight free-space check + disk-full error mapping; no low-space test volume yet |
| R10 | Temporary storage unavailable (USB/network drive) | — | Pause + auto-retry when path returns | win | 4 | Done | Passing | A download whose folder drive is missing (USB disk, network share) waits with a note and continues by itself when the drive returns (service test with a subst drive). Not kept across a service restart: then it stays paused for the user to resume |
| R11 | Checksum verification (MD5/SHA-1/SHA-256) | ~ | Post-download hashing against a user-supplied value | sha2, md-5, sha1 | 2 | Done | Passing | Add dialog, service and CLI |
| R12 | Crash-safe DB transactions | — | WAL + synchronous=FULL for checkpoints | sqlite | 1 | Done | Passing | |
| R13 | Auto recovery on restart | ✔ | Resume queues that were running | — | 2 | Done | Passing | vdmcore re-queues interrupted downloads at start (kill + restart test) |
| R14 | Never mark corrupt download complete | — | Completion invariants (see ARCHITECTURE) | — | 1 | Done | Passing | |

## 3. Browser integration

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| B1 | Chrome extension (MV3) | ✔ | TS, esbuild, chromium target | — | 3 | Done | Planned | Chrome 137+ cannot load unpacked extensions from the command line: load via chrome://extensions (manual check); store listing needs the owner's account |
| B2 | Edge extension | ✔ | Same chromium build | — | 3 | Done | Passing | Real Edge 158 end-to-end test (scripts/e2e-browser.ps1) |
| B3 | Firefox extension | ✔ | Firefox MV3 build | — | 3 | Done | Planned | Firefox build produced; Firefox not installed on the dev machine; AMO signing needs the owner's Mozilla account |
| B4 | Opera, Brave, Vivaldi, other Chromium | ✔ | Chromium build + NM manifests per browser registry key | — | 3 | Done | Planned | Host registered for Chrome/Edge/Chromium/Brave keys (Opera, Vivaldi read Chrome's); not tested in those browsers |
| B5 | Native Messaging host | ~ | `vdm-nmhost.exe`, HKCU registration | — | 3 | Done | Passing | vdm-nmhost.exe: caller ID check, 4 MB in / 1 MB out limits, starts vdmcore outside the browser job |
| B6 | Auto-intercept downloads | ✔ | `downloads.onCreated` → cancel + hand off | — | 3 | Done | Passing | The browser's download is held (filename not answered) until decided; cancel only after Velocity accepts; on failure the browser continues. Private windows are never caught. e2e-browser.ps1 -Fast -SlowHost covers fast files |
| B7 | Context menu: download link / selected / all links | ✔ | `contextMenus` API | — | 3 | Done | Planned | Link / image-video-audio / selection / page menus; manual check needed |
| B8 | Download all links from page ("Download All") | ✔ | Content script collects anchors → selection dialog | — | 3 | Done | Planned | Link picker with text and file-type filters (logic unit-tested); manual check needed |
| B9 | Download images / media from page | ~ | Content script + webRequest sniff | — | 3 | Done | Planned | Context menu on media, picker lists images and media sources; automatic stream detection: see V1 |
| B10 | Extension-based interception list | ✔ | Configurable extension list (IDM default set) | — | 3 | Done | Passing | List edited in Velocity's Options, shared with the extension |
| B11 | Site include/exclude lists | ✔ | Pattern list in settings, synced to extension | — | 3 | Done | Passing | Exclude list in Options; include list supported by core/extension but not yet shown in Options |
| B12 | Temporarily disable interception / modifier key bypass | ✔ | Toolbar toggle; Alt-click bypass | — | 3 | Done | Passing | Toolbar switch; keys to prevent (default Alt) or force catching, set in Options → General (unit-tested); manual check of the gestures needed |
| B13 | Keyboard shortcuts | ~ | `commands` API | — | 3 | Done | Planned | Alt+Shift+V toggles catching (browser commands API) |
| B14 | Integration health monitoring | — | Popup status + badge; registration status in Options (no heartbeat) | — | 3 | Done | Partial | Popup status + badge; Options shows registration status and can re-register |
| B15 | Cookie/referrer/UA/header handoff with consent | ✔ | `cookies` API, per-origin consent setting | — | 3 | Done | Passing | Referrer and user agent always; cookies only when the user enables it, sent as a header that libcurl drops on cross-host redirects |
| B16 | Download confirmation dialog ("Download File Info") | ✔ | WPF dialog with name/category/folder/queue | wpf | 3 | Done | Passing | UI smoke test confirms a hand-off through the real dialog |
| B17 | Catch downloads from any application | ✔ | Clipboard monitor, drop target, `vdm:` links, command line | win | 4 | Partial | Passing | Clipboard monitor (F9), drop target (U18), `vdm:` links that always ask, IDM-like command line (tests, ui-smoke). Downloads of other programs are not intercepted: no API hooking of other processes (security) |
| B18 | Drag and drop links into app / drop target window | ✔ | WPF drop target + floating drop basket | wpf | 2 | Done | Passing | Links dropped on the main window or on the floating drop target (U18) |
| B19 | Download button for selected links | ✔ | Content script | — | 10 | Done | Passing | Real Chrome (e2e-capture `selection`); can be turned off in Options |
| B20 | Use the browser's proxy (VPN extensions) | ✔ | `proxy` settings read by the extension | — | 10 | Done | Passing | Off by default; real Chrome with a second extension's proxy; proxies that need a login do not work |
| B21 | Extension in the stores | ✔ | `npm run pack`, STORE_GUIDE.md | — | 10 | In progress | Partial | Packages build; the listing needs the publisher's store accounts |

## 4. Video & audio

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| V1 | Auto-detect media on pages | ✔ | webRequest MIME/URL sniff + `<video>`/`<audio>` scan | — | 5 | Done | Passing | Network detection (HLS/DASH by type or extension; media files ≥ 512 KB); real-Edge test `e2e-browser.ps1 -Media` |
| V2 | Floating "Download Video/Audio" panel | ✔ | Shadow-DOM overlay injected by content script | — | 5 | Done | Passing | Closed shadow root, trusted clicks only, placed on the largest video; real-Edge test clicks it; Options → Media: minimum media file size offered, "Audio only" entries on/off (extension tests) |
| V3 | Direct media URLs | ✔ | Engine HTTP path | — | 5 | Done | Unit | Media files seen on the page are offered in panel/popup and sent as normal downloads |
| V4 | Quality selection list (720p…8K) | ✔ | Parsed from HLS master / DASH MPD (own parsers) | roxmltree | 5 | Done | Passing | HLS variants and DASH representations, best first; stream dialog in Velocity |
| V5 | Audio-only download (MP3/M4A/AAC) | ✔ | Select audio rendition; optional ffmpeg transcode to MP3 | ff | 5 | Done | Passing | M4A by stream copy, MP3 by re-encode (libmp3lame); verified with FFmpeg 9.1 (LGPL) |
| V6 | MP4/MKV/WebM/MPEG-TS containers | ✔ | Stream copy remux | ff | 5 | Done | Passing | Stream copy into MP4/MKV/TS; WebM copies VP8/VP9/AV1 + Opus/Vorbis and converts other codecs to VP9/Opus (slower) |
| V7 | HLS / M3U8 incl. AES-128 clear-key | ✔ | Segment downloader + decrypt AES-128-CBC | aes, cbc | 5 | Done | Passing | AES-128 key fetched once per URI; IV from tag or media sequence |
| V8 | MPEG-DASH / MPD | ✔ | SegmentTemplate/List/Base | — | 5 | Done | Passing | SegmentTemplate (number/time), SegmentList, BaseURL; first Period only; real FFmpeg-made DASH stream downloaded and merged to MP4/MKV |
| V9 | Separate audio+video download and merge | ✔ | Tracks at the same time, sharing all connections → `ffmpeg -c copy` to final file | ff | 5 | Done | Passing | End-to-end test builds a real HLS stream (separate audio/video renditions) with FFmpeg; skipped (reported) when FFmpeg is missing |
| V10 | TS→MP4 conversion direct to output | ✔ (6.43 b20) | Tracks assembled, then `ffmpeg` stream copy to MP4 | ff | 5 | Done | Passing | Tracks are assembled to a temporary .ts in the work folder, then stream-copied to MP4 (`aac_adtstoasc`) |
| V11 | Subtitles | ~ | WebVTT renditions → embedded in the output | ff | 5 | Done | Passing | WebVTT segments joined into one file and embedded (mov_text in MP4, WebVTT in MKV/WebM); X-TIMESTAMP-MAP offsets ignored; no TTML, no sidecar files |
| V12 | Resumable segmented media | ✔ | Per-segment state in DB | sqlite | 5 | Done | Passing | Per-track segment count + bytes saved after flush; resume truncates to the checkpoint |
| V13 | Metadata + filename from page title | ✔ | Extension sends title; ffprobe for streams | ff | 5 | Done | Passing | File named after the page title; language tags written for audio/subtitles |
| V14 | A/V sync verification | — | ffprobe start_time/duration comparison after mux | ff | 5 | Done | Passing | ffprobe stream durations compared after merging; a note is shown when they differ by more than max(1 s, 2%) |
| V15 | DRM-protected streams | ✗ | **Detected and refused** (Widevine/PlayReady/FairPlay/SAMPLE-AES) | — | 5 | Won't do | Passing | By design: SAMPLE-AES/non-identity KEYFORMAT and DASH ContentProtection are refused, live streams too |
| V16 | Video sites (YouTube and others) | ✔ | yt-dlp (bundled, separate program) reads the page; Velocity downloads the streams itself | ytdlp | 9 | Done | Passing | Panel on any page or frame with a video player; the page's own stream first, yt-dlp when needed; qualities per height/fps with sizes, audio per language, subtitles, audio-only M4A/MP3; 1 to 4 MB ranged pieces in parallel; FFmpeg merge; expired addresses read again (progress kept only for identical tracks); DRM formats never offered. Real YouTube end-to-end in Edge (e2e-browser.ps1 -Site), fake-yt-dlp service test, fuzz target. YouTube and Facebook: qualities read from the open page's player (menu in about 0.1 s), real videos in Chrome (e2e-capture.mjs --sites). Files named after the video's title. Tested sites and gaps: PROJECT_STATUS.md |

## 5. Scheduler & queues

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| Q1 | Multiple named queues | ✔ | `queues` in the settings (SQLite `settings` table) | sqlite | 4 | Done | Passing |  |
| Q2 | Main / Synchronization queue defaults | ✔ | Seeded queues | — | 4 | Done | Passing | Main and Synchronization queues by default |
| Q3 | Simultaneous downloads per queue | ✔ | Per-queue limit in vdmcore | — | 4 | Done | Passing |  |
| Q4 | Sequential vs parallel | ✔ | concurrency=1 vs N | — | 4 | Done | Passing | Per-queue limit 1 = sequential |
| Q5 | Start/stop at date/time | ✔ | Scheduler tick (1 s), Windows local time | win | 4 | Done | Passing | Start/stop times; one-time date |
| Q6 | Daily / weekly recurrence | ✔ | Weekday mask | — | 4 | Done | Passing | Days of the week (empty = every day) |
| Q7 | Periodic synchronization (re-check changed files) | ✔ | Header check (FTP: size/MDTM) every N minutes per queue | — | 4 | Done | Passing | Changed files (size/ETag/Last-Modified; FTP size/MDTM) are downloaded again, replacing the file |
| Q8 | Retry failed downloads N times in queue | ✔ | Setting per queue, else Options → Connection | — | 4 | Done | Passing | Scheduler → Files in the queue → Retries after an error (service test) |
| Q9 | Reorder via drag & drop; move between queues | ✔ | `position` column; UI drag | wpf | 4 | Done | Planned | Move to queue menu, Ctrl+Up/Down, drag rows to reorder or onto a queue (core tested; UI gestures need a manual check) |
| Q10 | Queue recovery after restart | — | Persisted running state | — | 4 | Done | Passing | Running/stopped state and waiting downloads restored after restart |
| Q11 | Post-queue actions: sound, notification, exit | ✔ | Action enum | win | 4 | Done | Passing | Notification, sound, exit |
| Q12 | Hang up modem / disconnect connection | ✔ | `RasHangUp` for RAS entries | win | 4 | Done | Planned | RAS hang-up implemented; not tested (no dial-up/VPN RAS connection here) |
| Q13 | Sleep / hibernate / shut down | ✔ | `SetSuspendState`; `shutdown.exe` with a 60 s cancellable countdown | win | 4 | Done | Partial | Off by default; shutdown has a 60 s cancellable warning; tested via the action log test mode, not by really shutting down |
| Q14 | Run program on completion | ✔ | User-configured exe + args, no shell | — | 4 | Done | Passing | Program + arguments as a vector (no shell) |
| Q15 | Prevent sleep while downloading | ✔ | `SetThreadExecutionState` | win | 4 | Done | Planned | SetThreadExecutionState while downloads run (setting, default on); needs a manual check |
| Q16 | Scheduled grabber projects | ✔ | Schedule tab: start and stop time, days, actions when done; run again every N hours | — | 6 | Done | Passing | Service test covers a clock start, stop and completion action. Velocity must be running |
| Q17 | Turn off computer when done (per-download) | ✔ | Same action engine | win | 4 | Done | Passing | Per queue (put the download in its own queue) |

## 6. Website grabber

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| G1 | Project wizard (start page, auth, filters) | ✔ | WPF project window (Start / Filters / Limits / Saving tabs) | wpf | 6 | Done | Passing | A tabbed editor rather than a step-by-step wizard; logins come from Options → Logins; UI smoke test drives it |
| G2 | Templates: all images / all audio / all video / whole site / custom | ✔ | Preset filter sets | — | 6 | Done | Passing | Images, audio, video files, documents, whole site, custom; own settings can be saved as templates (ui-smoke); a template only presets the filters; whole-site copy tested end to end |
| G3 | Recursive discovery, depth limit | ✔ | BFS crawler, `lol_html` link extraction | lol_html | 6 | Done | Passing | No JavaScript execution: links built by scripts are not found; frames, srcset, CSS `url()` and meta refresh are followed |
| G4 | Extension / URL pattern / regex filters, include/exclude | ✔ | Filter chain | regex | 6 | Done | Passing | `*`/`?` wildcards or `re:` regular expressions (size-limited); invalid patterns are refused when saving |
| G5 | Domain restriction (same site / list) | ✔ | eTLD+1 via `psl` | psl | 6 | Done | Unit | Same site (incl. subdomains), same host, or a domain list; files on other sites optional (CDNs), their pages never explored |
| G6 | Min/max file size filters | ✔ | Header request before listing | — | 6 | Done | Unit | One request per file when a size limit is set; files whose size the server does not report are left out |
| G7 | Preview discovered files before downloading | ✔ | Results grid with checkboxes | wpf | 6 | Done | Passing | Sizes show only when known (size filter set, or after download) |
| G8 | Duplicate URL detection, URL normalization | — | Normalized URL set | url | 6 | Done | Unit | Fragment dropped, host/port/dot-segments normalized; query strings kept (different queries are different files) |
| G9 | Preserve directory structure | ✔ | host/path mapping via sanitize | — | 6 | Done | Passing | `<host>[_port]/<path>`; every component sanitized and joined with `safe_join`; query strings add a short hash to the name |
| G10 | Rewrite links for offline browsing | ✔ | HTML link rewriter | lol_html | 6 | Done | Passing | HTML attributes (href, src, srcset, poster…) rewritten to relative local paths, `<base>` removed; CSS files are not rewritten (their relative links work with the kept structure) |
| G11 | Save/load/edit/resume projects | ✔ | `grabber_projects` table + export file | sqlite | 6 | Done | Partial | Projects, last run and results survive restarts (tested); a crawl interrupted by closing Velocity is shown as stopped and must be started again; export/import (`.vdmgrab.json`) not covered by an automated test |
| G12 | Download only new/changed files | ✔ | ETag/Last-Modified/size check | — | 6 | Done | Passing | Changed files are re-downloaded in place; locally deleted files are downloaded again; scheduled re-runs every N hours (schedule unit-tested, not run end to end) |
| G13 | Crawl limits, rate limiting, robots.txt respect | — | Max pages/files/depth, delay, robots.txt (on by default) | — | 6 | Done | Passing | One request at a time; robots.txt (RFC 9309: groups, wildcards, longest match, Crawl-delay up to 30 s; unreachable robots.txt = nothing allowed); turning it off shows a warning |
| G14 | Sign in on the site's own page | ✔ | WebView2 with a temporary profile; cookies kept in memory | WebView2 | 10 | Done | Passing | ui-smoke and service test. Uses the Edge runtime of Windows; the sign-in is gone when Velocity's service ends |
| G15 | Folder tree and statistics window | ✔ | Tree filters the list; window stays on top | wpf | 10 | Done | Passing | ui-smoke |

## 7. User interface

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| U1 | Main window: toolbar, menu, category tree, download list | ✔ | WPF, virtualized DataGrid | wpf | 2 | Done | Passing | Classic layout (toolbar with gradient icons, Categories panel, grid lines); UI smoke test via UI Automation |
| U2 | Status categories (All/Unfinished/Finished/Queues/Grabber) | ✔ | Tree filter | — | 2 | Done | Planned | All Downloads / Unfinished / Finished with their categories, Grabber projects, Queues; categories can be added, edited and deleted. Filter needs manual check |
| U3 | Columns: name, type, size, status, progress, downloaded, speed, avg speed, ETA, connections, URL, date, folder, queue, category | ✔ | Column chooser, persisted order/width | — | 2 | Done | Passing | All listed columns; show/hide via View > Columns, order and widths persisted |
| U4 | Sort, search, advanced filter | ✔ | CollectionView filter in the UI | — | 2 | Done | Planned | Column sort, search box (name/address), category/queue/status filter; no separate advanced filter dialog |
| U5 | Context menus | ✔ | Commands bound to core actions | — | 2 | Done | Planned | Manual check needed (menus cannot be automated in the build session) |
| U6 | Progress window with per-segment bar & connection table | ✔ | Segment map control, live events | — | 2 | Done | Partial | Tabs Download status / Speed Limiter / Options on completion, connections table, own taskbar button, minimize to tray with one green arrow icon and a menu of all hidden downloads, also those of a queue; the main window stays closed for browser downloads (ui-tray.ps1). Opens when one download is started (setting): ui-smoke.ps1 checks opening and minimizing |
| U7 | Speed graph + statistics | ~ | Rolling 2-min chart, custom lightweight control | — | 2 | Done | Planned | Rolling 2-minute speed graph in the progress window |
| U8 | System tray icon + menu | ✔ | Owned by vdmcore (`Shell_NotifyIconW`) | win | 2 | Done | Planned | Owned by vdmcore: Open, Pause all, Resume all, Exit; manual check needed |
| U9 | Desktop notifications (download complete dialog / toast) | ✔ | Tray icon notification (`Shell_NotifyIconW`); no separate completion dialog | win | 2 | Done | Partial | "Download complete" dialog (Options → Downloads; ui-smoke opens and closes it) and Windows notification from the tray icon (manual check needed) |
| U10 | Light / dark theme | ✔ | .NET 10 Fluent theme + system follow | wpf | 2 | Done | Planned | Fluent theme: System/Light/Dark, persisted; dark mode needs a visual check |
| U11 | Customizable toolbar / skins | ✔ | Button visibility/order; icon themes | — | 2 | Done | Passing | Columns (incl. hidden "Web page" column), View → Toolbar: show/hide each button, icons and text / icons only / text only / large buttons (also on the toolbar's right-click menu); View → Text size; Options → double-click action; follows Windows "Make text bigger". Default skin "Classic"; toolbar buttons Delete Completed and Tell a Friend. Colour themes: system/light/dark. Icon skins: View → Toolbar → Skin — 4 built-in (Standard, Colorful, Ocean, Sunset) and downloadable `.vdmskin` files (ZIP: skin.json + PNGs; checked: names, sizes, PNG signatures; docs/SKINS.md); sample "Badges" skin shipped (SkinsTests; ui-smoke shows the Badges pictures) (ui-smoke checks a customized toolbar and the Web page column) |
| U12 | High-DPI, PerMonitorV2 | ~ | App manifest | — | 2 | Done | Planned | PerMonitorV2 manifests for both executables |
| U13 | Keyboard shortcuts | ~ | Command key gestures | — | 2 | Done | Planned | Ctrl+N, Ctrl+G, Ctrl+Q, Ctrl+R/P, Ctrl+Up/Down, Del, Shift+Del, Enter, Alt+Enter, Ctrl+C, Ctrl+E, Ctrl+F, Ctrl+, … |
| U14 | Multilingual (resx, ~30 languages target) | ✔ | .resx (UI), `_locales` (extension), table (vdmcore tray/notifications); Options → General → Language | — | 7 | In progress | Passing | 9 languages: English, German, Spanish, French, Portuguese (Brazil), Arabic (RTL), Chinese (Simplified), Russian, Urdu (RTL); machine-assisted, need native review. Urdu: the browser extension and installer wizard stay English (no Chrome/Inno Urdu locale). Follows the Windows language by default. Users can add languages from a file (tested); ~30 built in like IDM not yet |
| U15 | Accessibility (UIA names, keyboard nav, text scaling) | ✔ | AutomationProperties, readable row names, `scripts/ui-a11y.ps1` audit | — | 7 | Done | Passing | `ui-a11y.ps1`: every control in the main, Add, Options (all tabs), Site grabber and Queues windows has a name and is keyboard-reachable (565 controls after the classic layout). Text size follows Windows "Make text bigger" and View → Text size. Progress, stream and About windows not audited; no screen-reader session recorded |
| U16 | Options dialog (all settings) | ✔ | Tabs: General, Save to (categories), Browser, Connection (incl. proxy, quota), Logins, Media, Security, Updates | — | 2–4 | In progress | Passing | IDM's nine tabs (General, File types, Save to, Downloads, Connection, Proxy / Socks, Sites Logins, Dial Up / VPN, Sounds); Velocity's own options (theme, language, media, security, updates) in a second window. The site include list (B11), TLS and IPv4/IPv6 options are not shown |
| U17 | Add URL / batch download (wildcard `*`, numeric ranges) | ✔ | Batch dialog with pattern expansion | — | 2 | Done | Passing | Several URLs at once; `[1-20]`, `[001-120]` (zero-padded), `[a-z]`, several ranges combined, at most 10,000 (BatchPatternTests; ui-smoke counts a pattern) |
| U18 | Drop target floating window | ✔ | Small topmost window | wpf | 2 | Done | Passing | View → Drop target: small always-on-top window; drop links from any program → add dialog; drag to move, double-click opens Velocity, position remembered (ui-smoke checks it opens on top). Lives while Velocity is open |
| U19 | Program font, Find next (F3) | ✔ | View → Font; Downloads → Find next | wpf | 10 | Done | Passing | ui-menus |
| U20 | Drag finished files out of the list | ✔ | FileDrop data, copy only | wpf | 10 | Done | Planned | The mouse gesture needs a manual check |

## 8. File organization

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| F1 | Default categories (Compressed, Documents, Music, Programs, Video, General) | ✔ | Seeded categories + extension lists | — | 2 | Done | Passing | |
| F2 | Custom categories, ext rules, domain rules | ✔ | Rule engine | — | 2 | Done | Passing | Extension rules and site rules per category (Options → File types → Sites; address or the page it came from; `*.example.com` = subdomains only) — unit test categorization |
| F3 | Per-category save folders; temp folder | ✔ | Settings | — | 2 | Done | Partial | Per-category folders tested; the temporary folder (Options → Save to) is not covered by a test |
| F4 | Duplicate filename handling (rename `name (2)`) | ✔ | Configurable policy | — | 2 | Done | Passing | |
| F5 | Move/rename after download | ✔ | Core command, cross-volume safe | — | 2 | Done | Passing | Auto-move into the category folder when the type was unknown; Downloads → Move or rename… for finished downloads (any folder, sanitized name, never overwrites, across drives) — service test move_and_rename_finished_download |
| F6 | Open file / open folder | ✔ | Shell open / `explorer.exe /select` | win | 2 | Done | Planned | Open / Open folder (Explorer selects the file); manual check needed |
| F7 | Delete record / delete with file (confirm) | ✔ | Recycle Bin (`SHFileOperationW` with undo) | win | 2 | Done | Passing | Delete moves the file to the Recycle Bin, or with the checkbox in the question deletes it for good, and removes the record (a file in use: message, record stays); "Remove from list only" keeps the file; both with confirmation (service.rs, ui-menus.ps1) |
| F8 | Import/export lists (text, IDM `.ef2`) | ✔ | Parsers/writers | — | 2 | Done | Unit | Tasks → Import list / Export list: text (one address per line) and IDM `.ef2` (referer, User-Agent, cookie, file name; passwords never read); imported entries go through the add dialog (ListFilesTests). Menu not driven by a UI test |
| F9 | Clipboard monitoring (opt-in) | ✔ | `AddClipboardFormatListener` | win | 4 | Done | Passing | Opt-in; copied links with a captured file type are offered in the confirm dialog: one or several, inside a text, behind a label (HTML), or named in the query; text marked private by a password manager is not read (`clipboard.rs`, own window station in the test) |
| F10 | History search, retention policy | ~ | List filter; auto-purge after N days | sqlite | 2 | Done | Passing | Search box; Options → General → remove finished downloads from the list after N days (list entries only, never files; checked hourly; unit test history_limit). No full-text index |
| F11 | Backup/restore settings | ~ | Export JSON | — | 2 | Done | Unit | Tools → Back up / Restore settings: JSON (`velocity-settings-1`), restore asks first and is validated by vdmcore; passwords stay in Credential Manager (ListFilesTests). Menu not driven by a UI test |

## 9. Network configuration

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| N1 | HTTP/HTTPS proxy | ✔ | CURLOPT_PROXY | curl | 4 | Done | Passing | |
| N2 | SOCKS4/4a/5/5h | ✔ | curl proxy types | curl | 4 | Done | Passing | SOCKS5h with user/password tested; SOCKS4 supported by libcurl, untested |
| N3 | System proxy + PAC | ✔ | WinHTTP `WinHttpGetProxyForUrl` | win | 4 | Done | Partial | WinHTTP (manual, auto-detect, PAC); parsing unit-tested, lookup smoke-tested |
| N4 | Proxy authentication | ✔ | curl proxy auth (Basic/Digest/NTLM) | curl | 4 | Done | Passing | Basic tested; Digest/NTLM offered but untested; no Negotiate/Kerberos for proxies |
| N5 | FTP proxy | ✔ | HTTP CONNECT tunneling for FTP | curl | 4 | Done | Planned | FTP through HTTP proxies uses a CONNECT tunnel; untested |
| N6 | Basic / Digest auth | ✔ | curl | curl | 4 | In progress | Passing | Basic tested; Digest/NTLM/Negotiate enabled in libcurl but untested |
| N7 | NTLM / Negotiate / Kerberos | ✔ | curl + SSPI with the site login's user name and password | curl | 4 | Unverified | Planned | Enabled in libcurl for downloads that have a login; untested (Kerberos requires a domain environment). Signing in with the current Windows account is not implemented |
| N8 | Site logins (per-site credentials) | ✔ | URL pattern → credential in Credential Manager | win | 4 | Done | Passing | Options → Logins; passwords in Credential Manager |
| N9 | VPN / dial-up compatibility | ✔ | Bind to interface option; RAS dial before queue | win | 4 | Unverified | Planned | Options → Dial Up / VPN: a RAS connection is dialled before a scheduled queue, with redial attempts. Not tried with a real modem or VPN entry. Binding to an interface is not built |
| N10 | Custom User-Agent, headers, cookies, referrer | ✔ | Per download | — | 4 | In progress | Passing | Referrer in the Add dialog; user agent, headers and cookie as handed over by the browser, an imported list or the CLI/IPC. Per-site profiles are not implemented |
| N11 | TLS verification on by default | — | Schannel revocation best-effort | curl | 1 | Done | Planned | On by default (Schannel, best-effort revocation); there is no setting to turn it off. No bad-certificate test yet |
| N12 | Connection profiles (speed presets) | ✔ | "Connection type/speed" setting → max conns | — | 4 | Done | Unit | Options → Connection → Connection type: slow / medium / high / very high fill in connections per download, per server and downloads at once; other numbers show "Custom" (ConnectionPresetsTests) |

## 10. Security & privacy

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| S1 | Authenticated pipe IPC, user-only ACL | — | DACL + token | win | 2 | Done | Passing | User-only pipe DACL, remote clients rejected, token + protocol check |
| S2 | Credential storage in Windows Credential Manager | — | `CredWriteW` | win | 4 | Done | Passing | Site, proxy and per-download passwords |
| S3 | Path traversal protection + filename sanitizing | — | `sanitize` module, fuzzed | — | 1 | Done | Passing | |
| S4 | Malformed response hardening | — | Bounded sizes; mutation fuzzing of every parser (`tools/fuzzkit`, runs in `cargo test` on stable) | — | 7 | Done | Passing | Headers, file names/paths, HLS, DASH, WebVTT, IPC, settings, grabber HTML/CSS/robots/patterns, native messaging, update envelopes. Fixed: HLS IV and byte-range panics, unbounded DASH timelines/padding. Not coverage-guided (no cargo-fuzz/libFuzzer on stable Windows) |
| S5 | Safe process execution | — | Arg vectors only; full paths for Windows programs | — | 7 | Done | Passing | `scripts/check-source.ps1` (in `test-all.ps1`) fails on any shell launch; explorer.exe started by full path |
| S6 | Antivirus scan on completion | ✔ | Scanner of the user's choice (arg vector, `{file}`) or Microsoft Defender `MpCmdRun.exe`; result shown on the download + notification | — | 7 | Done | Passing | Off by default. Tested end to end with a stand-in scanner (clean and flagged files). Defender preset untested: Defender is not installed on the build machine. `IAttachmentExecute` not used |
| S7 | Mark of the Web | — | `Zone.Identifier` ADS with ReferrerUrl/HostUrl | win | 2 | Done | Passing | ZoneId=3 with HostUrl/ReferrerUrl (credentials stripped) |
| S8 | Privacy-conscious logs | — | URLs with query strings redacted by default | — | 2 | Done | Passing | Logs omit query strings, fragments and credentials |
| S9 | Dependency vulnerability scanning | — | `cargo audit`, `dotnet list package --vulnerable`, `npm audit` | — | 7 | Done | Passing | `scripts/audit-deps.ps1` (needs network). First run found RUSTSEC-2026-0620 (curve25519-dalek) and RUSTSEC-2026-0459 (bundled SQLite); fixed by upgrading ed25519-dalek 3 and rusqlite 0.44 |
| S10 | No telemetry / ads / hidden connections | — | Policy + static check + network audit | — | all | Done | Passing | `check-source.ps1`: no built-in addresses (except the project's releases, read when the user asks for updates) or telemetry packages. `network-audit.ps1`: no connections in 60 s idle (sampling every 250 ms; DNS lookups are not attributed to the process) |

## 11. Updates

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| UP1 | Manual + weekly automatic check | ✔ | Signed manifest on the latest GitHub release (or another address); weekly check opt-in | ed25519-dalek | 7 | Done | Passing | Nothing is contacted until the user asks. Trusted key: `installer/update.pub`; every release must carry `update.json`. Weekly timing unit-tested; a real week-later check not observed |
| UP2 | Release notes display | ✔ | Manifest field, shown in Options → Updates | — | 7 | Done | Passing | Plain text; UI smoke test checks the offer |
| UP3 | Signature + hash verification | — | Ed25519 (strict) over the payload + SHA-256/size of the installer, re-checked before start; expiry and rollback protection | — | 7 | Done | Passing | Unit, fuzz and end-to-end tests (forged key, tampered payload/installer, older data) |
| UP4 | Safe install preserving data; rollback | — | Silent Inno upgrade over the existing install | — | 7 | Partial | Partial | Verified installer is started with `/SILENT /SUPPRESSMSGBOXES /NORESTART` over a running Velocity, which stays open if the installer is refused (tested with a stand-in installer); data in %LOCALAPPDATA% is kept (I4). Rollback to the previous version is not implemented: older downloaded installers are deleted |

## 12. Installer

| ID | Feature | IDM | Approach | Deps | M | Impl | Test | Known limitations |
|---|---|---|---|---|---|---|---|---|
| I1 | Wizard, custom dir, shortcuts, startup option | ✔ | Inno Setup 6 (`installer/velocity.iss`), 7 wizard languages | — | 8 | Done | Passing | `test-installer.ps1`: silent install, Start menu shortcut, sign-in option, browser option. The interactive wizard pages were not driven by a test (manual check) |
| I2 | Runtime dependencies bundled | ✔ | .NET 10 self-contained (ReadyToRun); Rust with static CRT | — | 8 | Done | Passing | Build checks with dumpbin that no Visual C++ runtime DLL is needed. FFmpeg (LGPL) and yt-dlp are bundled since 0.2.0; the installer test runs both. Not tried on a clean Windows install |
| I3 | NM host registration for all browsers | ✔ | Installer runs `vdm-nmhost --register` (HKCU); uninstall unregisters | — | 8 | Done | Passing | Per user (also in all-users installs: registered for the installing user) |
| I4 | Upgrade preserving settings | ✔ | Same AppId; data in %LOCALAPPDATA%; `vdmcore --shutdown` before files are replaced | — | 8 | Done | Passing | Tested over a running service; `/LAUNCH` reopens Velocity after silent (update) installs |
| I5 | Uninstall with optional data keep | ~ | Question at uninstall (default: keep); `/DELETEDATA` | — | 8 | Done | Passing | Removes program, shortcuts, sign-in entry, browser registration; closes Velocity and the browser bridge first; Start menu shortcut and Programs and Features entry (`test-uninstall.ps1`); downloaded files are never touched |
| I6 | Code signing | ✔ | signtool if certificate supplied (`-SignCertThumbprint`) | — | 8 | Done | Planned | No certificate available: the release is unsigned (SmartScreen warns); the signing step is untested |
| I7 | ARM64 build | ~ | Rust + .NET support ARM64 | — | 8 | Planned | Planned | Not built: no ARM64 toolchain or hardware here |

## 13. Platform support

| Target | Status |
|---|---|
| Windows 11 x64 | Primary, tested on dev machine |
| Windows 10 x64 (22H2) | Supported; to be tested in a VM |
| Windows 11 ARM64 | Build planned; untested without hardware |
| Windows 7 / 8.1 / XP | **Unsupported**: .NET 10 and current Rust MSVC toolchains do not support them |
