// Background script: catches downloads, provides context menus, and talks to
// the desktop app through the native messaging host.
import { t } from "./i18n.ts";

import { handOff, type DownloadsApi } from "./handoff.ts";
import { decide } from "./interception.ts";
import {
  BypassList,
  candidateFromItem,
  cookieHeader,
  normalizeLinks,
  toInterceptionSettings,
  type BrowserConfig,
  type HostDownload,
  type PageLink,
} from "./logic.ts";
import { addDownloads, callHost, getConfig, HostError, rememberedConfig, setConfigListener, type PingResult } from "./native.ts";
import {
  addDetection,
  bestStream,
  classify,
  fileType,
  headerValue,
  menuFor,
  pictureQuality,
  playingFile,
  primary,
  samePage,
  sizeFromHeaders,
  type DetectedMedia,
  type MediaInfo,
  type MediaSelection,
  usualHeaders,
  type MenuEntry,
  type ProbedStream,
} from "./media.ts";
import { reloadIfReplaced } from "./updated.ts";
import { objectAfter, pageMedia, readableSite, readPlayer, vimeoPlayer, vimeoStreams, type PageMedia } from "./pagemedia.ts";

import { proxyFromRequest, proxyFromSettings, type FirefoxProxyInfo, type ProxyValue } from "./proxy.ts";

const bypass = new BypassList();

const MENU = {
  link: "vdm-link",
  media: "vdm-media",
  selection: "vdm-selection",
  all: "vdm-all",
} as const;

// -- state & badge ------------------------------------------------------------

async function locallyEnabled(): Promise<boolean> {
  const r = await chrome.storage.local.get("enabled");
  return r.enabled !== false;
}

async function setBadge(state: "on" | "off" | "error"): Promise<void> {
  const text = state === "on" ? "" : state === "off" ? "off" : "!";
  const title =
    state === "on"
      ? "Velocity Download Manager"
      : state === "off"
        ? "Velocity: download catching is off"
        : "Velocity: cannot reach the desktop app";
  await chrome.action.setBadgeText({ text });
  await chrome.action.setBadgeBackgroundColor({ color: state === "error" ? "#C42B1C" : "#6B7280" });
  await chrome.action.setTitle({ title });
}

async function refreshBadge(): Promise<void> {
  if (!(await locallyEnabled())) return setBadge("off");
  try {
    await getConfig(true);
    await setBadge("on");
  } catch {
    await setBadge("error");
  }
}

// -- helpers -----------------------------------------------------------------

function baseName(path: string | undefined): string | undefined {
  if (!path) return undefined;
  const n = path.split(/[\\/]/).pop();
  return n ? n : undefined;
}

async function cookiesFor(url: string): Promise<string | undefined> {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    return cookieHeader(cookies);
  } catch {
    return undefined;
  }
}

// Firefox tells the proxy with each request instead of in a setting.
const firefoxProxies = new Map<string, string | undefined>();
const hostOf = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
};

/** The proxy another extension set in this browser, for `url`. */
async function browserProxy(url: string): Promise<string | undefined> {
  const settings = (chrome as { proxy?: typeof chrome.proxy }).proxy?.settings;
  if (!settings?.get || !determining) return firefoxProxies.get(hostOf(url));
  try {
    const s = await settings.get({ incognito: false });
    // The system's or the user's own proxy is Velocity's own setting.
    if (s.levelOfControl !== "controlled_by_other_extensions") return undefined;
    return proxyFromSettings(s.value as ProxyValue, url);
  } catch {
    return undefined;
  }
}

/** Build host requests for URLs, adding cookies only when the user opted in. */
async function buildDownloads(urls: string[], referer: string | undefined, pageTitle?: string): Promise<HostDownload[]> {
  let sendCookies = false;
  let useProxy = false;
  try {
    const cfg = await getConfig();
    sendCookies = cfg.send_cookies;
    useProxy = cfg.use_browser_proxy === true;
  } catch {
    /* host unreachable: addDownloads will report it */
  }
  const out: HostDownload[] = [];
  for (const url of urls) {
    const d: HostDownload = { url, referer, user_agent: navigator.userAgent, page_title: pageTitle };
    if (sendCookies) d.cookie = await cookiesFor(url);
    if (useProxy) d.proxy = await browserProxy(url);
    out.push(d);
  }
  return out;
}

// -- catching browser downloads ------------------------------------------------

