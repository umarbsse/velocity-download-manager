// Generates the browser-specific manifest.json from one definition.

export type Target = "chromium" | "firefox";

/** Gecko ID for the Firefox build; also listed in the native host manifest. */
export const FIREFOX_ID = "velocity-dm@velocity-dm.invalid";
export const NATIVE_HOST_NAME = "com.velocity_dm.nmhost";
/** Chromium ID that follows from CHROMIUM_PUBLIC_KEY (also known to vdm-nmhost). */
export const CHROMIUM_DEV_ID = "ffoaehjafnlkjecfaigcfajdmkmhhbgf";
/**
 * Public key that fixes the extension ID for unpacked/development installs.
 * Stores assign their own IDs; those are added with `vdm-nmhost --register --extra-chromium-id`.
 */
export const CHROMIUM_PUBLIC_KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAvyeLfGf6God9zYG3dkWVbIXCPyYrkMV8XnfLleiK2klCbiWaR37k6Jp+yRzxd9HFdbpgwKi6+gH8zihTcGStFmiLu6omw75mgCuITg0vDJutJvvHgpy2pNmIiLSfZ/MZMjOdPdufWYk5ZCkb6dunB4+5/y9Dw+B5SXsWvj+Y0vG5rP6ulZyhAXw2Upt/yBUUmqwYNSG2pi19aEI8MMqp8hbkuleatVoZQzqc3xY8XXTlwo0+3unJoQRA/asks7HUwt7GmvqgWMmAizt4dVrXDCRdS1jIck4luLzcYRLj4xrUg5ifBMgGctdvpVGH/RqUsZyyZaizXgRm8vZG3ONcGQIDAQAB";

/** `store`: the package for the browser stores (they set the ID; Firefox asks what data leaves the browser). */
export function buildManifest(target: Target, version: string, store = false): Record<string, unknown> {
  if (!/^\d+(\.\d+){0,3}$/.test(version)) {
    throw new Error(`invalid extension version: ${version}`);
  }
  const icons = { "16": "icons/icon-16.png", "32": "icons/icon-32.png", "48": "icons/icon-48.png", "128": "icons/icon-128.png" };
  const base: Record<string, unknown> = {
    manifest_version: 3,
    // Text comes from _locales/<lang>/messages.json (built from src/i18n.ts and locales/).
    name: "__MSG_extName__",
    short_name: "__MSG_extShortName__",
    description: "__MSG_extDescription__",
    default_locale: "en",
    version,
    icons,
    // webRequest only observes response headers to notice streams a page plays (never blocks or changes requests).
    permissions: ["downloads", "contextMenus", "nativeMessaging", "storage", "cookies", "scripting", "activeTab", "webRequest"],
    host_permissions: ["<all_urls>"],
    action: { default_title: "__MSG_appName__", default_popup: "popup.html", default_icon: icons },
    content_scripts: [{ matches: ["<all_urls>"], js: ["content.js"], run_at: "document_start", all_frames: true }],
    commands: {
      "toggle-interception": {
        suggested_key: { default: "Alt+Shift+V" },
        description: "__MSG_cmdToggle__",
      },
    },
  };
  if (target === "chromium") {
    return {
      ...base,
      // "proxy" is only read: the proxy a VPN extension set, if the user allows it in Velocity.
      permissions: [...(base.permissions as string[]), "proxy"],
      ...(store ? {} : { key: CHROMIUM_PUBLIC_KEY }),
      minimum_chrome_version: "116",
      background: { service_worker: "background.js", type: "module" },
    };
  }
  return {
    ...base,
    background: { scripts: ["background.js"], type: "module" },
    browser_specific_settings: {
      gecko: {
        id: FIREFOX_ID,
        strict_min_version: "128.0",
        // Addresses, page titles and (if allowed) cookies go to the Velocity program on this computer, nowhere else.
        ...(store ? { data_collection_permissions: { required: ["browsingActivity", "websiteContent", "authenticationInfo"] } } : {}),
      },
    },
  };
}
