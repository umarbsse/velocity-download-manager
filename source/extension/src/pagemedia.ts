// Qualities of the video that is open in the tab, read from the site's own
// player (YouTube, Facebook), so the menu does not wait for the page to be read
// a second time. `readPlayer` runs inside the page, when the user opens the menu;
// everything it returns is untrusted and is rebuilt field by field here.
// vdmcore checks the result again (same rules as for yt-dlp's answers).

export interface PageMedia {
  /** Address of this one video (a feed shows many). */
  url: string;
  /** JSON shaped like yt-dlp's, for vdmcore. */
  json: string;
}

/** Sites whose player can be read. */
export function readableSite(url: string): "youtube" | "facebook" | null {
  let host = "";
  try {
    const u = new URL(url);
    if (u.protocol !== "https:") return null;
    host = u.hostname;
  } catch {
    return null;
  }
  if (/(^|\.)youtube(-nocookie)?\.com$/.test(host)) return "youtube";
  if (host === "facebook.com" || host.endsWith(".facebook.com")) return "facebook";
  return null;
}

/** Runs in the page (its own JavaScript world): must not use anything from outside the function. */
export function readPlayer(site: "youtube" | "facebook"): unknown {
  const any = (x: unknown) => x as Record<string, any>;
  if (site === "youtube") {
    const id = new URLSearchParams(location.search).get("v") ?? /^\/(?:shorts|embed|live)\/([\w-]+)/.exec(location.pathname)?.[1];
    if (!id) return null;
    const answers: unknown[] = [];
    for (const p of ["movie_player", "shorts-player"]) {
      try {
        answers.push(any(document.getElementById(p)).getPlayerResponse());
      } catch {
        /* this page has no such player */
      }
    }
    answers.push(any(window)["ytInitialPlayerResponse"]);
    const r = answers.map(any).find((a) => a?.videoDetails?.videoId === id);
    if (!r) return null;
    return {
      title: r.videoDetails.title,
      seconds: r.videoDetails.lengthSeconds,
      live: r.videoDetails.isLive === true || r.videoDetails.isUpcoming === true,
      formats: (r.streamingData?.adaptiveFormats ?? []).slice(0, 300).map((f: Record<string, any>) => ({
        itag: f.itag,
        type: f.mimeType,
        width: f.width,
        height: f.height,
        fps: f.fps,
        bitrate: f.averageBitrate ?? f.bitrate,
        size: f.contentLength,
        drm: Array.isArray(f.drmFamilies) && f.drmFamilies.length > 0,
        original: f.audioTrack ? f.audioTrack.audioIsDefault === true : true,
        drc: f.isDrc === true,
      })),
    };
  }
  // Facebook: the largest video on screen; its player component holds the DASH manifest.
  let best: HTMLVideoElement | undefined;
  let area = 0;
  for (const v of Array.from(document.querySelectorAll("video"))) {
    const r = v.getBoundingClientRect();
    const seen = Math.max(0, Math.min(r.right, innerWidth) - Math.max(r.left, 0)) * Math.max(0, Math.min(r.bottom, innerHeight) - Math.max(r.top, 0));
    if (seen > area) {
      best = v;
      area = seen;
    }
  }
  if (!best) return null;
  const key = Object.keys(best).find((k) => k.startsWith("__reactFiber"));
  let node = key ? any(best)[key] : undefined;
  const out: Record<string, unknown> = { title: document.title };
  for (let i = 0; i < 80 && node; i++, node = node.return) {
    const p = node.memoizedProps;
    if (!p || typeof p !== "object") continue;
    if (!out.manifest && typeof p.manifest === "string") out.manifest = p.manifest;
    const meta = p.coreVideoPlayerMetaData;
    if (meta && !out.id) {
      out.id = String(meta.videoFBID ?? "");
      out.live = meta.isLiveStreaming === true;
    }
    if (Array.isArray(p.implementations)) {
      for (const x of p.implementations) {
        const d = x?.data;
        if (!out.manifest && typeof d?.manifest === "string") out.manifest = d.manifest;
        if (typeof d?.hdSrc === "string") out.hd ??= d.hdSrc;
        if (typeof d?.sdSrc === "string") out.sd ??= d.sdSrc;
      }
    }
  }
  if (typeof out.manifest !== "string" || out.manifest.length > 2_000_000) delete out.manifest;
  return out;
}

type Raw = Record<string, unknown>;
const isObject = (x: unknown): x is Raw => typeof x === "object" && x !== null;
const num = (x: unknown): number | undefined => {
  const n = typeof x === "string" ? Number(x) : x;
  return typeof n === "number" && Number.isFinite(n) && n > 0 ? n : undefined;
};
const str = (x: unknown, max: number): string | undefined => (typeof x === "string" && x.length > 0 && x.length <= max ? x : undefined);