/** Hands a browser download to Velocity if the settings say so; true when Velocity took it. */
async function handleCreated(item: chrome.downloads.DownloadItem): Promise<boolean> {
  if (item.byExtensionId === chrome.runtime.id) return false;
  if (item.state && item.state !== "in_progress") return false;
  if (item.incognito) return false; // private windows: leave to the browser
  const enabled = await locallyEnabled();
  const candidate = candidateFromItem(item, bypass.take(item.url, item.finalUrl));
  const takes = (cfg: BrowserConfig) => decide(candidate, toInterceptionSettings(cfg, enabled)).intercept;
  const url = item.finalUrl || item.url;
  let cfg: BrowserConfig | undefined;
  try {
    const taken = await handOff(chrome.downloads as unknown as DownloadsApi, item.id, {
      likely: async () => {
        const known = await rememberedConfig();
        return enabled && !candidate.bypass && (!known || takes(known));
      },
      wanted: async () => {
        cfg = await getConfig();
        return takes(cfg);
      },
      give: async () => {
        const dl: HostDownload = {
          url,
          referer: item.referrer || undefined,
          user_agent: navigator.userAgent,
          file_name: baseName(item.filename),
        };
        if (cfg?.send_cookies) dl.cookie = await cookiesFor(url);
        if (cfg?.use_browser_proxy) dl.proxy = await browserProxy(url);
        const [r] = await addDownloads([dl]);
        if (!r?.ok) throw new HostError(r?.error ?? t("errNotAccepted"));
      },
    });
    if (taken) await setBadge("on");
    return taken;
  } catch (e) {
    console.warn("Velocity: hand-off failed, continuing in the browser:", e);
    await setBadge("error");
    return false;
  }
}

// Chromium learns the server's file name (Content-Disposition) only after
// onCreated, so decide in onDeterminingFilename there. Firefox has no such event
// and already knows the name in onCreated.
// The browser cannot finish a download until every listener has answered
// suggest(), so answer only after deciding: otherwise a small file (Google
// Drive, for example) is complete in the browser before it can be cancelled,
// and the user gets it twice.
const determining = (chrome.downloads as Partial<typeof chrome.downloads>).onDeterminingFilename;
if (determining) {
  determining.addListener((item, suggest) => {
    void handleCreated(item)
      .catch(() => false)
      .then((taken) => {
        if (taken) return; // cancelled: nothing left to name
        try {
          suggest(); // keep the browser's choice of name
        } catch {
          /* the download is gone */
        }
      });
    return true; // suggest() is called later
  });
} else {
  chrome.downloads.onCreated.addListener((item) => {
    void handleCreated(item);
  });
}

// -- context menus -----------------------------------------------------------

const MENU_CONTEXTS = {
  link: ["link"],
  media: ["image", "video", "audio"],
  selection: ["selection"],
  all: ["page"],
} as const;
const MENU_TEXT = { link: "menuLink", media: "menuMedia", selection: "menuSelection", all: "menuAll" } as const;

function createMenus(hidden: readonly string[] = []): void {
  chrome.contextMenus.removeAll(() => {
    for (const k of ["link", "media", "selection", "all"] as const) {
      if (hidden.includes(k)) continue;
      chrome.contextMenus.create({ id: MENU[k], title: t(MENU_TEXT[k]), contexts: [...MENU_CONTEXTS[k]] }, () => void chrome.runtime.lastError);
    }
  });
}

// Keys and menu entries chosen in Velocity: remembered, so they hold after the
// browser restarts and are only rebuilt when they change.
setConfigListener((cfg) => {
  void (async () => {
    const keys = { bypass: cfg.bypass_key ?? "alt", force: cfg.force_key ?? "" };
    const hidden = cfg.hidden_menus ?? [];
    const selectionButton = cfg.selection_button !== false;
    const old = await chrome.storage.local.get(["keys", "hiddenMenus", "selectionButton"]);
    if (old.selectionButton !== selectionButton) await chrome.storage.local.set({ selectionButton });
    if (JSON.stringify(old.keys) !== JSON.stringify(keys)) await chrome.storage.local.set({ keys });
    if (JSON.stringify(old.hiddenMenus ?? []) !== JSON.stringify(hidden)) {
      await chrome.storage.local.set({ hiddenMenus: hidden });
      createMenus(hidden);
    }
  })();
});

