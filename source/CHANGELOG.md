# Changelog

All notable changes are recorded here. Format: Keep a Changelog; versions: SemVer.

## [Unreleased]

## [0.7.9] - 2027-01-02

### Changed
- Videos download faster: picture and sound arrive at the same time and share
  all connections, YouTube pages are read about a second quicker, and a finished
  download is completed at once instead of up to half a second later.
- A video that is a plain file shows its quality in the panel and is saved under
  the video's title, not under a name like "a81f3.mp4". The site's other
  qualities are added to the same menu, without a second click.
- Titles leave out what the site adds to them ("- YouTube", "| TED Talk").
- Qualities are named as on the sites: wide films are "1080p", not "804p". Rows
  such as "mobile" or "lowest" are gone when real qualities are known.
- Errors of video sites say what to do (sign in, try later, not offered in your
  country) instead of showing yt-dlp's text, and a site that cannot be reached
  is reported after one try.

### Fixed
- Videos were forgotten ("no longer available") when the page only changed
  details of its own address after loading.
- Translated Bilibili pages offered one video without a quality.

## [0.7.8] - 2027-01-02

### Changed
- A download from the browser no longer opens the main window. "Download File
  Info" comes alone, with its own taskbar button, above other programs, and the
  keyboard stays where you are typing. Several questions can be open at once.
- Hidden downloads have their own tray icon, a green arrow, beside Velocity's
  globe. Its menu is a normal Windows menu; "Restore all" appears from two downloads.
- Downloads started by a queue or several at once are listed under that icon.
- Closing the main window leaves the download windows open. "Download complete"
  also appears when only the main window was closed.

## [0.7.7] - 2027-01-01

### Changed
- Downloads minimized to the tray share one icon. Its menu has "Restore all
  download windows" and one line for each download, for example "5% film.mkv".
  Pause and Cancel are in the download window, no longer in this menu.
- The button for it in the title bar of the download window is a green arrow.

### Fixed
- Closing the main window also closed downloads that were minimized to the tray.
  They stay there now, and Velocity ends with the last of them.

## [0.7.6] - 2026-12-26

### Changed
- The video panel shows title, quality, file type and size, for example
  "Episode 42 – 1080p HD · MP4 · ≈ 284.5 MB". The size of streams is estimated.
- Streams are named after the page, never after their address.

### Fixed
- After an update of Velocity the video panel said "Velocity did not answer" and
  listed raw stream files, because the browser still ran the old background part
  of the extension. The panel now works with it, and the extension reloads itself.

## [0.7.5] - 2026-12-26

### Added
- The question of Delete has a checkbox "Delete permanently from this PC": the
  files are removed completely instead of going to the Recycle Bin. It is empty each time.

## [0.7.4] - 2026-12-26

### Added
- Updates from GitHub: Options → Updates (or Help → Check for updates) looks at
  the latest release; "Update now" downloads, verifies and installs it. An
  address no longer has to be entered.
- The download window can be minimized to the tray (button in its title bar and
  Alt+Space menu). Its icon shows the progress; click it to open the window,
  right-click it to pause or cancel.
- Videos shown inside other pages (YouTube, Vimeo and others in a frame) are offered.
- "More qualities…" in the video panel when a site has more than the file on the page.
- Copied links: several at once, links inside a text, links behind a label
  (Word, mail, web pages) and file names in the query of an address, all in one
  window. Links with a label can also be dragged onto Velocity.

### Changed
- A video picked in the browser opens "Download File Info" first, like every
  other download, with its name, folder and size. "Download all" still starts at once.
- The update installer is downloaded over several connections, with progress.
  Velocity stays open when Windows' permission question is refused.
- The video panel offers the stream the page itself plays, chosen by the length
  of the video on screen (not an advertisement), and asks yt-dlp only when needed.
- Site videos are downloaded in pieces of 1 to 4 MB (10 MB before), and their
  progress moves with every byte received.
- A server that does not answer is given up earlier and asked again.
- Qualities that a stream lists once per server are shown once.