/** `video/mp4; codecs="avc1.64002a"` */
function codecOf(type: string): { kind: string; ext: string; codec: string } | null {
  const m = /^(video|audio)\/(mp4|webm)\s*;\s*codecs="?([\w.,\s-]{1,100})"?$/.exec(type);
  return m ? { kind: m[1]!, ext: m[1] === "audio" && m[2] === "mp4" ? "m4a" : m[2]!, codec: m[3]!.trim() } : null;
}

/** YouTube: qualities and sizes only; vdmcore reads the addresses while the user chooses. */
export function youtubeMedia(raw: unknown, pageUrl: string): PageMedia | null {
  if (!isObject(raw) || !Array.isArray(raw.formats)) return null;
  const formats = [];
  for (const f of raw.formats.slice(0, 300) as unknown[]) {
    if (!isObject(f)) continue;
    const c = codecOf(str(f.type, 200) ?? "");
    const itag = num(f.itag);
    if (!c || !itag) continue;
    const kbit = (num(f.bitrate) ?? 0) / 1000 || undefined;
    formats.push({
      format_id: `${itag}${f.drc === true ? "-drc" : ""}`,
      url: pageUrl,
      ext: c.ext,
      vcodec: c.kind === "video" ? c.codec : "none",
      acodec: c.kind === "audio" ? c.codec : "none",
      width: num(f.width),
      height: num(f.height),
      fps: num(f.fps),
      tbr: kbit,
      filesize: num(f.size),
      has_drm: f.drm === true,
      language_preference: f.original === false ? -1 : 10,
    });
  }
  if (!formats.some((f) => f.vcodec !== "none")) return null;
  const json = JSON.stringify({
    listing: true,
    title: str(raw.title, 1000),
    extractor_key: "Youtube",
    duration: num(raw.seconds),
    is_live: raw.live === true,
    formats,
  });
  return { url: pageUrl, json };
}

