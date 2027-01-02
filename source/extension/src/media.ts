// Streaming-media detection and download-menu logic (no browser APIs: tested in Node).
import { t } from "./i18n.ts";

/** `page`: the video of the page itself, read by yt-dlp in Velocity (YouTube and other sites). */
export type MediaKind = "hls" | "dash" | "file" | "page";

/** A stream or media file the page loaded. */
export interface DetectedMedia {
  id: number;
  url: string;
  kind: MediaKind;
  contentType?: string;
  size?: number;
  /** Address of the page or frame that loaded it (sent as Referer). */
  referer?: string;
  /** What the browser itself sent with the request: servers often refuse anything else (HTTP 403). */
  sent?: { referer?: string; origin?: string };
  /** `page` only: the frame whose player shows the video (0 or missing: the page itself). */
  frameId?: number;
  /** `page` only: length of the video in that frame's player. */
  seconds?: number;
  at: number;
}

/** Mirrors vdm-proto MediaInfo. */
export interface MediaInfo {
  kind: string;
  title?: string | null;
  drm: boolean;
  live: boolean;
  duration?: number | null;
  variants: { id: string; label: string; width?: number | null; height?: number | null; bandwidth: number; codecs?: string | null; size?: number | null }[];
  audio: { id: string; label: string; language?: string | null }[];
  subtitles: { id: string; label: string; language?: string | null }[];
  ffmpeg_available: boolean;
}

/** Mirrors vdm-proto MediaSelection. */
export interface MediaSelection {
  video?: string;
  audio?: string;
  subtitles?: string[];
  container?: string;
  audio_only?: boolean;
  /** `site`: a video page read by yt-dlp; empty: an HLS/DASH manifest. */
  source?: string;
}

const HLS_TYPES = ["application/vnd.apple.mpegurl", "application/x-mpegurl", "audio/mpegurl", "audio/x-mpegurl"];
const DASH_TYPES = ["application/dash+xml"];
/** Direct files smaller than this are ignored (previews, beacons, UI sounds). */
export const MIN_FILE_BYTES = 512 * 1024;

function pathOf(url: string): string {
  try {
    return new URL(url).pathname.toLowerCase();
  } catch {
    return "";
  }
}

/**
 * Classify a network response. `contentType` without parameters, lower-case
 * or not; `size` from Content-Length when known.
 */
export function classify(
  url: string,
  contentType: string | undefined,
  size: number | undefined,
  minFileBytes: number = MIN_FILE_BYTES,
): MediaKind | null {
  if (!/^https?:/i.test(url)) return null;
  if (isStreamPiece(url)) return null;
  const ct = (contentType ?? "").split(";")[0]!.trim().toLowerCase();
  const path = pathOf(url);
  if (HLS_TYPES.includes(ct) || path.endsWith(".m3u8")) return "hls";
  if (DASH_TYPES.includes(ct) || path.endsWith(".mpd")) return "dash";
  // Segments of a stream are not offered on their own.
  if (/\.(ts|m4s|m4f|cmfv|cmfa)$/.test(path) || ct === "video/mp2t" || ct === "video/iso.segment") return null;
  // Byte-range pieces of a progressive file have unknown or partial sizes.
  const isMedia = (ct.startsWith("video/") || ct.startsWith("audio/")) && !ct.includes("mpegurl");
  if (isMedia && size !== undefined && size >= minFileBytes) return "file";
  return null;
}

/**
 * Pieces of adaptive streams that players fetch with byte ranges in the
 * address (YouTube's `videoplayback?range=…`, `&rn=`): never a whole video.
 * The page's own video is offered instead (kind `page`).
 */
export function isStreamPiece(url: string): boolean {
  try {
    const u = new URL(url);
    if (u.hostname.endsWith(".googlevideo.com")) return true;
    // Facebook and Instagram: byte ranges in the address, and tracks without sound.
    if (u.searchParams.has("bytestart") && u.searchParams.has("byteend")) return true;
    if (/\.(fbcdn\.net|cdninstagram\.com)$/.test(u.hostname) && isDashTrack(u.searchParams.get("efg"))) return true;
    if (/^\d+-\d*$/.test(u.searchParams.get("bytes") ?? "")) return true;
    return u.searchParams.has("range") || (u.searchParams.has("rn") && u.searchParams.has("rbuf"));
  } catch {
    return false;
  }
}

/** Facebook describes a file in `efg` (base64 JSON): `vencode_tag` says whether it is one track of a stream. */
function isDashTrack(efg: string | null): boolean {
  try {
    return /dash/i.test(String((JSON.parse(atob(efg ?? "")) as { vencode_tag?: unknown }).vencode_tag));
  } catch {
    return false;
  }
}