async function restoreMenus(): Promise<void> {
  createMenus(((await chrome.storage.local.get("hiddenMenus")).hiddenMenus as string[] | undefined) ?? []);
}

/** Runs inside the page (must be self-contained: it is serialized). */
function collectPageLinks(selectionOnly: boolean): { url: string; text: string; kind: "link" | "image" | "media" }[] {
  const out: { url: string; text: string; kind: "link" | "image" | "media" }[] = [];
  const sel = window.getSelection();
  const ranges: Range[] = [];
  if (selectionOnly && sel) for (let i = 0; i < sel.rangeCount; i++) ranges.push(sel.getRangeAt(i));
  const included = (n: Node) => !selectionOnly || ranges.some((r) => r.intersectsNode(n));
  document.querySelectorAll<HTMLAnchorElement>("a[href]").forEach((a) => {
    if (included(a)) out.push({ url: a.href, text: (a.textContent || a.title || "").trim(), kind: "link" });
  });
  if (!selectionOnly) {
    document.querySelectorAll<HTMLImageElement>("img[src]").forEach((i) => out.push({ url: i.currentSrc || i.src, text: i.alt || "", kind: "image" }));
    document.querySelectorAll<HTMLMediaElement | HTMLSourceElement>("video[src], audio[src], source[src]").forEach((m) =>
      out.push({ url: (m as HTMLMediaElement).currentSrc || m.src, text: "", kind: "media" }),
    );
  }
  return out;
}

async function openPicker(tabId: number, selectionOnly: boolean, pageUrl?: string, title?: string): Promise<void> {
  let links: PageLink[] = [];
  try {
    const results = await chrome.scripting.executeScript({
      target: { tabId, allFrames: true },
      func: collectPageLinks,
      args: [selectionOnly],
    });
    links = normalizeLinks(results.flatMap((r) => (r.result as PageLink[] | undefined) ?? []));
  } catch (e) {
    console.warn("Velocity: cannot read links from this page:", e);
  }
  const key = `pick-${Date.now()}-${Math.random().toString(36).slice(2)}`;
  await chrome.storage.session.set({ [key]: { links, pageUrl, title, selectionOnly } });
  await chrome.tabs.create({ url: chrome.runtime.getURL(`picker.html?key=${encodeURIComponent(key)}`) });
}

chrome.contextMenus.onClicked.addListener((info, tab) => {
  void (async () => {
    const referer = info.pageUrl || tab?.url;
    if (info.menuItemId === MENU.link && info.linkUrl) {
      await sendUrls([info.linkUrl], referer, tab?.title);
    } else if (info.menuItemId === MENU.media && info.srcUrl) {
      await sendUrls([info.srcUrl], referer, tab?.title);
    } else if ((info.menuItemId === MENU.selection || info.menuItemId === MENU.all) && tab?.id !== undefined) {
      await openPicker(tab.id, info.menuItemId === MENU.selection, referer, tab.title);
    }
  })();
});

async function sendUrls(urls: string[], referer: string | undefined, title?: string) {
  try {
    const results = await addDownloads(await buildDownloads(urls, referer, title));
    await setBadge("on");
    return results;
  } catch (e) {
    await setBadge("error");
    throw e;
  }
}

/** A link clicked with the "always download with Velocity" key; only while the user has set one. */
async function forced(url: string, tab: chrome.tabs.Tab): Promise<void> {
  if (tab.incognito || !/^(https?|ftp):/i.test(url)) return;
  try {
    if (!(await getConfig()).force_key) return;
    await sendUrls([url], tab.url, tab.title);
  } catch (e) {
    console.warn("Velocity: could not send the link:", e);
  }
}

// -- streams and media files the page plays -------------------------------------
// Detected from response headers (observation only). Kept per tab in session
// storage so it survives the service worker being stopped.

let nextMediaId = Date.now();
const mediaKey = (tabId: number) => `media:${tabId}`;
/** The address the tab's list belongs to. */
const pageKey = (tabId: number) => `page:${tabId}`;

async function tabMedia(tabId: number): Promise<DetectedMedia[]> {
  const r = await chrome.storage.session.get(mediaKey(tabId));
  return (r[mediaKey(tabId)] as DetectedMedia[] | undefined) ?? [];
}

// Serialize updates per tab (responses arrive in bursts).
const mediaLocks = new Map<number, Promise<void>>();
function withTabLock(tabId: number, f: () => Promise<void>): Promise<void> {
  const prev = mediaLocks.get(tabId) ?? Promise.resolve();
  const next = prev.then(f, f);
  mediaLocks.set(tabId, next.catch(() => {}));
  return next;
}

