// Floating "Download video" panel shown on pages that play a stream or media
// file. Lives in a closed shadow root so the page can neither style nor read it,
// and acts only on trusted (real user) clicks.
import { t } from "./i18n.ts";

import { fileType, formatBytes, itemName, playingFile, richest, rowDetail, videoTitle, type DetectedMedia, type MenuEntry, type MediaSelection } from "./media.ts";

interface Reply<T> {
  ok: boolean;
  result?: T;
  error?: string;
}

// Read now: after an update of the extension its texts can no longer be read in open pages.
const RELOAD_PAGE = t("errReloadPage");

/** The background script does not know the question: it is older than this panel. */
class NoAnswer extends Error {}

async function send<T>(msg: unknown): Promise<T> {
  if (!chrome.runtime?.id) throw new Error(RELOAD_PAGE);
  const r = (await chrome.runtime.sendMessage(msg)) as Reply<T>;
  if (r === undefined || r === null) throw new NoAnswer(t("errNoAnswer"));
  if (!r.ok) throw new Error(r.error ?? t("errNoAnswer"));
  return r.result as T;
}

// A slim blue-grey bar over the player, and a white numbered menu below it.
const CSS = `
:host { all: initial; }
.box { position: fixed; z-index: 2147483647; font: 12px/1.35 "Segoe UI", Tahoma, system-ui, sans-serif; color: #111; width: max-content; max-width: min(440px, 96vw); }
button { all: unset; cursor: pointer; box-sizing: border-box; }
button:focus-visible { outline: 2px solid #1d4ed8; outline-offset: -1px; }
.bar { display: flex; align-items: center; height: 24px; box-sizing: border-box; padding: 0 3px; gap: 3px; border: 1px solid #7f95b5; border-radius: 3px;
  background: linear-gradient(#f4f8fd, #cbd9ec 48%, #b3c6e0 52%, #d5e2f2); box-shadow: 0 1px 4px rgba(0,0,0,.35); width: max-content; min-width: 222px; }
.main { flex: 1; display: flex; align-items: center; gap: 6px; height: 100%; font-weight: 700; color: #c23a00; padding: 0 6px 0 2px; white-space: nowrap; }
.play { width: 16px; height: 16px; flex: none; }
.small { width: 17px; height: 17px; text-align: center; font: 700 11px/15px Tahoma, sans-serif; color: #fff; border: 1px solid #2c5aa0; border-radius: 3px;
  background: linear-gradient(#8fb6ea, #3f76c6 50%, #2c62b4); }
.small:hover { background: linear-gradient(#a9c8f0, #5489d4 50%, #3f76c6); }
.list { margin-top: 2px; padding: 4px 0; background: #fff; border: 1px solid #b8b8b8; border-radius: 6px; box-shadow: 2px 3px 9px rgba(0,0,0,.3); max-height: 320px; overflow: auto; }
.item { display: flex; gap: 10px; width: 100%; padding: 4px 14px 4px 10px; }
.item:hover, .item:focus-visible { background: #dbe9fb; }
.name { flex: 1; min-width: 60px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.detail { white-space: nowrap; }
.sep { height: 1px; margin: 3px 8px; background: #dcdcdc; }
.msg { padding: 4px 12px; max-width: 380px; }
.err { color: #c42b1c; }
@media (forced-colors: active) { .bar, .small, .list { background: Canvas; color: CanvasText; } .main { color: LinkText; } }
`;

let host: HTMLElement | null = null;
let root: ShadowRoot | null = null;
let dismissed = false;
let placeTimer: number | undefined;

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/** Largest visible video (or embedded player frame) to place the panel next to. */
function anchorRect(): DOMRect | null {
  let best: DOMRect | null = null;
  const consider = (r: DOMRect) => {
    if (r.width < 200 || r.height < 120 || r.bottom < 0 || r.top > innerHeight) return;
    if (!best || r.width * r.height > best.width * best.height) best = r;
  };
  document.querySelectorAll("video").forEach((v) => consider(v.getBoundingClientRect()));
  if (!best) document.querySelectorAll("iframe").forEach((f) => consider(f.getBoundingClientRect()));
  return best;
}

function place(): void {
  const box = root?.querySelector<HTMLElement>(".box");
  if (!box) return;
  const r = anchorRect();
  const w = box.offsetWidth || 200;
  if (r) {
    box.style.top = `${Math.max(4, r.top + 8)}px`;
    box.style.left = `${Math.min(innerWidth - w - 8, Math.max(4, r.right - w - 8))}px`;
    box.style.bottom = box.style.right = "";
  } else {
    box.style.bottom = box.style.right = "16px";
    box.style.top = box.style.left = "";
  }
}

function hide(): void {
  host?.remove();
  host = root = null;
  if (placeTimer) clearInterval(placeTimer);
  placeTimer = undefined;
}

function trusted(e: Event): boolean {
  return e.isTrusted;
}

