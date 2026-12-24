// Content script: reports clicks on links with the "leave to the browser" key
// (Alt) or the "always download with Velocity" key held, and shows the media download panel in
// the top frame when the background script saw the page load a stream, or
// when the page shows a video player (its video is then read by yt-dlp in
// Velocity). This script reads nothing from the page except whether and where
// it shows videos (to place the panel); the address sent is the tab's own. On
// YouTube and Facebook, opening the menu also reads the player's qualities
// (pagemedia.ts).

import { resetPanel, showPanel } from "./panel.ts";
import { watchSelection } from "./selection.ts";

// The keys chosen in Velocity's options; the background script keeps them in
// the extension's storage.
let keys = { bypass: "alt", force: "" };
const readKeys = (v: unknown) => {
  const k = v as Partial<typeof keys> | undefined;
  if (k) keys = { bypass: String(k.bypass ?? "alt"), force: String(k.force ?? "") };
};
// Off until Velocity's settings are known and allow it.
let selectionButton = false;
let enabled = true;
chrome.storage.local
  .get(["keys", "selectionButton", "enabled"])
  .then((r) => {
    readKeys(r.keys);
    selectionButton = r.selectionButton === true;
    enabled = r.enabled !== false;
  })
  .catch(() => {});
watchSelection(() => selectionButton && enabled);
chrome.storage.onChanged.addListener((changes, area) => {
  if (area !== "local") return;
  if (changes.keys) readKeys(changes.keys.newValue);
  if (changes.selectionButton) selectionButton = changes.selectionButton.newValue === true;
  if (changes.enabled) enabled = changes.enabled.newValue !== false;
});

const held = (e: MouseEvent, key: string) => (key === "alt" && e.altKey) || (key === "ctrl" && e.ctrlKey) || (key === "shift" && e.shiftKey);

document.addEventListener(
  "click",
  (e) => {
    const bypass = held(e, keys.bypass);
    const force = !bypass && held(e, keys.force);
    if (!e.isTrusted || (!bypass && !force)) return;
    const a = (e.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
    if (!a?.href) return;
    if (force) {
      if (!/^(https?|ftp):/i.test(a.href)) return;
      e.preventDefault();
      e.stopImmediatePropagation();
    }
    chrome.runtime.sendMessage({ type: force ? "force" : "bypass", url: a.href }).catch(() => {});
  },
  true,
);

if (window.top === window) {
  chrome.runtime.onMessage.addListener((msg: { type?: string; kind?: string }, sender) => {
    // Only the extension's own background script sends to content scripts.
    if (sender.id !== chrome.runtime.id) return;
    if (msg?.type === "media-reset") {
      // Another video in a single-page site (YouTube): start fresh.
      resetPanel();
      reported = "";
      return;
    }
    if (msg?.type !== "media-detected") return;
    const show = () => showPanel(msg.kind ?? "hls");
    if (document.body) show();
    else document.addEventListener("DOMContentLoaded", show, { once: true });
  });

  // A video player of real size (not an icon or a preview) on this page:
  // report it once per address.
  let reported = "";
  const hasPlayer = () =>
    Array.from(document.querySelectorAll("video")).some((v) => {
      const r = v.getBoundingClientRect();
      return r.width >= 200 && r.height >= 120 && (v.currentSrc !== "" || v.readyState > 0);
    });
  const check = () => {
    if (reported === location.href || !/^https?:/.test(location.href) || !hasPlayer()) return;
    reported = location.href;
    chrome.runtime.sendMessage({ type: "page-video" }).catch(() => {});
  };
  document.addEventListener("play", check, true);
  document.addEventListener("loadedmetadata", check, true);
  setInterval(check, 2000);
}