async function notifyPanel(tabId: number, list: DetectedMedia[]): Promise<void> {
  let show = false;
  try {
    const cfg = await getConfig();
    show = cfg.show_media_panel !== false;
    applyMediaLimits(cfg);
  } catch {
    return; // Velocity not reachable: no panel
  }
  if (!show || !(await locallyEnabled())) return;
  const p = primary(list);
  if (!p) return;
  try {
    await chrome.tabs.sendMessage(tabId, { type: "media-detected", count: list.length, kind: p.kind }, { frameId: 0 });
  } catch {
    /* no content script in this tab (e.g. a browser page) */
  }
}

/** Smallest media file offered, from Velocity's settings (kept from the last config read). */
let minMediaBytes = 512 * 1024;
/** Direct files of these types are not offered. */
let hiddenTypes: string[] = [];
function applyMediaLimits(c: BrowserConfig): void {
  if (typeof c.media_min_kb === "number") minMediaBytes = c.media_min_kb * 1024;
  hiddenTypes = c.media_hidden ?? [];
}
void getConfig()
  .then(applyMediaLimits)
  .catch(() => {});

if (!determining) {
  chrome.webRequest.onHeadersReceived.addListener(
    (details): undefined => {
      const host = hostOf(details.url);
      firefoxProxies.delete(host);
      firefoxProxies.set(host, proxyFromRequest((details as { proxyInfo?: FirefoxProxyInfo | null }).proxyInfo));
      if (firefoxProxies.size > 500) firefoxProxies.delete(firefoxProxies.keys().next().value!);
    },
    { urls: ["http://*/*", "https://*/*"] },
  );
}

// Firefox: Referer and Origin as the browser sent them, until the answer arrives (Chromium: `usualHeaders`).
const sentHeaders = new Map<string, { referer?: string; origin?: string }>();
const MEDIA_REQUESTS: `${chrome.webRequest.ResourceType}`[] = ["media", "xmlhttprequest", "other", "object", "sub_frame"];
if (!determining)
  chrome.webRequest.onSendHeaders.addListener(
    (details): undefined => {
      if (details.tabId < 0) return;
      sentHeaders.delete(details.requestId);
      sentHeaders.set(details.requestId, { referer: headerValue(details.requestHeaders, "referer"), origin: headerValue(details.requestHeaders, "origin") });
      if (sentHeaders.size > 500) sentHeaders.delete(sentHeaders.keys().next().value!);
    },
    { urls: ["http://*/*", "https://*/*"], types: MEDIA_REQUESTS },
    ["requestHeaders"],
  );

chrome.webRequest.onHeadersReceived.addListener(
  (details): undefined => {
    const sent = determining ? usualHeaders(details.url, details.type, details.initiator) : sentHeaders.get(details.requestId);
    if (details.tabId < 0 || details.statusCode >= 400) return;
    const ct = headerValue(details.responseHeaders, "content-type");
    const size = sizeFromHeaders(details.responseHeaders);
    const kind = classify(details.url, ct, size, minMediaBytes);
    if (!kind) return;
    if (kind === "file" && hiddenTypes.includes(fileType(details.url, ct))) return;
    const tabId = details.tabId;
    const d = details as chrome.webRequest.OnHeadersReceivedDetails & { documentUrl?: string; originUrl?: string };
    const m: DetectedMedia = {
      id: nextMediaId++,
      url: details.url,
      kind,
      contentType: ct,
      size,
      referer: d.initiator ?? d.documentUrl ?? d.originUrl,
      sent,
      at: Date.now(),
    };
    void withTabLock(tabId, async () => {
      const list = addDetection(await tabMedia(tabId), m);
      if (!list) return;
      await chrome.storage.session.set({ [mediaKey(tabId)]: list });
      await notifyPanel(tabId, list);
    });
  },
  { urls: ["http://*/*", "https://*/*"], types: MEDIA_REQUESTS },
  ["responseHeaders"],
);