/** Content-Length or the total of a Content-Range answer. */
export function sizeFromHeaders(headers: { name: string; value?: string }[] | undefined): number | undefined {
  let len: number | undefined;
  for (const h of headers ?? []) {
    const n = h.name.toLowerCase();
    if (n === "content-range") {
      const m = /\/(\d+)\s*$/.exec(h.value ?? "");
      if (m) return Number(m[1]);
    } else if (n === "content-length" && h.value && /^\d+$/.test(h.value.trim())) {
      len = Number(h.value.trim());
    }
  }
  return len;
}

const TYPE_NAMES: Record<string, string> = {
  "video/mp4": "mp4", "video/webm": "webm", "video/x-matroska": "mkv", "video/mp2t": "ts", "video/x-flv": "flv", "video/quicktime": "mov",
  "video/3gpp": "3gp", "video/x-msvideo": "avi", "video/x-ms-wmv": "wmv", "video/ogg": "ogv", "audio/mpeg": "mp3", "audio/mp4": "m4a",
  "audio/x-m4a": "m4a", "audio/aac": "aac", "audio/ogg": "ogg", "audio/opus": "opus", "audio/webm": "webm", "audio/wav": "wav",
  "audio/x-wav": "wav", "audio/flac": "flac",
};

/** File type of a direct media file: from its address, else from what the server says it is. */
export function fileType(url: string, contentType: string | undefined): string {
  const ext = /\.([a-z0-9]{2,5})$/.exec(pathOf(url))?.[1];
  const known = TYPE_NAMES[(contentType ?? "").split(";")[0]!.trim().toLowerCase()];
  return ext && (Object.values(TYPE_NAMES).includes(ext) || !known) ? ext : (known ?? "");
}

export function headerValue(headers: { name: string; value?: string }[] | undefined, name: string): string | undefined {
  return headers?.find((h) => h.name.toLowerCase() === name)?.value;
}

/** Strip the query of a file URL for de-duplication (stream addresses keep theirs). */
function dedupKey(m: { url: string; kind: MediaKind }): string {
  if (m.kind !== "file") return m.url;
  try {
    const u = new URL(m.url);
    return u.origin + u.pathname;
  } catch {
    return m.url;
  }
}

export const MAX_PER_TAB = 25;

/**
 * Add a detection to a tab's list. Returns the new list, or `null` when the
 * item was already known. Streams sort before files; first seen first.
 */
export function addDetection(list: DetectedMedia[], m: DetectedMedia): DetectedMedia[] | null {
  const key = dedupKey(m);
  if (list.some((x) => dedupKey(x) === key)) return null;
  const next = [...list, m];
  next.sort((a, b) => rank(a.kind) - rank(b.kind) || a.at - b.at);
  return next.slice(0, MAX_PER_TAB);
}

/** The media file a player on the page shows (`src`), if it was detected. */
export function playingFile(list: DetectedMedia[], src: string | undefined): DetectedMedia | undefined {
  if (!src || !/^https?:/i.test(src)) return undefined;
  const key = dedupKey({ url: src, kind: "file" });
  return list.find((m) => m.kind === "file" && dedupKey(m) === key);
}

/** Streams first, then the page's own video, then files. */
function rank(k: MediaKind): number {
  return k === "file" ? 2 : k === "page" ? 1 : 0;
}

/** The item the page panel offers: the page's video, else the first stream (a master playlist is loaded first), else the largest file. */
export function primary(list: DetectedMedia[]): DetectedMedia | undefined {
  const page = list.find((m) => m.kind === "page");
  if (page) return page;
  const streams = list.filter((m) => m.kind !== "file");
  if (streams.length) return streams[0];
  return [...list].sort((a, b) => (b.size ?? 0) - (a.size ?? 0))[0];
}

/**
 * Referer and Origin a Chromium browser sends with a request of the page or
 * frame at `initiator` (its default rule). Chrome shows the real ones only to
 * listeners for which it no longer wakes the extension's sleeping worker.
 */
