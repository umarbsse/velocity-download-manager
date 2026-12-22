// Decides whether a browser download should be handed to Velocity.
// Pure logic, no browser APIs, so it is unit-tested under Node.

export interface InterceptionSettings {
  enabled: boolean;
  /** File extensions to capture, lower-case, no dot. `*` and `?` wildcards allowed (e.g. `r0?`). */
  extensions: string[];
  /** Hosts whose downloads are never captured. `example.com` also matches subdomains; `*` is a wildcard. */
  excludedSites: string[];
  /** If non-empty, only these hosts are captured. */
  includedSites: string[];
  /** Skip files known to be smaller than this (bytes). 0 = no minimum. */
  minSizeBytes: number;
}

export interface DownloadCandidate {
  url: string;
  /** URL after redirects, if the browser knows it. */
  finalUrl?: string;
  /** Suggested filename from the browser (may be a full path on some browsers). */
  filename?: string;
  mime?: string;
  /** Size in bytes, or -1/undefined when unknown. */
  fileSize?: number;
  /** Page the download was started from. */
  pageUrl?: string;
  /** User held the bypass modifier key (e.g. Alt) or chose "download with browser". */
  bypass?: boolean;
}

export type Decision =
  | { intercept: true; extension: string }
  | { intercept: false; reason: string };

export const DEFAULT_EXTENSIONS: readonly string[] = [
  // archives & disk images
  "7z", "ace", "arj", "bz2", "cab", "gz", "gzip", "img", "iso", "lzh", "lzma", "r0?", "r1?", "rar",
  "tar", "tgz", "txz", "xz", "z", "zip", "zst",
  // programs & packages
  "apk", "appx", "appxbundle", "bin", "deb", "dmg", "exe", "msi", "msix", "msixbundle", "msu", "pkg", "rpm",
  // audio
  "aac", "aif", "aiff", "ape", "flac", "m4a", "mp3", "mpa", "ogg", "opus", "ra", "wav", "wma",
  // video
  "3g2", "3gp", "asf", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpe", "mpeg", "mpg", "ogv",
  "qt", "rm", "rmvb", "ts", "webm", "wmv",
  // documents
  "pdf", "pps", "ppt", "pptx", "doc", "docx", "xls", "xlsx", "epub", "djvu", "tif", "tiff",
];

/** Fallback extension guesses when neither the filename nor URL has one. */
const MIME_EXTENSIONS: Record<string, string> = {
  "application/zip": "zip",
  "application/x-zip-compressed": "zip",
  "application/x-7z-compressed": "7z",
  "application/vnd.rar": "rar",
  "application/x-rar-compressed": "rar",
  "application/gzip": "gz",
  "application/x-msdownload": "exe",
  "application/x-msi": "msi",
  "application/x-iso9660-image": "iso",
  "application/pdf": "pdf",
  "audio/mpeg": "mp3",
  "audio/mp4": "m4a",
  "video/mp4": "mp4",
  "video/webm": "webm",
  "video/x-matroska": "mkv",
};

const CAPTURABLE_SCHEMES = new Set(["http:", "https:", "ftp:"]);

function globToRegExp(glob: string): RegExp {
  const escaped = glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*").replace(/\?/g, ".");
  return new RegExp(`^${escaped}$`, "i");
}

/** An entry with a path ("example.com/files/") stands for addresses, not for the whole site. */
function isAddress(pattern: string): boolean {
  return /^(\w+:\/\/)?[^/]+\/./.test(pattern.trim());
}

/** Address matching for the exclude list: everything below the given address, or a pattern with wildcards. */
export function addressMatches(url: string, pattern: string): boolean {
  if (!isAddress(pattern)) return false;
  const strip = (x: string) => x.trim().toLowerCase().replace(/^\w+:\/\//, "").replace(/^www\./, "");
  const u = strip(url);
  const p = strip(pattern);
  if (p.includes("*")) return new RegExp(`^${p.replace(/[.+^${}()|[\]\\?]/g, "\\$&").replace(/\*/g, ".*")}`).test(u);
  // "/files" covers "/files", "/files/a.zip" and "/files?x", not "/files2".
  return u.startsWith(p) && (p.endsWith("/") || u.length === p.length || /[/?#]/.test(u[p.length]!));
}

/** Host matching for include/exclude lists. */
export function hostMatches(host: string, pattern: string): boolean {
  const h = host.toLowerCase().replace(/\.$/, "");
  const p = pattern.trim().toLowerCase().replace(/^\w+:\/\//, "").replace(/\/.*$/, "").replace(/\.$/, "");
  if (!p) return false;
  if (p.includes("*") || p.includes("?")) return globToRegExp(p).test(h);
  return h === p || h.endsWith(`.${p}`);
}

function hostOf(url: string | undefined): string | undefined {
  if (!url) return undefined;
  try {
    return new URL(url).hostname;
  } catch {
    return undefined;
  }
}

/** Extension (lower-case, no dot) of the last path segment, or "" if none. */
export function extensionOf(nameOrPath: string): string {
  const last = nameOrPath.split(/[\\/]/).pop() ?? "";
  const dot = last.lastIndexOf(".");
  if (dot <= 0 || dot === last.length - 1) return "";
  return last.slice(dot + 1).toLowerCase();
}

function urlExtension(url: string | undefined): string {
  if (!url) return "";
  try {
    return extensionOf(decodeURIComponent(new URL(url).pathname));
  } catch {
    return "";
  }
}

export function decide(c: DownloadCandidate, s: InterceptionSettings): Decision {
  if (!s.enabled) return { intercept: false, reason: "interception disabled" };
  if (c.bypass) return { intercept: false, reason: "bypass requested" };

  const effectiveUrl = c.finalUrl || c.url;
  let scheme: string;
  try {
    scheme = new URL(effectiveUrl).protocol;
  } catch {
    return { intercept: false, reason: "invalid URL" };
  }
  if (!CAPTURABLE_SCHEMES.has(scheme)) {
    return { intercept: false, reason: `unsupported scheme ${scheme}` };
  }

  const hosts = [hostOf(effectiveUrl), hostOf(c.url), hostOf(c.pageUrl)].filter(
    (h): h is string => !!h,
  );
  if (hosts.some((h) => s.excludedSites.some((p) => !isAddress(p) && hostMatches(h, p)))) {
    return { intercept: false, reason: "site excluded" };
  }
  const addresses = [effectiveUrl, c.url, c.pageUrl].filter((u): u is string => !!u);
  if (addresses.some((u) => s.excludedSites.some((p) => addressMatches(u, p)))) {
    return { intercept: false, reason: "address excluded" };
  }
  if (s.includedSites.length > 0 && !hosts.some((h) => s.includedSites.some((p) => hostMatches(h, p)))) {
    return { intercept: false, reason: "site not in include list" };
  }

  if (s.minSizeBytes > 0 && c.fileSize !== undefined && c.fileSize >= 0 && c.fileSize < s.minSizeBytes) {
    return { intercept: false, reason: "smaller than minimum size" };
  }

  const mime = c.mime?.split(";")[0]?.trim().toLowerCase() ?? "";
  const ext =
    (c.filename ? extensionOf(c.filename) : "") ||
    urlExtension(effectiveUrl) ||
    urlExtension(c.url) ||
    MIME_EXTENSIONS[mime] ||
    "";
  if (!ext) return { intercept: false, reason: "unknown file type" };

  const matched = s.extensions.some((e) => globToRegExp(e.replace(/^\./, "")).test(ext));
  return matched ? { intercept: true, extension: ext } : { intercept: false, reason: `extension .${ext} not captured` };
}