chrome.tabs.onUpdated.addListener((tabId, change) => {
  // A new page, or another video in a single-page site: forget what the previous one played.
  const url = change.url;
  if (!url) return;
  const inPage = change.status !== "loading";
  void withTabLock(tabId, async () => {
    const old = (await chrome.storage.session.get(pageKey(tabId)))[pageKey(tabId)] as string | undefined;
    await chrome.storage.session.set({ [pageKey(tabId)]: url });
    if (inPage && old && samePage(old, url)) {
      const list = (await tabMedia(tabId)).map((m) => (m.kind === "page" && !m.frameId ? { ...m, url } : m));
      await chrome.storage.session.set({ [mediaKey(tabId)]: list });
      return;
    }
    await chrome.storage.session.remove(mediaKey(tabId));
    if (inPage) chrome.tabs.sendMessage(tabId, { type: "media-reset" }, { frameId: 0 }).catch(() => {});
  });
});

/**
 * The page, or a frame in it, shows a video player: offer its video (read by
 * yt-dlp in Velocity). `frame.url` comes from the browser, not from the page.
 */
async function pageVideo(tab: chrome.tabs.Tab, frame: { id: number; url?: string }, seconds?: number): Promise<void> {
  const url = frame.id === 0 ? tab.url : frame.url;
  if (tab.id === undefined || !url || !/^https?:/i.test(url) || tab.incognito) return;
  const tabId = tab.id;
  const m: DetectedMedia = { id: nextMediaId++, url, kind: "page", referer: tab.url, frameId: frame.id, seconds, at: Date.now() };
  await withTabLock(tabId, async () => {
    const known = await tabMedia(tabId);
    const same = known.find((x) => x.kind === "page" && x.url === url);
    if (same) {
      same.seconds = seconds ?? same.seconds;
      await chrome.storage.session.set({ [mediaKey(tabId)]: known });
      return;
    }
    const list = addDetection(known, m);
    if (!list) return;
    await chrome.storage.session.set({ [mediaKey(tabId)]: list });
    await notifyPanel(tabId, list);
  });
}
chrome.tabs.onRemoved.addListener((tabId) => void chrome.storage.session.remove([mediaKey(tabId), openKey(tabId), pageKey(tabId)]));

async function findMedia(tabId: number, id: number): Promise<DetectedMedia> {
  const m = (await tabMedia(tabId)).find((x) => x.id === id);
  if (!m) throw new Error(t("errMediaGone"));
  return m;
}

async function mediaRequest(m: DetectedMedia, title: string | undefined, pageUrl: string | undefined) {
  let referer = m.sent ? m.sent.referer : (pageUrl ?? m.referer);
  // Within one site the browser tells the whole address of the page.
  if (pageUrl && referer === `${new URL(pageUrl).origin}/` && m.url.startsWith(referer)) referer = pageUrl;
  const [d] = await buildDownloads([m.url], referer, title);
  if (d && m.sent?.origin && m.sent.origin !== "null") d.headers = [["Origin", m.sent.origin]];
  return d;
}

/** What the site's own player says about the video on screen (YouTube, Facebook); null: ask yt-dlp. */
async function openVideo(tabId: number, url: string, frameId = 0): Promise<PageMedia | null> {
  const site = readableSite(url);
  if (!site) return null;
  try {
    const [r] = await chrome.scripting.executeScript({ target: { tabId, frameIds: [frameId] }, world: "MAIN", func: readPlayer, args: [site] });
    return pageMedia(site, r?.result, url);
  } catch {
    return null;
  }
}
// The menu's video, kept for the download: a feed may have scrolled on.
const openKey = (tabId: number) => `open:${tabId}`;

async function pageRequest(m: DetectedMedia, open: PageMedia | null, title: string | undefined, pageUrl: string | undefined) {
  const d = await mediaRequest(open ? { ...m, url: open.url } : m, title, pageUrl);
  if (open && d) {
    d.page_media = open.json;
    // Addresses taken from the page work without a sign-in: never send its cookies along.
    if (readableSite(open.url) === "facebook") delete d.cookie;
  }
  return d;
}

/** Menu for one detection: qualities of a stream, or a single entry for a file. */
async function mediaMenu(tabId: number, id: number, title?: string, pageUrl?: string): Promise<{ entries: MenuEntry[]; message?: string; title?: string }> {
  const m = await findMedia(tabId, id);
  if (m.kind === "file") return { entries: [{ label: t("entryDownload"), selection: {} }] };
  const site = m.kind === "page";
  const open = site ? await openVideo(tabId, m.frameId ? m.url : (pageUrl ?? m.url), m.frameId) : null;
  if (site) await chrome.storage.session.set({ [openKey(tabId)]: { id, open } });
  return menuOf(await callHost<MediaInfo>("media_info", { media: await pageRequest(m, open, title, pageUrl), site }));
}