export function usualHeaders(url: string, type: string, initiator: string | undefined): { referer?: string; origin?: string } | undefined {
  if (!initiator || !/^https?:\/\//.test(initiator)) return undefined;
  let same = false;
  try {
    same = new URL(url).origin === initiator;
  } catch {
    return undefined;
  }
  // From a secure page to an insecure server neither is told.
  const referer = initiator.startsWith("https:") && !url.startsWith("https:") ? undefined : `${initiator}/`;
  return { referer, origin: !same && type === "xmlhttprequest" ? initiator : undefined };
}

/** The same video, as far as its length tells (players round it). */
export function sameLength(a: number | null | undefined, b: number | null | undefined): boolean {
  return !!a && !!b && Number.isFinite(a) && Number.isFinite(b) && Math.abs(a - b) <= Math.max(3, 0.03 * b);
}

export interface ProbedStream {
  id: number;
  info: MediaInfo;
}

const height = (p: ProbedStream) => Math.max(0, ...p.info.variants.map((v) => v.height ?? 0));

/**
 * The stream to offer among those the page loaded: a page may also load
 * advertisements, previews and the playlist of each quality. `sure`: it is as
 * long as the video on screen, and nothing longer was loaded (then the video on
 * screen could be an advertisement before the real one).
 */
export function bestStream(streams: ProbedStream[], seconds?: number): { best?: ProbedStream; sure: boolean } {
  const usable = streams.filter((s) => !s.info.drm && !s.info.live);
  const longest = Math.max(0, ...usable.map((s) => s.info.duration ?? 0));
  const fits = usable.filter((s) => sameLength(s.info.duration, seconds));
  const sure = fits.length > 0 && sameLength(longest, seconds);
  const pool = sure ? fits : usable.filter((s) => !longest || sameLength(s.info.duration, longest));
  const best = [...pool].sort((a, b) => height(b) - height(a) || b.info.variants.length - a.info.variants.length)[0];
  return { best, sure };
}

export interface MenuEntry {
  label: string;
  detail?: string;
  selection: MediaSelection;
}

/** Named in the menu, because some players cannot show these; H.264 plays everywhere. */
function newerCodec(codec: string | null | undefined): string {
  const c = (codec ?? "").toLowerCase();
  return c.startsWith("av01") ? "AV1" : /^vp0?9/.test(c) ? "VP9" : /^(hev|hvc)/.test(c) ? "HEVC" : "";
}

/** What the download menu shows for a probed stream. */
export function menuFor(info: MediaInfo, containers: string | readonly string[] = "mp4", audioEntries = true): { entries: MenuEntry[]; message?: string } {
  if (info.drm) return { entries: [], message: t("mediaDrm") };
  if (info.live) return { entries: [], message: t("mediaLive") };
  const site = info.kind === "site";
  const source = site ? { source: "site" } : {};
  // One row per quality and file type.
  const types = typeof containers === "string" ? [containers] : containers.length ? containers : [""];
  // Streams do not tell their size: worked out from length and data rate.
  const about = (v: MediaInfo["variants"][number]) => (info.duration && v.bandwidth ? `≈ ${formatBytes((v.bandwidth * info.duration) / 8)}` : "");
  const entries: MenuEntry[] = info.variants.flatMap((v) =>
    types.map((container) => ({
      // A site without names for its files: "0", "1".
      label: site ? (/^\d+$/.test(v.label) ? t("mediaVideo") : v.label) : (pictureQuality(v.width, v.height) ?? v.label),
      detail:
        [v.size ? formatBytes(v.size) : about(v) ? about(v) : v.bandwidth ? `${(v.bandwidth / 1_000_000).toFixed(1)} Mbit/s` : "", site ? newerCodec(v.codecs) : ""]
          .filter(Boolean)
          .join(", ") || undefined,
      selection: { video: v.id, container, ...source },
    })),
  );
  // Streams listed once per server look the same: one row is enough.
  const seen = new Set<string>();
  const rows = entries.filter((e) => {
    const key = `${e.label}|${e.detail}|${e.selection.container}`;
    return site || (!seen.has(key) && !!seen.add(key));
  });
  entries.splice(0, entries.length, ...rows);
  if (entries.length === 0)
    for (const container of types)
      entries.push({ label: t("mediaVideo"), detail: types.length > 1 ? container.toUpperCase() : undefined, selection: { container, ...source } });
  if (audioEntries) {
    entries.push({ label: t("mediaAudioOnly"), detail: "M4A", selection: { audio_only: true, container: "m4a", ...source } });
    if (site) entries.push({ label: t("mediaAudioOnly"), detail: "MP3", selection: { audio_only: true, container: "mp3", ...source } });
  }
  const message = info.ffmpeg_available
    ? undefined
    : t("mediaNoFfmpeg");
  return { entries, message };
}

/** Right part of a menu row, after the title: "720p HD · MP4 · 50.0 MB". */
export function rowDetail(entry: MenuEntry, item: { kind: MediaKind; size?: number; type?: string }): string {
  const join = (...parts: (string | undefined)[]) => parts.filter(Boolean).join(" · ");
  const height = /^(\d{3,4})p/.exec(entry.label);
  const quality = height && Number(height[1]) >= 720 ? `${entry.label} HD` : entry.label;
  if (item.kind === "file") return join(height ? quality : undefined, item.type?.toUpperCase(), entry.detail ?? formatBytes(item.size));
  if (entry.selection.audio_only) return join(entry.label, entry.detail);
  const type = (entry.selection.container || "mp4").toUpperCase();
  return join(quality, type, entry.detail === type ? undefined : entry.detail);
}

/** Name of one detection in a list: files by their own name, streams by the title of the page. */
export function itemName(m: DetectedMedia, all: DetectedMedia[], title: string): string {
  if (m.kind === "file" || !title) return displayName(m);
  if (m.kind === "page") return title;
  const streams = all.filter((x) => x.kind === "hls" || x.kind === "dash");
  return streams.length > 1 ? `${title} · ${t("rowStream", String(streams.indexOf(m) + 1))}` : title;
}

/**
 * Title of the video for the menu and the file name. `og` (the page's og:title)
 * is the plain title without the site's extras, but single-page sites leave the
 * one of an earlier video behind: used only if the window title contains it.
 */
export function videoTitle(title: string, og?: string, site?: string): string {
  const tidy = (s: string | undefined) => (s ?? "").replace(/\s+/g, " ").trim();
  const [whole, plain, name] = [tidy(title).replace(/^\(\d+\+?\)\s*/, ""), tidy(og), tidy(site)];
  if (plain.length >= 3 && plain.toLowerCase() !== name.toLowerCase() && whole.includes(plain)) return plain;
  if (name && whole.toLowerCase().endsWith(name.toLowerCase())) {
    const rest = whole.slice(0, -name.length);
    const short = rest.replace(/\s[-|–—·•:]\s*$/, "").trim();
    if (short && short !== rest.trim()) return short;
  }
  return whole;
}

/**
 * The name sites give a picture size (same rule as vdmcore's `quality_of`):
 * upright videos by their shorter side, wide films by the 16:9 picture they
 * fit in (1920×804 is "1080p").
 */
export function pictureQuality(width: number | null | undefined, height: number | null | undefined): string | undefined {
  if (!height || height < 100 || height > 10_000) return undefined;
  if (!width) return `${height}p`;
  const short = Math.min(width, height);
  const full = Math.max(short, Math.floor((Math.max(width, height) * 9) / 16));
  return `${[144, 240, 360, 480, 720, 1080, 1440, 2160, 4320].find((q) => Math.abs(full - q) * 100 <= q * 8) ?? short}p`;
}

/**
 * The page only changed its own address (a tracking value, a closing slash)
 * and still shows the same video: one address has all values of the other,
 * and what was added does not name a video.
 */
export function samePage(a: string, b: string): boolean {
  try {
    const [x, y] = [new URL(a), new URL(b)];
    const path = (u: URL) => u.pathname.replace(/\/+$/, "");
    const route = (u: URL) => (/^#[!/]/.test(u.hash) ? u.hash : "");
    if (x.origin !== y.origin || path(x) !== path(y) || route(x) !== route(y)) return false;
    const within = (p: URL, q: URL) =>
      [...p.searchParams].every(([k, v]) => q.searchParams.getAll(k).includes(v)) &&
      ![...q.searchParams.keys()].some((k) => !p.searchParams.has(k) && /^(v|p|.*id|video.*|clip|ep|episode|play|item)$/i.test(k));
    return within(x, y) || within(y, x);
  } catch {
    return false;
  }
}

/** Of the menus read one by one, the one with the most qualities (a main playlist rather than one of its parts). */
export function richest<T extends { entries: MenuEntry[] }>(menus: T[]): T | undefined {
  const count = (m: T) => m.entries.filter((e) => e.selection.video).length;
  return [...menus].filter((m) => m.entries.length).sort((a, b) => count(b) - count(a))[0];
}

export function formatBytes(n: number | undefined): string {
  if (!n) return "";
  const u = ["B", "KB", "MB", "GB"];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < u.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${u[i]}`;
}

/** File name shown for a detection. */
export function displayName(m: DetectedMedia): string {
  let p = "";
  try {
    p = new URL(m.url).pathname;
  } catch {
    /* keep empty */
  }
  let last = p.split("/").pop() || "";
  try {
    last = decodeURIComponent(last);
  } catch {
    /* keep encoded */
  }
  last = last || m.url;
  if (m.kind === "page") return t("mediaPageVideo");
  return m.kind === "file" ? last : `${m.kind.toUpperCase()} stream (${last})`;
}
