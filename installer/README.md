# Installing Velocity Download Manager

To build it yourself instead, see `source/README.md` in the source code.
On GitHub the files below are on the **Releases** page.

| File | What it is |
|---|---|
| `DownloadManager_Setup_x64.exe` | Installer for Windows 10 (1809 or later) and Windows 11, 64-bit (x64) |
| `SHA256SUMS.txt` | SHA-256 of the installer, to check the download |

## Installing

1. Check the file (optional): in PowerShell,
   `Get-FileHash DownloadManager_Setup_x64.exe` must show the value in `SHA256SUMS.txt`.
2. Run `DownloadManager_Setup_x64.exe`. The installer is not code-signed, so
   Windows SmartScreen may say "Windows protected your PC": click
   **More info → Run anyway** if you trust where the file came from.
3. Allow the administrator prompt. Velocity installs to
   `C:\Program Files\Velocity Download Manager` (you can choose another folder).
4. Options in the wizard:
   - *Connect Velocity to Chrome, Edge, Firefox and other browsers* (on):
     registers the browser bridge for your Windows account.
   - *Start Velocity in the background when I sign in* (off): same as
     Options → General → *Launch Velocity Download Manager on startup*.
   - *Desktop icon* (off).

Everything needed is included: the .NET runtime, libcurl, SQLite, FFmpeg
(LGPL build, merges and converts video and audio), yt-dlp (reads video
pages such as YouTube) and Node.js (lets yt-dlp list all YouTube qualities). Their licenses are installed next to them.

## Downloading videos

Open a page with a video (YouTube and many other sites): a **Download
this video** button appears at the top right of the player. Click it, choose a
quality (or *Audio only*), and Velocity downloads and merges it. You can also
paste a video page's address into *Add URL* or *Add video*.

- If a player shows no picture, choose a quality that is not marked **AV1**,
  **VP9** or **HEVC** (on Facebook: **HD** or **SD**): those play everywhere.

- Sites change often. When a site's videos stop working, use
  Options → General → *Theme, language, … other Velocity options* → **Edit…** →
  Media → **Update yt-dlp** (this contacts GitHub).
- DRM-protected services (Netflix, Disney+, Spotify and similar) cannot be
  downloaded. Download only videos you are allowed to download.

## The browser extension

The installer registers the bridge, but browsers only accept extensions their
user adds:

- **Chrome, Edge, Brave, Opera, Vivaldi**: open the browser's extensions page
  (`chrome://extensions`, `edge://extensions`, …), turn on **Developer mode**,
  click **Load unpacked** and choose
  `browser-extension\chromium` in Velocity's install folder. The browser may
  remind you at start-up that a developer-mode extension is installed.
- **Firefox**: release versions of Firefox only install add-ons signed by
  Mozilla. The `browser-extension\firefox` folder is ready to be submitted for
  signing; until then it can only be loaded temporarily
  (`about:debugging` → This Firefox → Load Temporary Add-on).

Velocity → Options → General lists the browsers whose bridge is registered.

## Command line

```
Velocity.exe /d <address> [/p <folder>] [/f <file name>] [/n] [/a] [/h] [/q]
Velocity.exe /s
```

`/n` no questions, `/a` add to the main queue without starting, `/s` start the
main queue, `/h` hang up the modem when done, `/q` exit when done. Other programs
can also open `vdm:<address>`; Velocity then always asks before downloading.

## Toolbar skins

View → Toolbar → Skin changes the toolbar icons. To try a downloadable skin,
choose **Install skin…** and pick `skins\Badges.vdmskin` in Velocity's
program folder (or the copy next to the installer). How to make your own:
`source/docs/SKINS.md` in the source code.

## Upgrading and uninstalling

- Upgrading from 0.5.0 or older changes Velocity to the classic layout and
  resets the toolbar buttons and list columns once.
- Upgrading from 0.6.2 or older moves Velocity from your user folder to
  `C:\Program Files`: the old copy is removed, settings and downloads are kept.
  Load the browser extension again from the new folder (see above).
- Running a newer installer upgrades in place; settings and the download list
  (`%LOCALAPPDATA%\Velocity`) are kept. Velocity does not have
  to be closed or uninstalled first: the installer closes it, and running
  downloads resume afterwards.
- Uninstall from Windows Settings → Apps, from Control Panel → Programs and
  Features, or (0.7.0 and newer) with "Uninstall Velocity Download Manager"
  in the Start menu. You are asked whether to delete your
  settings and download list too; downloaded files are never deleted.
- Silent use: `/VERYSILENT /TASKS="browser"` (add `/CURRENTUSER` to install
  without administrator rights to `%LOCALAPPDATA%\Programs`); the uninstaller
  accepts `/VERYSILENT` and `/DELETEDATA`.

## Updates

Help → **Check for updates** looks at the latest release on GitHub. **Update now**
downloads it, checks its signature, asks once and installs it; Windows asks for
permission, and Velocity opens again afterwards. Your settings and downloads stay.
Turn on the weekly check there if you want to be told by itself; it is off at first.

Version 0.7.3 and older cannot update themselves: install 0.7.4 once by hand.