async function menuOf(info: MediaInfo) {
  let audio = true;
  let types: string[] = [];
  try {
    const cfg = await getConfig();
    audio = cfg.media_audio_entries !== false;
    types = cfg.media_types ?? [];
  } catch {
    /* keep the default */
  }
  // The site's own title; a stream has none of use.
  return { ...menuFor(info, types, audio), title: (info.kind === "site" && info.title?.trim()) || undefined };
}

/** Vimeo's player names its stream only in its settings: the first of its servers that answers is added to what the tab loaded. */
async function vimeoMedia(tabId: number, pageUrl: string, frameId: number): Promise<DetectedMedia | undefined> {
  const player = vimeoPlayer(pageUrl);
  if (!player) return undefined;
  try {
    let config: unknown;
    if (frameId) {
      const func = () => (window as { playerConfig?: unknown }).playerConfig;
      const [r] = await chrome.scripting.executeScript({ target: { tabId, frameIds: [frameId] }, world: "MAIN", func });
      config = r?.result;
    } else {
      const r = await fetch(player, { credentials: "include" });
      config = r.ok ? objectAfter(await r.text(), "playerConfig") : undefined;
    }
    const site = new URL(player).origin;
    const m = await Promise.any(
      vimeoStreams(config).map(async (url) => {
        const s: DetectedMedia = { id: nextMediaId++, url, kind: "hls", sent: { referer: `${site}/`, origin: site }, at: Date.now() };
        await callHost<MediaInfo>("media_info", { media: await mediaRequest(s, undefined, undefined), site: false });
        return s;
      }),
    );
    await withTabLock(tabId, async () => {
      const list = addDetection(await tabMedia(tabId), m);
      if (list) await chrome.storage.session.set({ [mediaKey(tabId)]: list });
    });
    return m;
  } catch (e) {
    console.warn("Velocity: could not read the Vimeo player:", e);
    return undefined;
  }
}

/**
 * Menu for the video on screen. In this order: the site's own player (at
 * once), the stream the page loaded if it is as long as that video, the file
 * the player shows, the page read by yt-dlp, then whatever else was loaded.
 * `more`: the page, for the qualities a site may offer besides the file.
 */
async function bestMenu(tabId: number, seconds: number | undefined, src: string | undefined, title?: string, pageUrl?: string, quality?: string) {
  const items = await tabMedia(tabId);
  const kindOf = (id: number) => items.find((m) => m.id === id)!;
  const from = (id: number, menu: { entries: MenuEntry[]; message?: string; title?: string }) => ({
    title: menu.title,
    entries: menu.entries.map((e) => ({ ...e, id, kind: kindOf(id).kind, size: kindOf(id).size })),
    message: menu.message,
  });
  const pages = items.filter((m) => m.kind === "page").sort((a, b) => (a.frameId ?? 0) - (b.frameId ?? 0));
  for (const p of pages)
    if (readableSite(p.frameId ? p.url : (pageUrl ?? p.url))) return from(p.id, await mediaMenu(tabId, p.id, title, pageUrl));

  for (const p of pages) {
    const m = await vimeoMedia(tabId, p.frameId ? p.url : (pageUrl ?? p.url), p.frameId ?? 0);
    if (!m) continue;
    items.push(m);
    try {
      const menu = await mediaMenu(tabId, m.id, title, pageUrl);
      if (menu.entries.length) return from(m.id, menu);
    } catch {
      /* another way may work */
    }
  }

  const length = seconds ?? pages.find((p) => p.seconds)?.seconds;
  // The first ones (main playlists) and the latest ones (the video after an advertisement).
  const streams = items.filter((m) => m.kind === "hls" || m.kind === "dash");
  const some = streams.length > 8 ? [...streams.slice(0, 4), ...streams.slice(-4)] : streams;
  const probed: ProbedStream[] = [];
  let protectedStream = false;
  let liveStream = false;
  const reading = Promise.all(
    some.map(async (m) => {
      try {
        const info = await callHost<MediaInfo>("media_info", { media: await mediaRequest(m, title, pageUrl), site: false });
        protectedStream ||= info.drm;
        liveStream ||= info.live;
        probed.push({ id: m.id, info });
      } catch (e) {
        console.warn("Velocity: could not read a stream:", e);
      }
    }),
  );
  const choice = async () => {
    const { best, sure } = bestStream(probed, length);
    return { sure, menu: best && from(best.id, await menuOf(best.info)) };
  };
  if (streams.length) {
    await Promise.race([reading, new Promise((r) => setTimeout(r, 6000))]);
    const c = await choice();
    if (c.menu && (c.sure || !pages.length)) return c.menu;
  }
  const file = playingFile(items, src);
  const fileEntry = (m: DetectedMedia) => ({ id: m.id, kind: m.kind, size: m.size, type: fileType(m.url, m.contentType), label: t("entryDownload"), selection: {} });
  if (file) return { entries: [{ ...fileEntry(file), label: quality ?? t("entryDownload"), named: true }], more: pages[0]?.id };
  let failure: unknown;
  for (const p of pages) {
    try {
      const menu = from(p.id, await mediaMenu(tabId, p.id, title, pageUrl));
      if (menu.entries.length) return menu;
      failure = new Error(menu.message);
    } catch (e) {
      failure ??= e;
    }
  }
  await reading;
  const c = await choice();
  if (c.menu) return c.menu;
  if (protectedStream) return { entries: [], message: t("mediaDrm") };
  if (liveStream) return { entries: [], message: t("mediaLive") };
  const files = items.filter((m) => m.kind === "file").sort((a, b) => (b.size ?? 0) - (a.size ?? 0));
  if (files.length) return { entries: files.slice(0, 10).map(fileEntry) };
  throw failure ?? new Error(t("errMediaGone"));
}

