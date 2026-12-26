# Browser integration

## How it works

```
Browser extension ──native messaging (stdin/stdout)──► vdm-nmhost.exe ──named pipe──► vdmcore.exe
```

1. The extension sees a new download (`onDeterminingFilename` on Chromium,
   `onCreated` on Firefox), applies the rules from Velocity's Options (file
   types, excluded sites and addresses, minimum size, on/off switch, the keys
   that prevent or force catching), and
   pauses the browser's copy. Chromium is also kept waiting for the file name
   until the decision, so a small file cannot finish in the browser first.
2. It sends `{type: "add", downloads: [...]}` to `vdm-nmhost.exe`. The browser
   only starts the host for extension IDs listed in the registered manifest;
   the host checks the caller ID again.
3. The host forwards the download to `vdmcore` (starting it if needed).
   With "Ask before starting" on, the download is parked and Velocity's window
   opens with a pre-filled dialog. Otherwise it starts immediately.
4. Only when Velocity accepted the download does the extension cancel the
   browser's copy. On any failure the browser simply continues.

Streams and videos take a similar path: the in-page "Download video" panel asks
the host for the qualities (`media_info`) and sends the choice (`add_media`).

Private (incognito) windows are never caught. Cookies are only sent when
"Send the browser's cookies" is enabled in Options. They are sent only for
the download's own site, and libcurl drops them if a redirect leads to
another host.

## Extension IDs

| Build | ID |
|---|---|
| Chromium, unpacked (development) | `ffoaehjafnlkjecfaigcfajdmkmhhbgf` (fixed by the `key` in the manifest) |
| Firefox | `velocity-dm@velocity-dm.invalid` |

Store listings assign their own Chromium IDs. Allow them with:

```powershell
vdm-nmhost.exe --register --extra-chromium-id <store-id>
```

## Registration (per user, no admin rights)

```powershell
vdm-nmhost.exe --register     # manifests in %LOCALAPPDATA%\Velocity\nmhost, HKCU keys
vdm-nmhost.exe --status       # which browsers are registered
vdm-nmhost.exe --unregister   # removes our keys and any parent keys left empty
```

Registry locations under `HKCU\Software`: `Google\Chrome`, `Microsoft\Edge`,
`Chromium`, `BraveSoftware\Brave-Browser`, `Mozilla` (each
`…\NativeMessagingHosts\com.velocity_dm.nmhost`). Opera and Vivaldi use
Chrome's key. Velocity's Options → General lists the browsers; each can be
turned on or off (`--only <browser>` limits a call to one). The same tab sets
the keys, the items of the browser's context menu and the video panel.

## Installing the extension (until store listings exist)

- **Chrome, Edge, Brave, Opera, Vivaldi**: open the extensions page, turn on
  Developer mode, choose "Load unpacked" and select `extension\dist\chromium`
  (in an installed copy: `browser-extension\chromium`).
- **Firefox**: Firefox only installs signed add-ons. Signing requires
  submitting the `dist\firefox` build to addons.mozilla.org with the owner's
  Mozilla account (an unlisted signature is enough).

## What is read from pages

The panel only looks whether, where and how long a page or a frame in it shows
a video. When the user
opens its menu on YouTube or Facebook, `pagemedia.ts` also reads the title and
the qualities from the site's player in that tab. This goes to Velocity on this
computer only, without cookies for the addresses taken from Facebook's page.
On Vimeo it reads the settings of the site's player, which name the stream.

A chosen quality is handed over with `add_media` and, like a file, opens the
"Download File Info" window (unless that is turned off); with `direct`
("Download all") it starts at once.

Which video the menu offers, in this order: the site's own player (YouTube,
Facebook), Vimeo's stream, a stream the page loaded that is as long as the video
on screen, the file the player shows, the page read by yt-dlp, other streams.
Streams are requested with the `Referer` and `Origin` a browser sends by
default; Firefox tells the real ones. `extraHeaders` would tell them in Chromium
too, but then Chrome does not wake the sleeping worker.

## Tests

- `extension`: `npm test` (rules, link handling, cookie header, manifest/ID).
- `vdm-nmhost`: unit tests (framing, caller check, input sanitizing) and
  end-to-end tests of the real host binary against an isolated vdmcore.
- `scripts/e2e-browser.ps1`: real Edge with the unpacked extension downloads a
  file; checks that Velocity completed it and the browser kept no copy
  (`-Confirm`: confirmation path; `-Fast -SlowHost`: small file, slow host;
  `-Media`: stream panel; `-Lang de`: translated browser; `-Site <address>`: a
  real video page). Registers the host for the test and unregisters it afterwards:
  do not run it on a computer where an installed Velocity is registered, or
  register that copy again afterwards.
- `scripts/e2e-capture.mjs --sites <address> …`: real video pages (`embed:<address>`: in a frame) in
  Chrome with its own bridge name; checks the finished files with ffprobe.
- `scripts/ui-smoke.ps1`: hands a download to the host as the extension would
  and confirms it in Velocity's real dialog.
