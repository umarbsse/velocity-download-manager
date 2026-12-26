// Pure helpers used by the background script, popup and picker (unit-tested).

import type { DownloadCandidate, InterceptionSettings } from "./interception.ts";

/** Browser-integration settings as sent by vdmcore (`BrowserSettings`). */
export interface BrowserConfig {
  enabled: boolean;
  extensions: string[];
  excluded_sites: string[];
  included_sites: string[];
  min_size_kb: number;
  confirm_dialog: boolean;
  send_cookies: boolean;
  /** Key held while clicking a link: leave it to the browser / always take it ("alt", "ctrl", "shift" or ""). */
  bypass_key?: string;
  force_key?: string;
  /** Context-menu entries the user turned off ("link", "media", "selection", "all"). */
  hidden_menus?: string[];
  /** Show the "Download video" panel on pages that play a stream. */
  show_media_panel?: boolean;
  /** Media files smaller than this (KB) are not offered. */
  media_min_kb?: number;
  /** Offer "Audio only" entries in the panel's menu. */
  media_audio_entries?: boolean;
  /** File types offered for a stream ("mp4", "mkv", …; empty: the one set in Velocity). */
  media_types?: string[];
  /** Types of direct media files that are not offered ("ts", "flv", …). */
  media_hidden?: string[];
  /** Show a button when several links are selected. */
  selection_button?: boolean;
  /** Download through the proxy another extension set in the browser. */
  use_browser_proxy?: boolean;
}

/** One download handed to the native host. */
export interface HostDownload {
  url: string;
  referer?: string;
  cookie?: string;
  file_name?: string;
  user_agent?: string;
  page_title?: string;
  /** Qualities read from the open video page. */
  page_media?: string;
  headers?: [string, string][];
  /** Proxy another extension set, as "scheme://host:port". */
  proxy?: string;
}

/** Combine the desktop app's settings with the extension's own on/off switch. */
export function toInterceptionSettings(cfg: BrowserConfig, locallyEnabled: boolean): InterceptionSettings {
  return {
    enabled: cfg.enabled && locallyEnabled,
    extensions: cfg.extensions,
    excludedSites: cfg.excluded_sites,
    includedSites: cfg.included_sites,
    minSizeBytes: Math.max(0, cfg.min_size_kb) * 1024,
  };
}

/** Subset of chrome.downloads.DownloadItem we rely on (works for Firefox too). */
export interface DownloadItemLike {
  url: string;
  finalUrl?: string;
  filename?: string;
  mime?: string;
  fileSize?: number;
  totalBytes?: number;
  referrer?: string;
}

export function candidateFromItem(item: DownloadItemLike, bypass: boolean): DownloadCandidate {
  const size = item.fileSize !== undefined && item.fileSize > 0 ? item.fileSize : item.totalBytes;
  return {
    url: item.url,
    finalUrl: item.finalUrl,
    filename: item.filename || undefined,
    mime: item.mime,
    fileSize: size !== undefined && size > 0 ? size : undefined,
    pageUrl: item.referrer,
    bypass,
  };
}

/** Cookies → a `Cookie:` header value (no CR/LF possible). */
export function cookieHeader(cookies: { name: string; value: string }[]): string | undefined {
  const parts = cookies
    .filter((c) => c.name && !/[\r\n;]/.test(c.name) && !/[\r\n]/.test(c.value))
    .map((c) => `${c.name}=${c.value}`);
  return parts.length ? parts.join("; ") : undefined;
}

export interface PageLink {
  url: string;
  text: string;
  kind: "link" | "image" | "media";
}

/** Keep http(s)/ftp links, drop fragments-only duplicates, keep first occurrence. */
export function normalizeLinks(links: PageLink[]): PageLink[] {
  const seen = new Set<string>();
  const out: PageLink[] = [];
  for (const l of links) {
    let u: URL;
    try {
      u = new URL(l.url);
    } catch {
      continue;
    }
    if (!["http:", "https:", "ftp:"].includes(u.protocol)) continue;
    u.hash = "";
    const key = u.href;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({ url: key, text: l.text.trim().slice(0, 200), kind: l.kind });
  }
  return out;
}

/** Extension of a URL's path (lower-case, no dot), or "". */
export function urlExt(url: string): string {
  try {
    const last = decodeURIComponent(new URL(url).pathname).split("/").pop() ?? "";
    const dot = last.lastIndexOf(".");
    return dot > 0 && dot < last.length - 1 ? last.slice(dot + 1).toLowerCase() : "";
  } catch {
    return "";
  }
}

/** Picker filter: free text (in URL or text) and optional set of extensions. */
export function filterLinks(links: PageLink[], text: string, exts: Set<string>): PageLink[] {
  const t = text.trim().toLowerCase();
  return links.filter(
    (l) =>
      (t === "" || l.url.toLowerCase().includes(t) || l.text.toLowerCase().includes(t)) &&
      (exts.size === 0 || exts.has(urlExt(l.url))),
  );
}

/** Extensions present in a list, most common first. */
export function extensionCounts(links: PageLink[]): [string, number][] {
  const m = new Map<string, number>();
  for (const l of links) {
    const e = urlExt(l.url);
    if (e) m.set(e, (m.get(e) ?? 0) + 1);
  }
  return [...m.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}

/** Remember Alt+click targets briefly so that download is left to the browser. */
export class BypassList {
  private items = new Map<string, number>();
  private readonly ttlMs: number;
  private readonly now: () => number;
  constructor(ttlMs = 5000, now: () => number = Date.now) {
    this.ttlMs = ttlMs;
    this.now = now;
  }
  add(url: string): void {
    this.items.set(url, this.now() + this.ttlMs);
  }
  /** True (once) if `url` was Alt+clicked recently. */
  take(...urls: (string | undefined)[]): boolean {
    const t = this.now();
    for (const [u, exp] of this.items) if (exp < t) this.items.delete(u);
    for (const u of urls) {
      if (u && this.items.has(u)) {
        this.items.delete(u);
        return true;
      }
    }
    return false;
  }
}