function listArea(): HTMLElement {
  const box = root!.querySelector(".box")!;
  let list = box.querySelector<HTMLElement>(".list");
  if (!list) {
    list = el("div", "list");
    box.append(list);
  }
  list.replaceChildren();
  return list;
}

function message(list: HTMLElement, text: string, error = false): void {
  list.append(el("div", error ? "msg err" : "msg", text));
}

/** Velocity shows its download window instead of starting at once. */
function opensWindow(result: unknown): boolean {
  return [result].flat().some((r) => (r as { awaiting_confirmation?: boolean } | null)?.awaiting_confirmation === true);
}

interface Pick {
  id: number;
  selection: MediaSelection;
  /** The file is the page's video: saved under its title. */
  named?: boolean;
}

async function download(picks: Pick[]): Promise<void> {
  const list = listArea();
  message(list, t("sending"));
  try {
    let asks = false;
    for (const p of picks) asks = opensWindow(await send({ type: "media-download", ...p, title: pageTitle(), direct: picks.length > 1 })) || asks;
    list.replaceChildren();
    // Velocity's own window says the rest.
    if (asks) return list.remove();
    message(list, t("added"));
    setTimeout(() => root?.querySelector(".list")?.remove(), 2500);
  } catch (e) {
    list.replaceChildren();
    message(list, e instanceof Error ? e.message : String(e), true);
  }
}

/** One line of the menu: "1.  name   MP4 file, quality 720p HD". */
function row(list: HTMLElement, n: number, name: string, detail: string, act: () => void): void {
  const b = el("button", "item");
  b.title = name;
  b.append(el("span", "", `${n}.`), el("span", "name", name), el("span", "detail", detail));
  b.addEventListener("click", (e) => {
    if (trusted(e)) act();
  });
  list.append(b);
}

/** "Download all" and a line above the numbered rows. */
function allRow(list: HTMLElement, picks: Pick[]): void {
  if (picks.length < 2) return;
  const b = el("button", "item", t("panelAll"));
  b.addEventListener("click", (e) => {
    if (trusted(e)) void download(picks);
  });
  list.append(b, el("div", "sep"));
}

/** Length, address and picture size of the largest video on the page itself (frames report their own). */
function playing(): { seconds?: number; src?: string; width?: number; height?: number } {
  let best: HTMLVideoElement | undefined;
  let area = 0;
  document.querySelectorAll("video").forEach((v) => {
    const r = v.getBoundingClientRect();
    if (r.width * r.height > area) [best, area] = [v, r.width * r.height];
  });
  const seconds = best && Number.isFinite(best.duration) && best.duration > 0 ? best.duration : undefined;
  return { seconds, src: best?.currentSrc || undefined, width: best?.videoWidth || undefined, height: best?.videoHeight || undefined };
}

type BestEntry = MenuEntry & { id: number; kind: DetectedMedia["kind"]; size?: number; type?: string; named?: boolean };

interface BestMenu {
  title?: string;
  entries: BestEntry[];
  message?: string;
  more?: number;
}

const meta = (name: string) => document.querySelector<HTMLMetaElement>(`meta[property="${name}"]`)?.content;
const pageTitle = () => videoTitle(document.title, meta("og:title"), meta("og:site_name")) || location.hostname;

/**
 * After an update the browser may still run the old background script, which
 * does not know "media-best": the streams are read one by one instead.
 */
async function bestOfOlder(items: DetectedMedia[], cause: unknown): Promise<BestMenu> {
  const read = async (m: DetectedMedia): Promise<BestMenu> => {
    const menu = await send<{ entries: MenuEntry[]; message?: string }>({ type: "media-menu", id: m.id });
    return { ...menu, entries: menu.entries.map((e) => ({ ...e, id: m.id, kind: m.kind, size: m.size, type: fileType(m.url, m.contentType) })) };
  };
  const streams = items.filter((m) => m.kind === "hls" || m.kind === "dash").slice(0, 4);
  const menus = (await Promise.allSettled(streams.map(read))).flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
  const page = items.find((m) => m.kind === "page");
  const best = richest(menus) ?? (page && (await read(page))) ?? menus[0];
  if (!best) throw cause;
  return best;
}