const unescapeXml = (s: string) =>
  s.replace(/&(amp|lt|gt|quot|apos);/g, (_, n: string) => ({ amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" })[n]!);

/** Only Facebook's own video servers; anything else in the page is ignored. */
export function facebookFile(url: unknown): string | undefined {
  try {
    const u = new URL(str(url, 16_000) ?? "");
    if (u.protocol !== "https:" || !u.hostname.endsWith(".fbcdn.net")) return undefined;
    // The whole file, never the piece a player asked for.
    u.searchParams.delete("bytestart");
    u.searchParams.delete("byteend");
    return u.href;
  } catch {
    return undefined;
  }
}

function attribute(tag: string, name: string): string | undefined {
  const m = new RegExp(`\\s${name}="([^"]*)"`).exec(tag);
  return m ? unescapeXml(m[1]!) : undefined;
}

/** "PT0H0M44.478S" in seconds. */
export function isoSeconds(text: string | undefined): number | undefined {
  const m = /^PT(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?$/.exec(text ?? "");
  return m ? num(Number(m[1] ?? 0) * 3600 + Number(m[2] ?? 0) * 60 + Number(m[3] ?? 0)) : undefined;
}

/** Title for the file name: the page's, without counters and the site's name. */
export function facebookTitle(title: unknown, id: string): string {
  const s = (str(title, 2000) ?? "")
    .replace(/^\(\d+\+?\)\s*/, "")
    .replace(/\s*\|\s*Facebook\s*$/i, "")
    .replace(/https?:\/\/\S+/g, "")
    .replace(/\s+/g, " ")
    .trim();
  return !s || /^(facebook( video)?|watch|video|reels?)$/i.test(s) ? `Facebook video ${id}` : s.slice(0, 200);
}

/** Facebook: every quality with its address, and the sound that belongs to it. */
export function facebookMedia(raw: unknown, pageUrl: string): PageMedia | null {
  if (!isObject(raw)) return null;
  const id = str(raw.id, 30);
  if (!id || !/^\d+$/.test(id)) return null;
  const formats: Raw[] = [];
  for (const q of ["sd", "hd"] as const) {
    const url = facebookFile(raw[q]);
    if (url) formats.push({ format_id: q, url, ext: "mp4", video_ext: "mp4" });
  }
  const xml = str(raw.manifest, 2_000_000) ?? "";
  // Each <Representation> is one whole file (SegmentBase), video or sound.
  const parts = /<Representation(\s[^>]*)>([\s\S]*?)<\/Representation>/g;
  for (let m = parts.exec(xml); m && formats.length < 200; m = parts.exec(xml)) {
    const [, tag, body] = m as unknown as [string, string, string];
    const url = facebookFile(unescapeXml(/<BaseURL>([^<]+)<\/BaseURL>/.exec(body)?.[1]?.trim() ?? ""));
    const type = attribute(tag, "mimeType") ?? "";
    const c = codecOf(`${type}; codecs="${attribute(tag, "codecs") ?? ""}"`);
    const fid = attribute(tag, "id");
    if (!url || !c || !fid || !/^[\w-]{1,90}$/.test(fid) || /<SegmentTemplate|<SegmentList/.test(body)) continue;
    formats.push({
      format_id: fid,
      url,
      ext: c.ext,
      vcodec: c.kind === "video" ? c.codec : "none",
      acodec: c.kind === "audio" ? c.codec : "none",
      width: num(attribute(tag, "width")),
      height: num(attribute(tag, "height")),
      tbr: (num(attribute(tag, "bandwidth")) ?? 0) / 1000 || undefined,
      filesize: num(attribute(tag, "FBContentLength")),
      has_drm: /<ContentProtection/.test(body),
    });
  }
  const live = raw.live === true || /<MPD[^>]*\stype="dynamic"/.test(xml);
  if (!live && !formats.some((f) => f.vcodec !== "none")) return null;
  const json = JSON.stringify({
    title: facebookTitle(raw.title, id),
    extractor_key: "Facebook",
    duration: isoSeconds(attribute(/<MPD(\s[^>]*)>/.exec(xml)?.[1] ?? "", "mediaPresentationDuration")),
    is_live: live,
    formats,
  });
  return { url: new URL(`/watch/?v=${id}`, pageUrl).href, json };
}

/**
 * Vimeo: address of the page with this video's player, whose settings name the
 * stream; undefined when `url` shows no Vimeo video. Built from the page's own address.
 */
export function vimeoPlayer(url: string): string | undefined {
  try {
    const u = new URL(url);
    if (u.protocol !== "https:") return undefined;
    if (u.hostname === "player.vimeo.com" && /^\/video\/\d+/.test(u.pathname)) return u.href;
    if (!/^(www\.)?vimeo\.com$/.test(u.hostname)) return undefined;
    // /123456, /123456/privatehash, /channels/name/123456, /album/1/video/123456
    const m = /^\/(?:.*\/)?(\d{5,12})(?:\/([0-9a-f]{8,12}))?\/?$/.exec(u.pathname);
    if (!m) return undefined;
    const player = new URL(`https://player.${u.hostname.replace(/^www\./, "")}/video/${m[1]}`);
    const hash = m[2] ?? u.searchParams.get("h");
    if (hash && /^[0-9a-f]{8,12}$/.test(hash)) player.searchParams.set("h", hash);
    return player.href;
  } catch {
    return undefined;
  }
}

/** The JSON object that follows `name` in a page's text. */
export function objectAfter(text: string, name: string): unknown {
  const at = text.indexOf(name);
  const start = at < 0 ? -1 : text.indexOf("{", at);
  if (start < 0) return undefined;
  let depth = 0;
  let quoted = false;
  for (let i = start; i < text.length; i++) {
    const c = text[i];
    if (quoted) {
      if (c === "\\") i++;
      else if (c === '"') quoted = false;
    } else if (c === '"') quoted = true;
    else if (c === "{") depth++;
    else if (c === "}" && --depth === 0) {
      try {
        return JSON.parse(text.slice(start, i + 1));
      } catch {
        return undefined;
      }
    }
  }
  return undefined;
}

/** The HLS addresses in the settings of Vimeo's player, one per server, the preferred first: only Vimeo's own video servers. */
export function vimeoStreams(config: unknown): string[] {
  const get = (x: unknown, k: string) => (isObject(x) ? x[k] : undefined);
  const hls = get(get(get(config, "request"), "files"), "hls");
  const cdns = get(hls, "cdns");
  const out: string[] = [];
  if (!isObject(cdns)) return out;
  for (const cdn of [cdns[String(get(hls, "default_cdn"))], ...Object.values(cdns)]) {
    for (const k of ["avc_url", "url"]) {
      try {
        const u = new URL(str(get(cdn, k), 16_000) ?? "");
        if (u.protocol === "https:" && u.hostname.endsWith(".vimeocdn.com")) {
          if (!out.includes(u.href)) out.push(u.href);
          break;
        }
      } catch {
        /* the next one */
      }
    }
  }
  return out.slice(0, 4);
}

export function pageMedia(site: "youtube" | "facebook", raw: unknown, pageUrl: string): PageMedia | null {
  return site === "youtube" ? youtubeMedia(raw, pageUrl) : facebookMedia(raw, pageUrl);
}
