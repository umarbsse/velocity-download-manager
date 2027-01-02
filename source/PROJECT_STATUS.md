# Project status

Last updated: 2027-01-02

The repository was split into `source/` (this folder) and `installer/` (built
installer and user instructions; formerly `release/`) on 2026-12-22. Older
entries below use the old paths.

## Documentation check (2026-12-22, no code changes)

- FEATURE_MATRIX, ARCHITECTURE, BROWSER_INTEGRATION, PERFORMANCE and ADR 0003
  compared with the 0.5.0 source and corrected. No tests were run.
- Built but without a test of the working case: refreshing a download address
  (R8), NTLM/Kerberos logins (N7).
- Not in the code although older text suggested it: per-site request profiles
  (N10), sign-in with the current Windows account (N7), update rollback (UP4),
  restoring a damaged database from a backup (ADR 0003), the site include list in Options (B11).
- Open items: those above, plus more languages, VPN/dial-up connecting (N9),
  HTTP/3 (E6), ARM64 (I7), and the release items under "Next" below.

## Last verified change: 0.7.9 — faster video sites, better names (2027-01-02)

- Engine: `download_tracks` in `media/run.rs` runs all tracks at once; `Slots` shares
  the connections, `Checkpoint` flushes every track before a state is saved.
  The manager's ticker wakes up when a download ends (`any_finished`).
- `ytdlp.rs`: YouTube without stream lists (same qualities, checked), `known_address`,
  `explain` (texts for the user), no second try for `hopeless` errors, and a sign-in
  request goes straight to the browser's cookies, if the user allows them.
- Extension: `videoTitle`, `pictureQuality` (same rule as `quality_of` in `site.rs`), `samePage`.
- Release builds in turns on the same videos, three times each, old → new: YouTube 720p
  (30 MB) 5.0 → 2.3 s, its page 4.7 → 3.6 s, Twitch clip 4.5 → 3.9 s, TED 12.3 → 10.8 s.
- Real pages in Chrome (`e2e-capture.mjs --sites`, whole video decoded): YouTube, TED,
  Twitch clip, streamable, Odysee, ok.ru, Rutube. Bilibili: menu only, its video
  server cannot be reached from this network.
- Passing: Rust 297, .NET 85, extension 56, clippy, fmt, check-source, e2e-capture, network-audit,
  ui-tray, ui-smoke, ui-menus, ui-a11y, ui-l10n, test-uninstall, test-installer-move.