### Fixed
- YouTube sometimes gives addresses that stop after the first megabyte: noticed
  before the download starts, and the page is read again.
- Videos refused with "403" because Referer, Origin or the site's own cookies were missing.
- Vimeo videos that yt-dlp reads only when signed in.
- Pages with several videos were refused; the first one is offered.

### Security
- Cookies of a page are sent only to servers of the same site, not to the
  separate video servers.
- Copied text that a password manager marks as private is never read.

## [0.7.3] - 2026-12-24

### Changed
- Delete (toolbar, menu, Del key) also deletes the downloaded files: they go to
  the Recycle Bin, after a question. "Remove from list only" (Shift+Del) keeps them.

### Fixed
- When a file cannot be deleted because a program uses it, a message says so and
  the download stays in the list. Before, the entry vanished and the file stayed.

## [0.7.2] - 2026-12-24

### Changed
- YouTube and Facebook: the qualities are read from the open page and show at
  once; YouTube's addresses are read while you choose, in about half the time.
- Videos in a Facebook feed are recognized (the one that fills most of the screen).
- Facebook videos of unknown size are downloaded in several pieces, with progress.
- H.264 is preferred for MP4; AV1, VP9 and HEVC are named in the panel's menu.

### Fixed
- Pieces of Facebook and Instagram videos, and tracks without sound, were
  offered as whole videos and saved as broken files.
- Facebook's SD and HD files were not offered.
- A server answer shorter than requested could damage a video unnoticed.
- A video much shorter than its page says is reported as failed, not complete.
- Titles with a slash ("AC/DC") lost the part before it in the file name.

## [0.7.1] - 2026-12-24

### Fixed
- Installing over a running Velocity closes its window, browser bridge and
  background service by itself. Before, an open browser could start them again
  and keep files locked during the installation.

## [0.7.0] - 2026-12-24

### Added
- Refresh download address opens the file's web page and takes over the new
  address when the browser starts the file again.
- Browser: a Download button when several links are selected; file sizes in
  "Download all links"; a choice of the file types the video panel offers;
  optional use of the browser's proxy (VPN extensions).
- Store-ready extension packages (`npm run pack`, `docs/STORE_GUIDE.md`).
- Command line: `/d /p /f /n /a /s /h /q`. `vdm:` links from other programs
  open Velocity, which always asks first.
- Finished files can be dragged from the list to a folder or program.
- View → Font; Find next (F3); retries per queue.
- Languages added by the user: Options saves the texts to translate and reads
  the translated file.
- Site grabber: sign in on the site's own page, start and stop times, actions
  when done, own templates, folder tree, statistics window.
- MMS (Windows Media) streams.
- "Uninstall Velocity Download Manager" in the Start menu, next to Velocity.
- The entry in Windows' installed programs list (Settings and Control Panel)
  links to the project page, support and new versions.

### Fixed
- "Download complete" was not shown, and the progress window stayed open, for
  files that finished at once.
- Uninstalling while Velocity or a browser is open closes Velocity and the
  browser bridge first, so no program files are left behind.

## [0.6.3] - 2026-12-22

### Changed
- The installer installs to `C:\Program Files\Velocity Download Manager` and asks
  for administrator rights. An older per-user installation is removed; settings,
  the download list and the sign-in and desktop icon choices are kept.
  `/CURRENTUSER` still installs without administrator rights.
- Speed, downloaded size, percentage, bars and time left glide to new values
  instead of jumping (list, status bar and progress window).

### Fixed
- Browser and Velocity could both download the same file when Velocity's bridge
  was slow to answer. The browser's copy is now paused before Velocity is asked,
  is always removed once Velocity took the file, and a file the browser already
  finished is not downloaded again.

## [0.6.2] - 2026-12-22

### Changed
- New logo: a round green globe with golden continents and the download arrow.

## [0.6.1] - 2026-12-22

### Added
- The installer includes Node.js, which yt-dlp needs to list all YouTube
  qualities; nothing else has to be installed by hand.

