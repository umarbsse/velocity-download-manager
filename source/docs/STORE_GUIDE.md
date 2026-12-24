# Putting the browser extension in the stores

Once the extension is in a store, users install it with one click and it stays
installed without Developer mode. Each store needs an account of the publisher;
nobody else can do this step.

## Make the packages

```powershell
cd extension
npm ci
npm run build
npm run pack
```

This writes `dist/velocity-chromium-store-<version>.zip` (Chrome Web Store and
Edge Add-ons) and `dist/velocity-firefox-store-<version>.zip` (addons.mozilla.org).
They differ from the folders for "Load unpacked": the Chromium one has no `key`,
because the stores give the extension an ID themselves.

## Upload

| Store | Package | Account |
|---|---|---|
| Chrome Web Store (also for Brave, Opera, Vivaldi) | chromium | Google account, registered as a developer (one-time fee) |
| Microsoft Edge Add-ons | chromium | Microsoft Partner Center |
| Firefox Add-ons | firefox | Mozilla account; the listing can be public or "unlisted" (signed file only) |

What the reviewers ask about:

- **Purpose**: hands downloads and media found on a page to the Velocity program
  on the same computer.
- **Permissions**: `downloads` and `cookies` to hand a download over with the
  sign-in it needs, `nativeMessaging` to reach Velocity, access to all sites
  because a download can start anywhere, `proxy` to read (never change) the
  proxy in use when the user turns that option on.
- **Data**: addresses, and cookies if the user allows it, go only to the program
  on the same computer. Nothing is sent to a server.
- **Firefox**: the scripts are bundled and minified, so upload the source too:
  the `extension` folder without `node_modules` and `dist`, with the four
  commands above as build instructions.

## Allow the store's ID

Chrome and Edge each assign an ID. Velocity's bridge accepts only IDs it knows:

```powershell
vdm-nmhost.exe --register --extra-chromium-id <ID>
```

For a release, add this to the `--register` line of `installer/velocity.iss`
(once per ID). Firefox needs nothing: its ID is fixed in the manifest.
