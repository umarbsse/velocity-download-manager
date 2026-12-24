// The proxy another extension (a VPN, for example) set for the browser, so that
// Velocity can download over the same connection. Pure helpers, tested in Node.

/** chrome.proxy.ProxyServer */
interface Server {
  scheme?: string;
  host: string;
  port?: number;
}

/** chrome.proxy.ProxyConfig, the parts used here. */
export interface ProxyValue {
  mode: string;
  rules?: {
    singleProxy?: Server;
    proxyForHttp?: Server;
    proxyForHttps?: Server;
    proxyForFtp?: Server;
    fallbackProxy?: Server;
    bypassList?: string[];
  };
  pacScript?: { data?: string };
}

/** Firefox's webRequest `details.proxyInfo`. */
export interface FirefoxProxyInfo {
  type: string;
  host: string;
  port: number;
  proxyDNS?: boolean;
}

const DEFAULT_PORT: Record<string, number> = { http: 80, https: 443, socks4: 1080, socks5: 1080 };

function address(scheme: string, host: string, port: number | undefined): string | undefined {
  const s = scheme.toLowerCase();
  if (!(s in DEFAULT_PORT)) return undefined; // "quic", for example
  const p = port || DEFAULT_PORT[s]!;
  if (p > 65535 || !/^[a-z0-9.-]+$|^\[[0-9a-f:.]+\]$/i.test(host)) return undefined;
  // The browser lets a SOCKS 5 proxy look names up; so does "socks5h".
  return `${s === "socks5" ? "socks5h" : s}://${host}:${p}`;
}

/** One entry of a proxy bypass list: "*.site.test", ".site.test", "host:port", "<local>". */
function bypassed(url: URL, pattern: string): boolean {
  const p = pattern.trim().toLowerCase();
  const host = url.hostname.toLowerCase();
  if (p === "<local>") return !host.includes(".");
  const m = /^(?:([a-z]+):\/\/)?(.+?)(?::(\d+))?$/.exec(p);
  if (!m || (m[1] && `${m[1]}:` !== url.protocol)) return false;
  if (m[3] && m[3] !== (url.port || (url.protocol === "https:" ? "443" : "80"))) return false;
  const h = m[2]!.startsWith(".") ? `*${m[2]}` : m[2]!;
  const re = h.split("*").map((x) => x.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*");
  return new RegExp(`^${re}$`).test(host);
}

/** Chromium: the proxy for `url`, when the settings name exactly one. */
export function proxyFromSettings(v: ProxyValue | undefined, url: string): string | undefined {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return undefined;
  }
  if (v?.mode === "fixed_servers" && v.rules) {
    const r = v.rules;
    if ((r.bypassList ?? []).some((p) => bypassed(u, p))) return undefined;
    const own = u.protocol === "https:" ? r.proxyForHttps : u.protocol === "ftp:" ? r.proxyForFtp : r.proxyForHttp;
    const s = r.singleProxy ?? own ?? r.fallbackProxy;
    return s && address(s.scheme ?? "http", s.host, s.port);
  }
  if (v?.mode === "pac_script") {
    // A script is not run here. Usual VPN scripts name one server; with more
    // than one it is not known which is meant, so none is used.
    const found = new Set<string>();
    for (const m of (v.pacScript?.data ?? "").matchAll(/\b(PROXY|HTTPS?|SOCKS[45]?)\s+([a-z0-9.-]+):(\d{1,5})\b/gi)) {
      const kind = m[1]!.toUpperCase();
      const scheme = kind === "PROXY" ? "http" : kind === "SOCKS" ? "socks4" : kind.toLowerCase();
      const a = address(scheme, m[2]!, Number(m[3]));
      if (a) found.add(a);
    }
    return found.size === 1 ? [...found][0] : undefined;
  }
  return undefined;
}

/** Firefox: the proxy a request went through. */
export function proxyFromRequest(p: FirefoxProxyInfo | null | undefined): string | undefined {
  if (!p || p.type === "direct") return undefined;
  if (p.type === "socks" && p.proxyDNS === false) return address("socks5", p.host, p.port)?.replace("socks5h", "socks5");
  return address(p.type === "socks" ? "socks5" : p.type, p.host, p.port);
}
