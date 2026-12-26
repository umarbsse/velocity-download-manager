// User-interface text of the extension. English lives here (the source the
// other languages are checked against); translations are in locales/*.json and
// are turned into the browser's _locales/<lang>/messages.json by build.mjs.
// chrome.i18n picks the browser's language and falls back to English.
// Placeholders are $1, $2, … in every language.

export const EN = {
  extName: "Velocity Download Manager Integration",
  extShortName: "Velocity DM",
  extDescription: "Sends downloads and links from the browser to Velocity Download Manager.",
  cmdToggle: "Turn download catching on or off",
  appName: "Velocity Download Manager",
  menuLink: "Download with Velocity",
  menuMedia: "Download this file with Velocity",
  menuSelection: "Download selected links with Velocity",
  menuAll: "Download all links with Velocity…",
  errNotAccepted: "Velocity did not accept the download",
  errMediaGone: "This media is no longer available; reload the page.",
  errNotInstalled: "Velocity is not installed or its browser bridge is not registered. $1",
  errNoReply: "no reply from Velocity",
  errNoAnswer: "Velocity did not answer",
  errNoResponse: "Velocity did not respond.",
  entryDownload: "Download",
  mediaDrm: "This stream is DRM-protected and cannot be downloaded.",
  mediaLive: "Live streams cannot be downloaded.",
  mediaVideo: "Video",
  mediaAudioOnly: "Audio only",
  mediaNoFfmpeg: "FFmpeg was not found: merging and converting may fail. Set it in Velocity → Options → Media.",
  sending: "Sending to Velocity…",
  added: "Added to Velocity.",
  readingQualities: "Reading available qualities…",
  moreQualities: "More qualities…",
  panelMainTitle: "Download with Velocity Download Manager",
  panelHide: "Hide on this page",
  panelDownloadVideo: "Download this video",
  panelAll: "Download all",
  panelHelpTitle: "Help",
  panelHelp: "Click “Download this video” and choose a quality; Velocity then downloads the file. ✕ hides this bar on this page. To turn it off everywhere: Velocity → Options → General → Download panels.",
  rowQuality: "$1 file, quality $2",
  mediaPageVideo: "Video on this page (all qualities)",
  mediaOtherStreams: "Other media found on this page:",
  pickerTitle: "Download links with Velocity",
  pickerHeadingSelection: "Download selected links with Velocity",
  pickerSelectUrl: "Select $1",
  pickerDownloadOne: "Download 1 file",
  pickerDownloadMany: "Download $1 files",
  pickerPartly: "$1 sent; $2 not accepted ($3).",
  pickerSent: "$1 sent to Velocity.",
  pickerNoLinks: "No links found on this page.",
  pickerFilterPlaceholder: "Filter by address or text",
  pickerFilterLabel: "Filter links",
  pickerSelectShown: "Select shown",
  pickerSelectNone: "Select none",
  pickerChipsLabel: "Filter by file type",
  colAddress: "Address",
  colText: "Text",
  colType: "Type",
  colSize: "Size",
  pickerCheckSizes: "Check sizes",
  pickerTotal: "Known total: $1",
  selectionButton: "Download $1 links",
  popupChecking: "Checking connection…",
  popupCatchingOff: "Connected. Catching is turned off in Velocity's Options.",
  popupConnected: "Connected to Velocity $1.",
  popupCannotReach: "Cannot reach Velocity. Make sure the desktop app is installed. Downloads continue in the browser until then.",
  popupNoResponse: "no response",
  popupCatchLabel: "Catch downloads in this browser",
  popupMediaHeading: "Video and audio on this page",
  popupAllLinks: "Download all links on this page…",
  popupOpen: "Open Velocity",
  popupHint: "Hold Alt while clicking a link to download it with the browser instead. Shortcut to turn catching on or off: Alt+Shift+V.",
  popupStream: "$1 stream",
  popupStreamNamed: "$1 stream ($2)",
  popupDownload: "Download…",
  popupReadingQualities: "Reading qualities…",
} as const;

export type MessageKey = keyof typeof EN;

/** Replace $1, $2, … with `subs`. */
export function fill(text: string, subs: readonly string[]): string {
  return text.replace(/\$(\d)/g, (m, d: string) => subs[Number(d) - 1] ?? m);
}

/** The text for `key` in the browser's language (English outside a browser). */
export function t(key: MessageKey, ...subs: (string | number)[]): string {
  const s = subs.map(String);
  const api = (globalThis as { chrome?: typeof chrome }).chrome?.i18n;
  const m = api?.getMessage ? api.getMessage(key, s) : "";
  return m || fill(EN[key], s);
}

/**
 * Fill a page's static text: data-i18n (text), data-i18n-placeholder,
 * data-i18n-aria-label and data-i18n-title name a message key. Also sets the
 * page language and writing direction.
 */
export function localizePage(doc: Document): void {
  const api = (globalThis as { chrome?: typeof chrome }).chrome?.i18n;
  const lang = api?.getUILanguage?.() ?? "en";
  doc.documentElement.lang = lang;
  doc.documentElement.dir = /^(ar|fa|he|ur)\b/i.test(lang) ? "rtl" : "ltr";
  for (const [attr, apply] of [
    ["data-i18n", (e: HTMLElement, v: string) => (e.textContent = v)],
    ["data-i18n-placeholder", (e: HTMLElement, v: string) => e.setAttribute("placeholder", v)],
    ["data-i18n-aria-label", (e: HTMLElement, v: string) => e.setAttribute("aria-label", v)],
    ["data-i18n-title", (e: HTMLElement, v: string) => (e.title = v)],
  ] as const) {
    doc.querySelectorAll<HTMLElement>(`[${attr}]`).forEach((e) => {
      const key = e.getAttribute(attr) as MessageKey;
      if (key in EN) apply(e, t(key));
    });
  }
  const title = doc.querySelector("title[data-i18n]");
  if (title) doc.title = title.textContent ?? doc.title;
}
