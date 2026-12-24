// File sizes for the "Download all links" page: asked from the server with
// HEAD requests (headers only), a few at a time.
import { urlExt, type PageLink } from "./logic.ts";

const PAGE_TYPES = new Set(["", "html", "htm", "xhtml", "php", "asp", "aspx", "jsp", "cgi", "do", "com", "org", "net"]);

/** Links that look like files are asked without a click; pages only on request. */
export function looksLikeFile(l: PageLink): boolean {
  return /^https?:/i.test(l.url) && (l.kind !== "link" || !PAGE_TYPES.has(urlExt(l.url)));
}

/** The file size an answer states, if it does. */
export function sizeOf(r: { ok: boolean; headers: { get(name: string): string | null } }): number | undefined {
  const len = r.headers.get("content-length")?.trim() ?? "";
  // With compression the length is that of the compressed answer.
  if (!r.ok || !/^\d{1,16}$/.test(len) || !/^(identity)?$/i.test(r.headers.get("content-encoding") ?? "")) return undefined;
  return Number(len);
}

type Fetch = (url: string, init: RequestInit) => Promise<{ ok: boolean; headers: { get(name: string): string | null } }>;

/** Ask for the sizes of `urls`; `done` gets each answer (undefined = not known). */
export async function readSizes(
  urls: string[],
  done: (url: string, size: number | undefined) => void,
  get: Fetch = (u, i) => fetch(u, i),
  parallel = 6,
  timeoutMs = 10_000,
): Promise<void> {
  const queue = [...urls];
  const work = async () => {
    for (let url = queue.shift(); url !== undefined; url = queue.shift()) {
      let size: number | undefined;
      try {
        size = sizeOf(await get(url, { method: "HEAD", credentials: "include", cache: "no-store", signal: AbortSignal.timeout(timeoutMs) }));
      } catch {
        /* not reachable: size unknown */
      }
      done(url, size);
    }
  };
  await Promise.all(Array.from({ length: Math.min(parallel, urls.length) }, work));
}