/** `direct`: one of several picked at once; Velocity starts it without a window. `named`: the file is the page's video. */
async function mediaDownload(tabId: number, id: number, selection: MediaSelection, title?: string, pageUrl?: string, direct = false, named = false) {
  const m = await findMedia(tabId, id);
  if (m.kind === "file") {
    const d = await mediaRequest(m, title, pageUrl);
    // The video on screen is saved under its title, not as "a81f3.mp4".
    if (d && named && title) d.file_name = `${title}.${fileType(m.url, m.contentType) || "mp4"}`;
    const r = await addDownloads(d ? [d] : []);
    await setBadge("on");
    return r;
  }
  // The kind decides the source, never the page: a page video is always read by yt-dlp.
  const sel = { ...selection, source: m.kind === "page" ? "site" : "" };
  const kept = (await chrome.storage.session.get(openKey(tabId)))[openKey(tabId)] as { id: number; open: PageMedia | null } | undefined;
  const open = m.kind === "page" && kept?.id === id ? kept.open : null;
  const r = await callHost("add_media", { media: await pageRequest(m, open, title, pageUrl), selection: sel, direct });
  await setBadge("on");
  return r;
}

// -- keyboard shortcut ---------------------------------------------------------

async function toggle(): Promise<boolean> {
  const enabled = !(await locallyEnabled());
  await chrome.storage.local.set({ enabled });
  await refreshBadge();
  return enabled;
}

chrome.commands.onCommand.addListener((command) => {
  if (command === "toggle-interception") void toggle();
});

// -- messages from content script, popup and picker ------------------------------

type Message =
  | { type: "bypass"; url: string }
  | { type: "force"; url: string }
  | { type: "page-video"; seconds?: number }
  | { type: "pick-selection" }
  | { type: "status" }
  | { type: "toggle" }
  | { type: "open-ui" }
  | { type: "pick-all"; tabId: number }
  | { type: "add-links"; urls: string[]; referer?: string; title?: string }
  | { type: "media-list"; tabId?: number }
  | { type: "media-best"; seconds?: number; src?: string; title?: string; width?: number; height?: number }
  | { type: "media-menu"; id: number; tabId?: number }
  | { type: "media-download"; id: number; selection: MediaSelection; tabId?: number; direct?: boolean; named?: boolean; title?: string };