### Changed
- New logo: a green tile with a world map and the download arrow (program,
  tray, installer and browser extension).

### Fixed
- vdmcore.exe's file properties show the right version (was always 0.1.0).

## [0.6.0] - 2026-12-22

### Added
- Classic layout: main window, "Enter new address", "Download File Info",
  download progress (three tabs), "Download complete", Properties, Scheduler
  and Options (nine tabs) follow the arrangement and colours of the classic
  Windows download managers. All icons are drawn for Velocity.
- "Classic" toolbar skin (now the default); toolbar buttons Delete Completed
  and Tell a Friend, queue arrows next to Start Queue and Stop Queue.
- Category tree with sub-categories under All Downloads, Unfinished and
  Finished; add, edit and delete categories; grabber projects and queues.
- Options: Dial Up / VPN (dial before a scheduled queue, redial), Sounds,
  exceptions for connections per server, temporary directory, duplicate-link
  handling, browser choice, keys that prevent or force catching a download,
  items of the browser menu, addresses never caught.
- After a single download: hang up, exit Velocity, turn off the computer.
- A description for each download, shown in the list.

### Fixed
- Slow connections: received data is written at least every half second.
  Progress stood still until 1 MB had arrived on a connection.

### Changed
- The browser's video panel looks like the new windows ("Download this video").
- An existing toolbar and column arrangement is reset once to the new layout.
- Documentation corrected to match the 0.5.0 code (feature matrix,
  architecture, browser integration, project guide).

## [0.5.0] - 2026-12-14

### Added
- Toolbar icon skins (View → Toolbar → Skin): Standard, Colorful, Ocean,
  Sunset built in; downloadable `.vdmskin` skins can be installed and
  removed (format in docs/SKINS.md). The sample skin "Badges" comes with
  the installer (`skins\Badges.vdmskin`).

### Fixed
- The UI smoke test waits for controls of newly opened windows instead of
  failing on a busy machine.

## [0.4.0] - 2026-12-14

### Added
- Russian and Urdu (right-to-left) translations of Velocity and the tray;
  Russian also for the browser extension and the installer.
- View → Toolbar: choose the buttons and the style (icons and text, icons
  only, text only, large buttons); also on the toolbar's right-click menu.
- Velocity follows Windows' "Make text bigger" setting, also when it changes.
- Options → Connection → Connection type presets (slow to very high).

## [0.3.0] - 2026-12-14

### Added
- Options → General: remove finished downloads from the list after N days
  (files are never deleted).
- Downloads whose folder drive is missing (USB disk, network share) wait and
  continue by themselves when it returns.
- Batch download: `[1-20]`, `[001-120]` and `[a-z]` in an address add the
  whole series (several ranges combine; at most 10,000 addresses).
- View → Drop target: a small always-on-top window that takes links dropped
  from any program.
- Tasks → Import list / Export list (text or IDM `.ef2`); Tools → Back up /
  Restore settings.
- "Web page" column (the page a download came from), View → Text size,
  Options → what double-clicking a download does.
- Downloads → Move or rename… for finished downloads.
- Categories by site (Options → File types → Sites).
- Video panel options: minimum media file size, "Audio only" entries on/off.

### Fixed
- Velocity could crash while saving its window layout before a position
  had been set (found by the UI test).
- Columns added in a new version kept their place only if the saved layout
  listed every column.

## [0.2.0] - 2026-12-13

### Added
- Video sites: YouTube and the many other sites yt-dlp supports. The
  browser panel appears on any page with a video player and lists the
  page's qualities (with sizes), audio only (M4A/MP3); *Add URL* / *Add
  video* accept video page addresses. yt-dlp (bundled, pinned version,
  SHA-256 checked at build time) only reads the page; Velocity downloads the
  streams itself in parallel ranged pieces and merges them with FFmpeg.
  Expired addresses are read again before resuming; a track whose file
  changed starts over instead of mixing data. DRM-protected formats are
  never offered.
