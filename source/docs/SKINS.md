# Toolbar skins

Velocity's toolbar look can be changed with skins: **View → Toolbar → Skin**.
Five skins are built in (Classic, the default; Standard, Colorful, Ocean, Sunset). More can be
downloaded and installed from a `.vdmskin` file with **Install skin…**; an
installed skin can be removed again from the same menu. The installer puts a
sample skin, `skins\Badges.vdmskin`, in Velocity's program folder.

Installed skins live in `%LOCALAPPDATA%\Velocity\skins\<id>\`.

## Making a skin

A `.vdmskin` file is a ZIP archive with, at its top level:

- `skin.json` (UTF-8), and
- the PNG pictures it names (plain names: letters, digits, `-`, `_`, ending in `.png`).

Nothing else is allowed: no folders, no other file types. Limits: 64 files,
1 MB per file, 8 MB in total. Pictures are shown at 16×16 (24×24 for large
buttons); 48×48 PNGs with transparency look sharp at every size.

```json
{
  "id": "my-skin",
  "name": "My skin",
  "author": "Your name",
  "version": "1.0",
  "buttons": {
    "AddUrl":  { "image": "add.png" },
    "Delete":  { "glyph": "E74D", "color": "#C62828" },
    "Options": { "color": "#455A64" }
  }
}
```

- `id`: 1–40 characters, lower-case letters, digits, `-` and `_`. It must not
  be the id of a built-in skin (`classic`, `standard`, `colorful`, `ocean`, `sunset`).
  Installing a skin with the same id as an installed one replaces it.
- `buttons`: any of `AddUrl`, `Resume`, `Pause`, `ResumeAll`, `PauseAll`,
  `StartQueue`, `StopQueue`, `ManageQueues`, `Grabber`, `Delete`,
  `DeleteCompleted`, `Options`, `TellFriend`.
  Buttons not listed keep the standard icon. For each button, one or more of:
  - `image`: a PNG picture in the skin;
  - `glyph`: a Segoe Fluent Icons code point, 4 hex digits;
  - `color`: the icon colour as `#RRGGBB`.

`scripts\make-sample-skin.ps1` builds the sample skin and is a starting
point for your own. Velocity checks every skin before installing it and
refuses files that break these rules.