/** The video on screen, from the best source the background script finds. */
async function showBest(items: DetectedMedia[]): Promise<void> {
  const list = listArea();
  message(list, t("readingQualities"));
  try {
    const menu = await send<BestMenu>({ type: "media-best", ...playing(), title: pageTitle() }).catch((e: unknown) => {
      if (e instanceof NoAnswer) return bestOfOlder(items, e);
      throw e;
    });
    const show = (entries: BestEntry[], title: string) => {
      list.replaceChildren();
      const pick = (e: BestEntry): Pick => ({ id: e.id, selection: e.selection, named: e.named });
      allRow(list, entries.map(pick));
      entries.forEach((e, i) => row(list, i + 1, title, rowDetail(e, e), () => void download([pick(e)])));
    };
    show(menu.entries, menu.title ?? pageTitle());
    if (menu.message) message(list, menu.message, menu.entries.length === 0);
    const page = items.find((m) => m.id === menu.more);
    if (page) {
      // The file the player runs can be had at once; the site may offer it in other qualities.
      message(list, t("readingQualities"));
      const more = await send<BestMenu>({ type: "media-menu", id: page.id, title: pageTitle() }).catch(() => undefined);
      // Meanwhile a quality was picked or the menu closed: nothing to add.
      if (!list.isConnected || !list.querySelector(".item")) return;
      const known = new Set(menu.entries.map((e) => e.label));
      const others = (more?.entries ?? []).filter((e) => !known.has(e.label)).map((e) => ({ ...e, id: page.id, kind: page.kind }));
      // Nothing but the file itself under a name of the site's own.
      const useful = others.some((e) => /^\d{3,4}p/.test(e.label));
      show(useful ? [...menu.entries, ...others] : menu.entries, menu.title ?? pageTitle());
    }
  } catch (e) {
    list.replaceChildren();
    message(list, e instanceof Error ? e.message : String(e), true);
    const others = items.filter((m) => m.kind !== "page");
    if (others.length) {
      message(list, t("mediaOtherStreams"));
      listItems(list, others);
    }
  }
}

async function showMenu(item: DetectedMedia): Promise<void> {
  const list = listArea();
  message(list, t("readingQualities"));
  try {
    const menu = await send<{ entries: MenuEntry[]; message?: string }>({ type: "media-menu", id: item.id });
    list.replaceChildren();
    allRow(list, menu.entries.map((e) => ({ id: item.id, selection: e.selection })));
    menu.entries.forEach((entry, i) =>
      row(list, i + 1, pageTitle(), rowDetail(entry, { ...item, type: fileType(item.url, item.contentType) }), () => void download([{ id: item.id, selection: entry.selection }])),
    );
    if (menu.message) message(list, menu.message, menu.entries.length === 0);
  } catch (e) {
    list.replaceChildren();
    message(list, e instanceof Error ? e.message : String(e), true);
  }
}

function listItems(list: HTMLElement, items: DetectedMedia[]): void {
  const shown = items.slice(0, 10);
  // Without a choice of quality Velocity takes the best one.
  allRow(list, shown.map((m) => ({ id: m.id, selection: {} })));
  shown.forEach((m, i) => row(list, i + 1, itemName(m, items, pageTitle()), m.kind === "file" ? formatBytes(m.size) : "MP4", () => void showMenu(m)));
}

async function choose(): Promise<void> {
  const items = await send<DetectedMedia[]>({ type: "media-list" });
  if (items.length === 0) return;
  if (items.some((m) => m.kind !== "file") || playingFile(items, playing().src)) return showBest(items);
  if (items.length === 1) return showMenu(items[0]!);
  listItems(listArea(), items);
}

/** Green play triangle (drawn, no image file). */
function playIcon(): SVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("class", "play");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  const p = document.createElementNS(ns, "path");
  p.setAttribute("d", "M3 1.5 L14 8 L3 14.5 Z");
  p.setAttribute("fill", "#3fae2a");
  p.setAttribute("stroke", "#1d6b10");
  p.setAttribute("stroke-linejoin", "round");
  svg.append(p);
  return svg;
}

export function showPanel(kind: string): void {
  if (dismissed || window.top !== window) return;
  if (host) {
    place();
    return;
  }
  host = document.createElement("velocity-dm-panel");
  root = host.attachShadow({ mode: "closed" });
  const style = el("style");
  style.textContent = CSS;
  const box = el("div", "box");
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-label", t("appName"));
  const bar = el("div", "bar");
  const main = el("button", "main");
  main.append(playIcon(), el("span", "", kind === "file" ? t("menuLink") : t("panelDownloadVideo")));
  main.title = t("panelMainTitle");
  main.addEventListener("click", (e) => {
    if (!trusted(e)) return;
    if (root?.querySelector(".list")) root.querySelector(".list")!.remove();
    else void choose().catch((err) => message(listArea(), err instanceof Error ? err.message : String(err), true));
  });
  const help = el("button", "small", "?");
  help.title = t("panelHelpTitle");
  help.setAttribute("aria-label", t("panelHelpTitle"));
  help.addEventListener("click", (e) => {
    if (trusted(e)) message(listArea(), t("panelHelp"));
  });
  const close = el("button", "small", "✕");
  close.title = t("panelHide");
  close.setAttribute("aria-label", t("panelHide"));
  close.addEventListener("click", (e) => {
    if (!trusted(e)) return;
    dismissed = true;
    hide();
  });
  bar.append(main, help, close);
  box.append(bar);
  root.append(style, box);
  (document.body ?? document.documentElement).append(host);
  place();
  placeTimer = window.setInterval(place, 1000);
  addEventListener("scroll", place, { passive: true });
  addEventListener("resize", place, { passive: true });
}

/** A new page in a single-page app: start fresh. */
export function resetPanel(): void {
  dismissed = false;
  hide();
}