- Options → Media: yt-dlp on/off, its path, version and JavaScript runtime,
  and an *Update yt-dlp* button (the only time it contacts GitHub).
- The installer includes FFmpeg (LGPL build) and yt-dlp with their licenses.
- `scripts/get-tools.ps1` (fetches the pinned yt-dlp); `e2e-browser.ps1 -Site`.

### Fixed
- Pieces of adaptive streams (YouTube `videoplayback?range=…`) are no longer
  offered as separate files.

## [0.1.1] - 2026-12-12

### Fixed
- Browser downloads that finish quickly (small Google Drive files, for
  example) were saved by both the browser and Velocity when the hand-off to
  Velocity took longer than the download. The extension now holds the
  browser's download until it has decided, so the browser cannot finish it
  first. `e2e-browser.ps1 -Fast -SlowHost` reproduces the case.
- The download window did not open when a download started, and it was owned
  by the main window (no taskbar button, minimized with it). It now opens
  when the user starts one download from the add, browser or stream dialog
  (Options → General, on by default) and is a window of its own that
  minimizes separately.

## [0.1.0] - 2026-12-12

### Added
- M8: installer `release/DownloadManager_Setup_x64.exe` (Inno Setup 6):
  per-user install without administrator rights (all users optional), Start
  menu and optional desktop shortcut, browser-bridge and sign-in options,
  six wizard languages, clean upgrade (stops the service first, keeps
  settings, `/LAUNCH` for update installs), uninstall that asks about user
  data (`/DELETEDATA`). Self-contained .NET runtime, Rust built with the
  static C runtime, browser extension folders, LICENSE, README and
  third-party license texts included.
- M8: `vdmcore --shutdown` (stop the running service cleanly);
  `scripts/build-release.ps1` (optional update key and code-signing
  certificate) and `scripts/test-installer.ps1`.
- M7b: translations. Velocity, vdmcore's tray menu and notifications, and the
  browser extension are available in English, German, Spanish, French,
  Portuguese (Brazil), Arabic (right-to-left layout) and Chinese
  (Simplified). Machine-assisted; review by native speakers is welcome.
  Options → General → Language (default: the Windows language; applies when
  Velocity is opened again). `VDM_LANGUAGE` overrides it for tests, including
  the `qps-ploc` pseudo-language that marks every translated string.
- M7b: `scripts/ui-l10n.ps1` finds interface text that is not translated;
  `LocalizationTests` and the extension's i18n tests check every language
  for missing keys, placeholders and access keys; `e2e-browser.ps1 -Lang`.
- M7: update checks. Signed update information (Ed25519 over the payload,
  product/channel/expiry/rollback checks, installer size and SHA-256 checked
  after download and again before it starts). Off by default: nothing is
  contacted until the user enters an update address; "Check now" and an
  optional weekly check. Options → Updates (release notes, Download update,
  Install update) and Help → Check for updates. `vdm update-keygen` and
  `vdm update-sign` for the release owner; builds trust the public key in
  `VDM_UPDATE_PUBKEY` at compile time. IPC `update_status/check/download/install`
  and the `update` event; new crate `vdm-update`.
- M7: virus scan of finished downloads (off by default): Microsoft Defender
  or any scanner program, run with an argument vector; a reported problem is
  shown on the download and in a notification. Options → Security.
- M7: `tools/fuzzkit` mutation fuzzing on stable Rust, run in `cargo test`, for
  every parser that reads outside data (engine, vdmcore, native host, updates).
- M7: `scripts/check-source.ps1` (no shell launches, no built-in network
  addresses, no telemetry packages; part of `test-all.ps1`),
  `scripts/audit-deps.ps1` (cargo audit, NuGet, npm), `scripts/network-audit.ps1`
  (idle connection audit), `scripts/ui-a11y.ps1` (accessibility audit),
  `scripts/bench-scale.ps1` (10,000-download history).