- UI tests find windows with `ui-windows.ps1` (Velocity's own only): searching the whole
  desktop took 30 s a time while another program did not respond.
- Not tested: Facebook, Instagram, X and Reddit (not reachable from this network), TikTok
  (error page), Dailymotion and Rumble (player did not start in the test browser). YouTube
  asks this network to sign in for many videos; that is respected, not worked around.
  Protected (DRM) videos, as Vimeo now uses for some, are not downloaded.

## Earlier change: 0.7.8 — main window stays away, as in IDM (2027-01-02)

- vdmcore starts `Velocity.exe /background` for a question (`park_all`) or a queue
  (`start_queue`); `MainWindow` then exists without being shown (`EnsureHandle`).
  `InUse` in `MainWindow` says what keeps Velocity running; it ends 3 s after the last use.
- Questions: `Ui.StandAlone`. `DownloadInfoWindow.ShowAlone` is not modal; the list
  and stream dialogs still are. Setting a focused control there takes the keyboard
  from the program in front, so none is set.
- `ListInTray`: a download that starts without a window goes to the tray after 1.5 s.
- New test `ui-tray.ps1`. Passing: Rust 291, .NET 85, extension 53, clippy, fmt, check-source,
  ui-tray, ui-smoke, ui-menus, ui-a11y, ui-l10n, e2e-capture, network-audit, test-uninstall, test-installer-move.
- IDM's behaviour comes from the user's pictures and public notes, not from a copy of IDM here.

## Earlier change: 0.7.7 — one tray icon for all downloads (2027-01-01)

- `DownloadTray.cs` is now one icon for every hidden `ProgressWindow`; its menu
  lists them. `MainWindow.OnClosing` hides the main window while downloads are in
  the tray; `CloseWhenUnused` ends Velocity after the last one.
- Tested by `ui-smoke.ps1` (one download) and once by hand-written UI Automation
  with two downloads: menu, one restored, all restored, finished while hidden.
- Passing: Rust 291, .NET 84, extension 53, clippy, fmt, check-source, ui-smoke,
  ui-menus, ui-a11y, ui-l10n, e2e-capture, network-audit, test-uninstall, test-installer-move.
- `ui-smoke.ps1` and `ui-menus.ps1` need a connected, unlocked desktop that nobody
  uses meanwhile: switching to other windows makes ui-smoke stop at changing places.

## Earlier change: 0.7.6 — video panel after an update (2026-12-26)

- Seen on a user's PC: panel files of 0.7.5 with the background script of 0.7.1,
  which does not know `media-best`. `bestOfOlder` in `panel.ts` reads the streams
  one by one then; `updated.ts` reloads the extension when the files on disk have
  another version (once per version). Tested by `e2e-capture.mjs --only update`.
- How Chrome came to mix the two was not reproduced, only the mix itself.
- `e2e-capture.mjs --sites … --panel` prints the rows of the real panel.

## Earlier change: 0.7.5 — delete permanently (2026-12-26)

- `DeleteDialog.cs` replaces the message box of Delete; `remove` has `permanent`
  (`FileFate` in `manager.rs`, `winutil::delete_for_good`). Files that are
  already in the Recycle Bin are not touched. Tested in `service.rs` and
  `ui-menus.ps1` (which looks into the Recycle Bin).

## Earlier change: 0.7.4 — updates from GitHub, video dialog, tray (2026-12-26)

- Updates: `update.rs` reads `update.json` of the latest GitHub release (constant
  `RELEASES`, the only built-in address). Trusted key: `installer/update.pub`;
  private key: `%USERPROFILE%\.velocity-release\update.key` on the publisher's
  computer, never in the repository. `build-release.ps1` writes `update.json`:
  every release must carry it. vdmcore keeps running until the installer closes
  it. 0.7.3 and older have no key: they need one manual installation.
- Videos from the panel go through `browser_add`; `probe_url` answers for videos.
- `ProgressWindow` draws its own title bar (`WindowChrome`) for the tray button;
  `DownloadTray.cs` is its icon.
- ui-smoke covers all three (update with a stand-in installer), `e2e-capture`
  has the case `video`. Not tested: Windows' permission question during a real update.
- Passing: Rust 290, .NET 84, extension 51, clippy, fmt, check-source, network-audit,
  ui-smoke, ui-menus (also with the release programs), ui-a11y, ui-l10n, all e2e-capture cases,
  test-uninstall, test-installer-move; the release vdmcore read, downloaded and
  verified an update signed with the real key. `test-installer.ps1` not run: it
  refuses while Velocity is installed on the computer.

## Also in 0.7.4: video sites and copied links (2026-12-24)

- Extension: `bestMenu` in `background.ts` picks the stream; players in frames;
  `vimeoPlayer`/`vimeoStreams`. Do not use `extraHeaders` in `webRequest`: Chrome
  then no longer wakes the sleeping worker (found by `e2e-capture.mjs`).
- vdmcore: `clipboard.rs` (test in its own window station: `tests/clipboard.rs`),
  yt-dlp retries in `read_site_as`, `whole_files` for YouTube addresses.
- Real pages in Chrome 159 (`e2e-capture.mjs --sites`, downloaded, decoded and
  length compared): YouTube (watch, Shorts, embedded, nocookie), Vimeo (page and
  embedded), TED, PeerTube, streamable, ok.ru, rutube, archive.org, media.ccc.de,
  videojs.com, plyr.io, hls.js demo, w3schools.
- Not working or not tested: Dailymotion (its player did not start in the test
  browser); Facebook, Instagram, TikTok, X and Reddit pages (not reachable from this
  network on that day); Vimeo later asked the test browser for a human check; IMDb
  likewise; Firefox; dropping a labelled link with the mouse.

## Earlier change: 0.7.3 — Delete also deletes the files (2026-12-24)

- `Manager::remove` reports files that could not be deleted. Tested in
  `service.rs` (locked file) and `ui-menus.ps1` (Delete and
  "Remove from list only" in the real window).

## Earlier change: 0.7.2 — faster and complete site videos (2026-12-24)

- The extension reads the player of the open YouTube/Facebook page
  (`extension/src/pagemedia.ts`) when the menu is opened; `AddRequest.page_media`
  carries it to vdmcore. Quality menu 4–11 s before, about 0.1 s now.
- YouTube is read with one yt-dlp player client first (`QUICK_YOUTUBE`), the
  full way if that fails.
- `e2e-capture.mjs --sites` in Chrome with real pages: two YouTube videos and
  five Facebook videos (video, reel, watch page, signed out); all complete and
  decoded without errors. Not tested: a signed-in Facebook feed, private
  videos, Instagram, Firefox.

## Earlier change: 0.7.1 — installing over a running Velocity (2026-12-24)

- `CloseVelocity` in `installer/velocity.iss`: moves the bridge aside, closes the
  window, stops vdmcore cleanly, ends the rest; only programs in the program
  folder. `test-uninstall.ps1` installs over running programs while a loop keeps
  starting the bridge (stand-ins, except the debug vdmcore); passes.

## Earlier change: 0.7.0 — remaining IDM features (2026-12-24)

- The features missing against IDM 6.43 (see CHANGELOG 0.7.0). Tests: Rust 270,
  .NET 83, extension 39, clippy, fmt, check-source, audit-deps, network-audit,
  ui-smoke, ui-menus (new), ui-a11y (645 controls), ui-l10n (1494 texts), all
  e2e-capture cases in Chrome 159, test-uninstall, test-installer-move.
- Not tested: dragging files out of the list with the mouse, a real MMS server, Firefox with the new extension, a real VPN extension.
- Not done: catching downloads inside other programs (would need hooking them),
  30+ built-in languages (users can add their own), the store listings.

## Earlier change: uninstaller (2026-12-24)

- Start menu uninstall shortcut, project links in the Programs and Features
  entry, and open programs in the program folder are ended before removal
  (vdmcore is still stopped cleanly).
- `scripts/test-uninstall.ps1` (new; debug vdmcore plus stand-ins, own ids) and
  `scripts/test-installer-move.ps1` pass. First released with 0.7.0.

## Earlier change: 0.6.3 — one copy, gliding values, Program Files (2026-12-22)

- Browser hand-off (`extension/src/handoff.ts`): a late bridge (over the
  browser's 15 s limit) made Chrome and Velocity both keep the file; reproduced
  and fixed in Chrome 159 with `scripts/e2e-capture.mjs` (12 cases, test bridge name).
- Shown values glide between reports (`Velocity.Core/LiveValues.cs`).
- Rust 258, .NET 48, extension 34, clippy, fmt, check-source, ui-smoke and ui-a11y pass.
- A clean copy of the files git would publish builds (Rust, .NET, extension);
  `core/crates/vdm-core/src/bin` was wrongly ignored before.
- Installer 0.6.3 (132.1 MB): Program Files, administrator rights; replaces a per-user copy
  (`scripts/test-installer-move.ps1`, with stand-in programs). The real
  installer was not run with administrator rights on this computer.

## Earlier change: 0.6.2 — globe logo (2026-12-22)

- Logo: round green globe, golden continents and rim, download arrow, transparent
  corners (`scripts/make-icon.py`). Checked in the built programs, installer and
  extension. Installer 0.6.2 (132.1 MB) built, not run here (see 0.6.0).

## Earlier change: 0.6.1 — green logo, Node.js included (2026-12-22)

- Logo: green tile, world map, download arrow (`scripts/make-icon.py`, own
  drawing); used by Velocity, vdmcore, the installer and the extension.
- The installer ships Node.js 26.5.0 in `nodejs\` (checksum pinned in
  get-tools.ps1). An installed Deno or Node.js is still preferred.
- Rust (258), .NET (44), extension (28) and check-source pass. Release build run
  with Node.js removed from PATH and Program Files: vdmcore finds the bundled
  copy and yt-dlp accepts it. No video was downloaded in this check.
- Installer 0.6.1 built (132.0 MB; not signed, no update key), not run here:
  Velocity is installed on this computer (see 0.6.0).

## Earlier change: 0.6.0 — classic layout (2026-12-22)

- Main window, address / file info / progress / complete / properties dialogs,
  Scheduler and Options rebuilt after the arrangement of IDM 6.43 (screenshots
  from the owner). Icons are our own; name and logo stay Velocity; there is no
  Registration menu.
- Service: description, actions after one download, dial-up before a queue,
  sounds, per-server connection exceptions, temporary directory, duplicate
  handling, `vdm-nmhost --only`. Engine: received data is written at least every
  0.5 s (progress stood still for up to 1 MB per connection).
- Rust, .NET and extension tests, ui-smoke, ui-a11y (565 controls), ui-l10n and
  check-source pass. Dark theme, 150 % text and Arabic rendered and checked by eye.
- Installer 0.6.0 built (108.2 MB; not signed, no update key). The release build
  opened a list and settings written by the 0.5.0 service (isolated folder and
  pipe); bundled yt-dlp and FFmpeg run. The installer itself was not run:
  test-installer.ps1 refuses while Velocity is installed on this computer.
- Not run: e2e-browser.ps1 (it replaces the browser registration of an
  installed Velocity on this computer), benchmarks.
- Not verified: dial-up / VPN (no such connection here); menus and mouse
  gestures; the restyled video panel in a real browser.
- Not built, although IDM has it: file date from the server, downloading while
  Download File Info is open, retries per queue, automatic proxy script address.

## Earlier change: 0.5.0 — toolbar icon skins

- View → Toolbar → Skin: 4 built-in skins and downloadable `.vdmskin` skins
  (install / remove; format and checks in docs/SKINS.md). Sample skin
  "Badges" (PNG pictures) built by scripts/make-sample-skin.ps1, shipped in
  the installer and next to it in release\skins.
- SkinsTests (good package, BOM, path tricks, other file types, fake PNG,
  size limits, bad id/colour/glyph/button); ui-smoke shows the Badges
  pictures on a large-button toolbar (3 runs in a row pass after making its
  lookups wait); all suites, ui-a11y and ui-l10n pass; installer 0.5.0
  tested, including skins\Badges.vdmskin. nuget.org reachable: full audit.
- Not driven by a UI test: the Install skin / Remove this skin menu items
  (file dialog); their reading and checks are unit-tested.

## Earlier change: 0.4.0 — remaining IDM features (part 2)

- Toolbar customization (buttons, four styles incl. large), Windows "Make
  text bigger", connection-type presets, Russian and Urdu translations.
- All suites pass (Rust 251, .NET 36, extension 26); ui-smoke (customized
  toolbar), ui-a11y (361 controls), ui-l10n (911 texts); Russian and Urdu
  (RTL) rendered and checked by eye; installer 0.4.0 (108 MB) tested.
  nuget.org unreachable again: `NuGetAudit=false` for the publish.
- Still open: more languages (IDM lists ~30), NTLM/Kerberos test (needs a
  Windows domain), VPN/dial-up connecting (needs RAS), HTTP/3 (Schannel has
  no QUIC), ARM64 build (no toolchain/hardware), downloadable icon skins.

## Earlier change: 0.3.0 — remaining IDM features (part 1)

- Built and tested: batch download patterns, floating drop target, import /
  export of lists (text, IDM `.ef2`), settings backup/restore, "Web page"
  column, text size, double-click action, move/rename, categories by site,
  video panel options, history clean-up, waiting for a missing drive.
  Scheduled grabber re-runs were already built (matrix updated).
- All suites pass (Rust 251, .NET 33, extension 26); ui-smoke (drop target,
  batch pattern, Web page column with large text), ui-a11y (360 controls),
  ui-l10n (908 texts); installer 0.3.0 (108 MB) install/upgrade/uninstall.
  nuget.org unreachable again: `NuGetAudit=false` for the publish.
- Not driven by a UI test: Import/Export/Backup/Restore menus, Move or
  rename, the Sites column, the history and panel options in Options (their
  logic is unit- or service-tested).
- Still open (FEATURE_MATRIX): toolbar customization and skins (U11), more
  UI languages (U14, 7 of ~30), NTLM/Kerberos test (N7, needs a Windows
  domain), named connection-speed presets (N12), VPN/dial-up (N9), HTTP/3
  (E6, Schannel has no QUIC), ARM64 build (I7, no toolchain/hardware here),
  Windows "Make text bigger" support.

## Earlier change: 0.2.0 — video sites (YouTube and others)

- Real end-to-end in Edge: on a public YouTube video the panel appeared on
  the player, listed the qualities read by yt-dlp, and Velocity downloaded
  and merged the 240p video with audio (ffprobe: video + audio streams)
  (`e2e-browser.ps1 -Site <address>`).
- Service test with a stand-in yt-dlp: qualities, title naming, DRM format
  hidden, expired address (403) read again and finished with exact bytes,
  audio only, yt-dlp errors shown. Fuzz target for yt-dlp answers.
- Installer 0.2.0 (107.9 MB) bundles yt-dlp 2026.12.12 and FFmpeg 9.1 (LGPL);
  `test-installer.ps1` checks both run. nuget.org was unreachable again, so
  `dotnet publish` ran with `NuGetAudit=false`.
- Not verified: other video sites (only YouTube was tried), long or 4K
  videos, *Update yt-dlp* against GitHub, the installed copy finding its
  bundled tools through the UI (checked by code path and installer test only).
- Next: the remaining IDM 6.43 features (compared with IDM's official
  feature page and version history on 2026-12-13), all Planned / In progress
  in FEATURE_MATRIX.md:
  - floating drop-target window (U18, B18); batch download with `*` and
    numbered patterns (U17);
  - import/export of download lists incl. IDM `.ef2` (F8); backup and
    restore of settings (F11); history full-text search and retention (F10);
  - toolbar customization and skins (U11); font choice and Windows text-size
    support; "Parent web page" column; configurable double-click action;
  - video panel options: minimum video size, which formats to offer;
  - scheduled grabber projects (Q16); manual move/rename after download (F5);
    domain-based category rules (F2);
  - NTLM/Kerberos test (N7), named connection-speed presets (N12), VPN/dial-up
    (N9), pause-and-retry when the temporary folder is unavailable (R10);
  - more UI languages (U14: 7 of ~30); HTTP/3 (E6); ARM64 build (I7).

## Earlier change: 0.1.1 — fixes reported after installing

- Double download (browser and Velocity) of quickly finished browser
  downloads, such as Google Drive files: reproduced with
  `e2e-browser.ps1 -Fast -SlowHost` (old extension: the browser kept a copy),
  fixed (Velocity only). The normal and stream browser tests still pass.
- The download window now opens when one download is started and minimizes on
  its own: checked by `ui-smoke.ps1` (top-level window, minimized while the
  main window stays normal).
- YouTube is not supported by design (FEATURE_MATRIX V16): the in-page
  button appears only for streams the page loads in a standard form
  (HLS/DASH/direct files); the stream browser test passes.
- Installer 0.1.1 rebuilt and `test-installer.ps1` passes. nuget.org could
  not be reached that day, so `dotnet publish` ran with `NuGetAudit=false`
  (packages unchanged since the clean M7 audit); run `audit-deps.ps1` again
  when it is reachable.
- Not verified: a real Google Drive download (no account used in tests); a
  slow-host case in Chrome itself (Edge was tested).

## Previous milestone: M8 — Installer (complete)

### Verified in M8
- `scripts/build-release.ps1` builds `release/DownloadManager_Setup_x64.exe`
  (46 MB) and `SHA256SUMS.txt`: Rust binaries with the static C runtime
  (dumpbin: only Windows system DLLs), Velocity self-contained with
  ReadyToRun, extension folders, LICENSE, README, third-party license texts
  (177 crates, .NET runtime).
- `scripts/test-installer.ps1` passes on this machine: silent per-user install
  with the browser and sign-in options (files, shortcut, uninstall entry,
  Run entry, browser registration pointing at the installed host); the
  installed Velocity opens and starts the installed vdmcore; upgrade over the
  running service stops it cleanly (logged), keeps the sign-in entry and
  relaunches Velocity with `/LAUNCH`; uninstall removes everything it added;
  a reinstall without options adds no Run entry or registration; `/DELETEDATA`
  deletes the data folder. Nothing is left behind afterwards.
- `vdmcore --shutdown` end-to-end test; all suites pass (Rust 237, .NET 26,
  extension 23).

### Not verified in M8
- The interactive wizard pages (only silent installs are automated).
- A clean Windows machine or VM, Windows 10, an all-users (administrator)
  install, ARM64.
- Code signing (no certificate); updates (this build has no update key).

### Needs a manual check by the user
- Run the installer interactively on another PC; load the extension from
  `browser-extension\chromium` (Developer mode) and check the popup says
  "Connected"; uninstall from Windows Settings.

## Next
All milestones are built. Open items: native-speaker review of translations,
code-signing certificate, update server and key, Mozilla signing of the
Firefox add-on, tests on Windows 10 / clean VM / ARM64.

## Previous milestone: M7b — Translations (complete)

### Verified in M7b
- All Velocity text (583 strings) is in `ui/Velocity.App/Strings/*.resx`;
  translations for de, es, fr, pt-BR, ar, zh-Hans (machine-assisted, marked
  for review). Options → General → Language; Arabic lays windows out right
  to left. vdmcore's tray menu, notifications and virus-scan notes follow the
  same setting. The extension (59 messages) uses the browsers' `_locales`.
- Tests: LocalizationTests (.NET: every language has every key, same
  placeholders and access keys; every key used exists; none unused);
  extension i18n tests; vdmcore i18n unit tests; `ui-l10n.ps1` runs Velocity
  in a pseudo-language and finds no untranslated text in 876 texts (5 windows,
  all tabs); real Edge in German: the in-page panel shows "Video herunterladen"
  and the stream downloads (`e2e-browser.ps1 -Media -Lang de`).
- All suites pass: Rust 236, .NET 26, extension 23; UI smoke, ui-a11y
  (349 controls), ui-l10n; Edge catch and stream tests.

### Not verified in M7b
- Translation quality: no native-speaker review yet.
- Firefox with a translated UI; Windows itself set to another language
  (tested with the Language setting and `VDM_LANGUAGE`).
- Plural rules beyond one/other (e.g. Arabic dual) and longer texts in
  every dialog at every window size (the pseudo-language adds ~30 %).

### Known limitations
- Errors reported by vdmcore (shown in dialogs) are English.
- Default category folder names on disk stay English; category and queue
  names are translated on display only, and the Options category grid shows
  the stored names.

## Previous milestone: M7 — Updates, security, performance (complete)

### Verified in M7
- Updates: signed update information (`vdm-update`: Ed25519 strict
  verification of the exact payload, product, channel, expiry, rollback,
  installer address/SHA-256/size). Unit tests, fuzzing, and an end-to-end
  vdmcore test: check → download → tampered installer refused → install
  (stand-in installer started with silent switches, vdmcore exits) → after a
  restart older data and data signed with another key are refused.
  UI smoke test: Options → Updates checks a release signed with
  `vdm update-sign` and downloads it. Off by default; no address built in.
- Virus scan (off by default): end-to-end with a stand-in scanner (clean file:
  no note; flagged file: note and notification).
- Fuzzing (`tools/fuzzkit`, in `cargo test`): engine headers, names/paths,
  HLS, DASH, WebVTT, checksums, proxies; vdmcore IPC frames/requests,
  settings, grabber HTML/CSS/robots/patterns/paths; native host messages
  (and that the browser can only reach its five allowed core requests);
  update envelopes. 60,000+ inputs per engine target in debug mode across
  three seeds. Bugs found and fixed: HLS IV panic, byte-range overflows,
  unbounded DASH timelines and padding.
- Dependency scan (`scripts/audit-deps.ps1`): two RustSec advisories found and
  fixed by upgrades; NuGet and npm clean.
- Policy checks: `scripts/check-source.ps1` in `test-all.ps1`;
  `scripts/network-audit.ps1`: no outside connections in 60 s idle.
- Accessibility: `scripts/ui-a11y.ps1` passes (347 controls in 5 windows, all
  tabs); list rows had been announced as type names (fixed).
- Performance with 10,000 downloads (`scripts/bench-scale.ps1`, release;
  docs/PERFORMANCE.md §3): listing 67–95 ms (was 206 ms), duplicate check
  0.04 ms (was a full read per add), vdmcore idle 0 CPU / 13 MB, Velocity
  lists 10,000 downloads in 3.0 s and is idle afterwards.
- All suites pass: policy check, Rust fmt/clippy and 234 tests (1 opt-in
  benchmark ignored), .NET 18, extension 19; UI smoke test (now including
  Options → Updates) and `ui-a11y.ps1`; `audit-deps.ps1` clean;
  `network-audit.ps1` clean.

### Not verified in M7
- Microsoft Defender preset (Defender is not installed on the build machine).
- A real weekly check (timing unit-tested only); installing a real update and
  rollback (needs the installer, M8).
- Fuzzing is mutation-based, not coverage-guided (cargo-fuzz needs nightly).
- Windows text scaling; Progress, stream and About windows in the a11y audit;
  a session with a real screen reader.

### Needs a manual check by the user
- Options → Security with your antivirus; Options → Updates wording.

## Previous milestone: M6 — Site grabber (complete)

### Verified in M6
- Crawler (unit tests with a fake network): breadth-first exploration with a
  depth limit, page/file limits, same-site / same-host / domain-list scope,
  files from other sites optional, include/exclude wildcards and `re:`
  regular expressions, file types, size limits (one header request per file),
  address normalization and de-duplication, stop on request.
- robots.txt (RFC 9309 groups, `*`/`$`, longest match, Allow wins ties,
  Crawl-delay up to 30 s, unreachable = nothing allowed); obeyed by default.
- Link extraction and rewriting with `lol_html`: a/area/frames, img/srcset,
  media, scripts, stylesheets, `<base>`, meta refresh, inline and `<style>`
  CSS `url()`/`@import`; stylesheets are read for whole-site copies.
- Safe local paths (`<host>[_port]/<path>`, sanitized, `safe_join`).
- vdmcore end to end (real vdmcore.exe + test server):
  preview → choose files → download with the folder structure kept; robots.txt
  obeyed (the forbidden folder is never requested); files are not fetched while
  exploring; second run marks downloaded files unchanged; a file changed on the
  server is detected and replaced in place; projects persist; delete works;
  whole-site copy with saved pages, stylesheet images and rewritten links.
- Database schema 2 (grabber table) upgrades version 1 databases (tested).
- Velocity: Site grabber window (Tasks menu, toolbar, Ctrl+G); the UI smoke
  test explores a site, checks the results grid and downloads the files.
- All suites pass: Rust (fmt, clippy, tests), .NET 17, extension 19, UI smoke.

### Not verified in M6
- Scheduled re-runs: the schedule decision is unit-tested; a real re-run after
  N hours was not run.
- Project export/import (`.vdmgrab.json`) in the window: no automated test.
- Real websites (only the local test server).

### Needs a manual check by the user
- The Site grabber window on a site you are allowed to copy; export/import.

## Previous milestone: M5 — Video and audio (complete)

### Verified in M5
- HLS and DASH parsing, quality/audio/subtitle selection, DRM and live
  streams refused (unit tests; DRM/live also end to end through vdmcore).
- Segmented stream downloads: byte-exact assembly, AES-128 decryption (key
  fetched once), fMP4 init segments, retry of a failing segment, pause and
  resume after a restart without re-downloading finished segments.
- vdmcore `media_probe` / media `add` (named after the page title), host
  `media_info` / `add_media`, Velocity stream dialog and Options → Media.
- Extension: stream detection and the in-page "Download video" panel, verified
  in real Edge 158 with `scripts/e2e-browser.ps1 -Media` (trusted clicks via
  the DevTools protocol); the normal catch path still passes.
- UI smoke test: an .m3u8 address in Add URL opens the stream dialog and the
  stream completes with the right size.
- All suites pass: Rust (fmt, clippy, tests), .NET 16, extension 19.

### FFmpeg checks (verified with FFmpeg 9.1 LGPL, BtbN build via winget)
- `ffmpeg_merges_separate_audio_and_video_and_converts` builds real HLS
  (separate audio/video/subtitle renditions) and DASH streams with FFmpeg and
  checks: merge to MP4 and MKV with embedded subtitles (all cues, original
  times), WebM (converted to VP9/Opus), MP3, M4A, DASH to MP4 and MKV, A/V sync
  note absent, durations correct, no leftover files. It reports SKIPPED when
  FFmpeg is missing; run it with `VDM_TEST_FFMPEG=<path to ffmpeg.exe>` or
  ffmpeg.exe on PATH.
- Fixed while verifying: subtitle segments each carried a `WEBVTT` header that
  ended up in the cue text; WebM output used stream copy even for H.264/AAC
  sources, which WebM cannot hold.
- Not tested: Firefox, sites with signed/expiring segment URLs, subtitle
  X-TIMESTAMP-MAP offsets (ignored).

### Needs a manual check by the user
- The panel and popup on real video sites you are allowed to download from;
  Options → Media (FFmpeg path detection).

## Previous milestone: M4b — Queues and scheduler (complete)

### Verified in M4b
- Named queues with per-queue limits, ordering, moving, start/stop, state kept
  across restarts; scheduler; download quota; after-queue actions (disruptive
  ones tested through the VDM_TEST_ACTIONS_LOG test mode, not by really
  shutting down); periodic synchronization replacing changed files; clipboard
  monitoring (opt-in); keep-awake while downloading.
- UI: Queues and scheduler window, queue tree, Start/Stop queue, Move to queue,
  Ctrl+Up/Down, drag to reorder or onto a queue, quota/clipboard/sleep options.
- Tests: all suites pass (Rust incl. an end-to-end queue/scheduler/quota/sync
  service test; .NET 16; extension 15); UI smoke test passes.

### Verified in M4a
- Speed limits (global, per download, live), per-host connection limit,
  network-change wake-up, FTP/FTPS, proxies (manual HTTP/SOCKS, Windows system
  proxy incl. PAC), Credential Manager for site/proxy/per-download passwords.

### Needs a manual check by the user (in addition to earlier milestones)
- Drag and drop of rows, Move to queue menu, Ctrl+Up/Down, the Queues window
  editing, keep-awake, clipboard offer, a real scheduled shutdown/sleep.

## Previous milestone: M3 — Browser integration (complete, with manual checks pending)

### Verified in M3
- `vdm-nmhost.exe`: native messaging host, caller check, registration for
  Chrome/Edge/Chromium/Brave/Firefox (Opera/Vivaldi via Chrome's key); clean
  unregistration (removes parent keys it leaves empty).
- Extension (Chromium + Firefox builds): download catching with safe hand-off,
  context menus, link picker, popup, Alt+click bypass, Alt+Shift+V, opt-in cookies.
- vdmcore: browser hand-off with confirmation, duplicate detection.
- Velocity: confirm dialog for browser downloads, duplicate prompt, Options → Browser.
- **Real browser**: `scripts/e2e-browser.ps1` passes in Edge 158, both the
  direct path (file completed by Velocity, no copy in the browser) and the
  confirmation path. The host registration is removed afterwards.
- `scripts/ui-smoke.ps1`: a hand-off through vdm-nmhost is confirmed in the real
  dialog and completes (plus the M2 checks).
- Automated tests (all passing via `scripts/test-all.ps1`): Rust 114
  (engine 54, core 17, nmhost 6, store 9, CLI 2, proto 7, testserver 19),
  .NET 16, extension 15.

### Needs a manual check by the user
- From M2: menus, right-click menu, progress window, tray menu and notification,
  dark theme, keyboard shortcuts, dropping links on the window.
- From M3: the extension in Chrome (loaded via chrome://extensions → Load
  unpacked), its right-click menus, the "Download all links" picker, the popup.
- Firefox (not installed here; the add-on also needs signing by Mozilla with
  the owner's account).

### Known gaps carried forward
- Selected-row progress bar is hard to see.
- The site include list exists in core/extension but not yet in Options.
- Per-host connection limit, sleep prevention, clipboard monitoring: M4.
- Passwords from the Add dialog are kept in memory only (Credential Manager in M4).
- HTTP/2, NTLM/Digest, IPv6 forcing, stall timeout, low disk space, TLS failure:
  implemented, not yet covered by automated tests.