chrome.runtime.onMessage.addListener((msg: Message, sender, sendResponse) => {
  const fromExtensionPage = sender.url?.startsWith(chrome.runtime.getURL("")) ?? false;
  const respond = (p: Promise<unknown>) => {
    p.then((r) => sendResponse({ ok: true, result: r })).catch((e: unknown) =>
      sendResponse({ ok: false, error: e instanceof Error ? e.message : String(e) }),
    );
    return true; // async response
  };
  // Content scripts may report clicks with a special key and use the media panel, the latter only for
  // media detected in their own tab (by id; never an address they supply).
  if (!fromExtensionPage) {
    const tab = sender.tab;
    if (msg?.type === "bypass" && typeof msg.url === "string" && tab) bypass.add(msg.url);
    if (msg?.type === "force" && typeof msg.url === "string" && tab) {
      void forced(msg.url, tab);
      return false;
    }
    if (msg?.type === "page-video" && tab && sender.frameId !== undefined) {
      void reloadIfReplaced();
      void pageVideo(tab, { id: sender.frameId, url: sender.url }, positive(msg.seconds));
      return false;
    }
    if (msg?.type === "pick-selection" && tab?.id !== undefined) {
      void openPicker(tab.id, true, tab.url, tab.title);
      return false;
    }
    // The plain title of the video, as the panel shows it.
    const own = (msg as { title?: unknown })?.title;
    const title = typeof own === "string" && own.trim() ? own.trim().slice(0, 300) : tab?.title;
    if (tab?.id !== undefined && sender.frameId === 0 && typeof (msg as { id?: unknown })?.id === "number") {
      if (msg.type === "media-menu") return respond(mediaMenu(tab.id, msg.id, title, tab.url));
      if (msg.type === "media-download")
        return respond(mediaDownload(tab.id, msg.id, sanitizeSelection(msg.selection), title, tab.url, msg.direct === true, msg.named === true));
    }
    if (msg?.type === "media-best" && tab?.id !== undefined && sender.frameId === 0)
      return respond(
        bestMenu(tab.id, positive(msg.seconds), typeof msg.src === "string" ? msg.src : undefined, title, tab.url, pictureQuality(positive(msg.width), positive(msg.height))),
      );
    if (msg?.type === "media-list" && tab?.id !== undefined && sender.frameId === 0) return respond(tabMedia(tab.id));
    return false;
  }
  switch (msg?.type) {
    case "status":
      return respond(
        (async () => {
          const enabled = await locallyEnabled();
          try {
            const ping = await callHost<PingResult>("ping");
            await setBadge(enabled ? "on" : "off");
            return { connected: true, enabled, ping };
          } catch (e) {
            await setBadge("error");
            return { connected: false, enabled, error: e instanceof Error ? e.message : String(e) };
          }
        })(),
      );
    case "toggle":
      return respond(toggle());
    case "open-ui":
      return respond(callHost("open_ui"));
    case "pick-all":
      return respond(
        (async () => {
          const tab = await chrome.tabs.get(msg.tabId);
          await openPicker(msg.tabId, false, tab.url, tab.title);
        })(),
      );
    case "add-links":
      return respond(sendUrls(msg.urls.slice(0, 5000), msg.referer, msg.title));
    case "media-list":
      return respond(msg.tabId === undefined ? Promise.resolve([]) : tabMedia(msg.tabId));
    case "media-menu":
    case "media-download":
      return respond(
        (async () => {
          if (msg.tabId === undefined) throw new Error("no tab");
          const tab = await chrome.tabs.get(msg.tabId);
          return msg.type === "media-menu"
            ? mediaMenu(msg.tabId, msg.id, tab.title, tab.url)
            : mediaDownload(msg.tabId, msg.id, sanitizeSelection(msg.selection), tab.title, tab.url);
        })(),
      );
    default:
      return false;
  }
});

// Velocity was updated while the browser kept this script.
void reloadIfReplaced();

const positive = (v: unknown) => (typeof v === "number" && Number.isFinite(v) && v > 0 ? v : undefined);

/** Keep only known fields of a selection with the right types. */
function sanitizeSelection(s: unknown): MediaSelection {
  const o = (s && typeof s === "object" ? s : {}) as Record<string, unknown>;
  const str = (v: unknown) => (typeof v === "string" && v.length <= 200 ? v : undefined);
  return {
    video: str(o.video),
    audio: str(o.audio),
    container: str(o.container) ?? "",
    audio_only: o.audio_only === true,
    subtitles: Array.isArray(o.subtitles) ? o.subtitles.filter((x): x is string => typeof x === "string").slice(0, 20) : [],
  };
}

chrome.runtime.onInstalled.addListener(() => {
  void restoreMenus();
  void refreshBadge();
});
chrome.runtime.onStartup.addListener(() => {
  void restoreMenus();
  void refreshBadge();
});