- M6: site grabber. Projects (saved in the database, export/import as
  `.vdmgrab.json`) with templates (images, audio, video files, documents, whole
  site, custom); breadth-first exploration with depth, page and file limits,
  pause between requests, same-site/host/domain-list scope; file type,
  wildcard/regular-expression and size filters; robots.txt obeyed by default
  (RFC 9309, Crawl-delay); preview with checkboxes, then download with the
  site's folder structure; whole-site copies with links rewritten for offline
  browsing; later runs mark unchanged files and replace changed ones in place;
  optional re-run every N hours. Velocity: Site grabber window (Ctrl+G).
- M6: IPC `grabber_list/save/delete/start/stop/results/download` and the
  `grabber` event; database schema 2; `Engine::fetch`; test server
  `--static` folder with robots.txt and ETags.
- M5: video and audio streams. HLS (master/media playlists, byte ranges,
  fMP4 init, AES-128) and DASH (SegmentTemplate number/time, SegmentList,
  BaseURL) parsing; quality, audio and subtitle choice; segmented downloads
  with parallel connections, in-order assembly and crash-safe resume; DRM and
  live streams detected and refused. FFmpeg (external, optional) merges
  audio+video, remuxes to MP4/MKV/WebM, converts to MP3 and checks A/V sync.
- M5: vdmcore `media_probe` and media `add`; host messages `media_info` and
  `add_media`; Velocity stream dialog (also opened for .m3u8/.mpd addresses in
  Add URL) and Options → Media (FFmpeg path, default format, panel on/off).
- M5: extension detects streams and media files a page loads (webRequest,
  observe only), shows a "Download video" panel in a closed shadow root and
  lists them in the popup.
- Tests: synthetic HLS routes in vdm-testserver (clear, AES-128, fMP4, DRM,
  live, failing segment) and a static-folder route; `e2e-browser.ps1 -Media`
  clicks the in-page panel in real Edge; UI smoke covers the stream dialog.

- M4b: named queues (Main, Synchronization, custom) with per-queue
  parallelism, order (move up/down, drag and drop), move between queues;
  scheduler (start/stop times, days, one-time date); download quota (MB per
  hours); actions when a queue finishes (notification, sound, run program,
  exit, hang up, sleep, hibernate, shutdown with 60 s warning; off by default);
  periodic synchronization (changed files re-downloaded in place); clipboard
  monitoring (opt-in); keep the PC awake while downloading; Queues window,
  queue tree, Add-dialog queue picker, quota/clipboard/sleep options.
- M4a: speed limits (global, per download, live), per-host connection limit,
  network-change wake-up, FTP/FTPS, HTTP/SOCKS proxies and Windows system proxy
  (PAC), site logins and passwords in Windows Credential Manager, Options →
  Connection/Logins, progress-window speed limit; FTP and SOCKS5 test servers.
- M3: browser integration. `vdm-nmhost.exe` native messaging host (caller
  check, size limits, starts vdmcore outside the browser's job, per-user
  registration for Chrome/Edge/Chromium/Brave/Firefox incl. Opera/Vivaldi via
  Chrome's key, clean unregistration). Extension (MV3, Chromium + Firefox
  builds): download catching with safe hand-off, context menus (link, media,
  selection, all links), link picker, toolbar popup with status and on/off
  switch, Alt+click bypass, Alt+Shift+V shortcut, opt-in cookie hand-off.
- M3: vdmcore: browser hand-off with optional confirmation (Velocity opens a
  pre-filled dialog), duplicate-address detection, browser settings.
- M3: Velocity: confirmation of browser downloads, "already in the list"
  prompt, Options → Browser tab with registration status.
- M3: real-browser end-to-end test in Edge (`scripts/e2e-browser.ps1`).
- M2: `vdmcore.exe` background service: single instance per user, named-pipe
  IPC (user-only DACL, remote clients rejected, session token, protocol
  version), download manager (parallel limit, queue, auto-resume of downloads
  interrupted by a crash or shutdown), live progress events, categories with
  automatic folders (decided after the server names the file), Mark of the
  Web, Recycle Bin deletion, restart and safe URL refresh, settings with
  start-at-sign-in, tray icon with notifications, privacy-redacted log.
- M2: IPC message schema (`vdm-proto`) with shared JSON fixtures checked by
  Rust and C# contract tests.
- M2: Velocity.exe (WPF, .NET 10, Fluent light/dark theme): main window with
  category tree, sortable/customizable columns, search, toolbar, menus,
  context menu, keyboard shortcuts, drag-and-drop of links, status bar;
  Add-download dialog (batch URLs, folder, name, connections, checksum,
  referrer, credentials); progress window with segment map and speed graph;
  Options dialog; persisted window and column layout.
- M2: original application icon (`scripts/make-icon.py`).
- M2: UI smoke test via Windows UI Automation (`scripts/ui-smoke.ps1`).
- M1: download engine (`vdm-engine`): probe on the first connection, dynamic
  segmentation with work stealing, bounded ranges with connection reuse,
  1 MiB buffered positioned writes into sparse part files, flush-then-commit
  checkpoints, retries with exponential backoff/jitter/Retry-After, If-Range
  and ETag validation, 16 KiB overlap check when the server has no validators,
  Content-Disposition (RFC 6266/5987) filenames, redirect tracking,
  never-overwrite finalization (`name (2).ext`), MD5/SHA-1/SHA-256 checks,
  unknown-length and no-range servers, 0-byte files.
- M1: `vdm-store`: SQLite (WAL, synchronous=FULL) with versioned schema,
  atomic segment-table saves, integrity check, interrupted-download recovery.
- M1: `vdm` CLI (`get`, `resume`, `list`, `rm`) with Ctrl+C pause.
- M1: crash test (hard kill + resume), local benchmark script, performance report.
- M0: repository, architecture docs, ADRs 0001–0003, feature matrix, build
  skeleton (Rust workspace, WPF solution, browser extension), fault-injecting
  local test server `vdm-testserver` with integration tests.

### Fixed
- Test instances of vdmcore (own data folder) no longer touch the user's
  "start at sign-in" entry; vdmcore reads that entry at start, so the
  installer option and Options agree, and writes it only when it changes.
- The saved column layout of the download list is keyed by column, not by
  its header text (layouts saved before this version are reset once).
- Security (found by fuzzing and review): an HLS `IV=` value with non-ASCII
  characters crashed the playlist parser; `#EXT-X-BYTERANGE` and DASH ranges
  near 2^64 overflowed; a DASH `SegmentTimeline` repeat count or `%0Nd`
  padding could request unbounded memory (now capped at 200,000 segments per
  track, 1,000,000 per manifest, 64 MB of addresses, 32 digits of padding).
- Security: dependencies with advisories upgraded (curve25519-dalek 5.1 via
  ed25519-dalek 3, RUSTSEC-2026-0620; SQLite via rusqlite 0.44 /
  libsqlite3-sys 0.41, RUSTSEC-2026-0459).
- Security: explorer.exe is started by its full Windows path.
- Performance: adding a download no longer reads the whole history to find
  duplicates (indexed address columns, database schema 3); listing reads all
  downloads in two queries instead of two per download.
- Accessibility: list rows (downloads, grabber results, categories, logins,
  queues) were announced as .NET type names by screen readers.
- UI smoke test: the native host received a UTF-8 byte-order mark from
  Windows PowerShell's redirected stdin.
- Media: subtitle segments are joined into one WebVTT file before merging
  (each segment's `WEBVTT` header used to end up in the cue text).
- Media: WebM output converts H.264/AAC and other non-WebM codecs to VP9/Opus
  instead of failing on stream copy.
- UI smoke test: pauses the large download by name (the first row could
  already be complete); windows are found by type, not only by name.
- Tests: the FFmpeg merge test now writes in-band MPEG-4 headers, covers
  subtitles, WebM and a real DASH stream, and was run with FFmpeg 9.1.
