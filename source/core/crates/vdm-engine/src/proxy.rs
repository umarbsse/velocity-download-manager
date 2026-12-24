//! Proxy configuration, including the Windows system proxy (manual settings,
//! automatic detection and PAC scripts via WinHTTP).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::GlobalFree;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl, WinHttpOpen,
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL,
    WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
    WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ProxyConfig {
    /// Direct connections (environment proxies are ignored too).
    #[default]
    None,
    /// Use Windows' proxy settings (Internet Options / Settings → Proxy).
    System,
    /// A specific proxy, e.g. `http://proxy:8080`, `socks5h://proxy:1080`.
    Manual {
        url: String,
        username: Option<String>,
        password: Option<String>,
        bypass: Vec<String>,
    },
}

/// A proxy address from outside (the browser): `scheme://host:port` of a known
/// scheme, without a user name or path. Returns it in normal form.
pub fn valid_address(s: &str) -> Option<String> {
    let s = s.trim();
    let (scheme, rest) = s.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(
        scheme.as_str(),
        "http" | "https" | "socks4" | "socks4a" | "socks5" | "socks5h"
    ) {
        return None;
    }
    let rest = rest.trim_end_matches('/');
    let (host, port) = rest.rsplit_once(':')?;
    let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
    let ok = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        None => {
            !host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_'))
        }
    };
    ok.then(|| format!("{scheme}://{host}:{port}"))
}

/// Does `host` match a bypass entry? Supports `*.example.com`, `example.com`
/// (also subdomains), and `<local>` (names without a dot).
pub fn bypassed(host: &str, bypass: &[String]) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    bypass.iter().any(|raw| {
        let p = raw.trim().to_ascii_lowercase();
        if p.is_empty() {
            return false;
        }
        if p == "<local>" {
            return !h.contains('.');
        }
        if let Some(suffix) = p.strip_prefix("*.") {
            return h.ends_with(&format!(".{suffix}"));
        }
        if p.contains('*') {
            return wildcard(&p, &h);
        }
        h == p || h.ends_with(&format!(".{p}"))
    })
}

/// `*` matches any run of characters (including none).
fn wildcard(pattern: &str, s: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), s.chars().collect());
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] != '*' && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Pick the proxy for `scheme` from a WinHTTP/IE proxy list such as
/// `proxy:8080`, `http=a:1;https=b:2`, or `a:1; b:2`. Returns `scheme://host:port`.
pub fn pick_from_list(list: &str, scheme: &str) -> Option<String> {
    let entries: Vec<&str> = list
        .split([';', ' '])
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .collect();
    let mut generic: Option<&str> = None;
    for e in &entries {
        match e.split_once('=') {
            Some((k, v)) if k.eq_ignore_ascii_case(scheme) => {
                return Some(normalize_entry(v, "http"))
            }
            Some((k, v)) if k.eq_ignore_ascii_case("socks") => {
                if generic.is_none() {
                    return Some(normalize_entry(v, "socks4"));
                }
            }
            Some(_) => {}
            None => {
                if generic.is_none() {
                    generic = Some(e);
                }
            }
        }
    }
    generic.map(|g| normalize_entry(g, "http"))
}

fn normalize_entry(e: &str, default_scheme: &str) -> String {
    if e.contains("://") {
        e.to_owned()
    } else {
        format!("{default_scheme}://{e}")
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// # Safety
/// `p` is null or a NUL-terminated UTF-16 string allocated with GlobalAlloc.
unsafe fn take_wstr(p: *mut u16) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
    GlobalFree(p.cast());
    Some(s)
}

/// Recent lookups: `scheme://host` → (when, proxy).
type ProxyCache = HashMap<String, (Instant, Option<String>)>;

/// Proxy to use for `url` according to the Windows settings, or `None` for direct.
pub fn system_proxy_for(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let scheme = parsed.scheme().to_owned();
    let host = parsed.host_str()?.to_owned();
    static CACHE: Mutex<Option<ProxyCache>> = Mutex::new(None);
    let key = format!("{scheme}://{host}");
    if let Ok(mut g) = CACHE.lock() {
        if let Some((t, v)) = g.get_or_insert_with(HashMap::new).get(&key) {
            if t.elapsed() < Duration::from_secs(60) {
                return v.clone();
            }
        }
    }
    let result = lookup_system(url, &scheme, &host);
    if let Ok(mut g) = CACHE.lock() {
        g.get_or_insert_with(HashMap::new)
            .insert(key, (Instant::now(), result.clone()));
    }
    result
}

fn lookup_system(url: &str, scheme: &str, host: &str) -> Option<String> {
    // SAFETY: WinHTTP fills the struct with GlobalAlloc'd strings we free.
    let (auto_detect, auto_url, manual, bypass) = unsafe {
        let mut cfg: WINHTTP_CURRENT_USER_IE_PROXY_CONFIG = std::mem::zeroed();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut cfg) == 0 {
            return None;
        }
        (
            cfg.fAutoDetect != 0,
            take_wstr(cfg.lpszAutoConfigUrl),
            take_wstr(cfg.lpszProxy),
            take_wstr(cfg.lpszProxyBypass),
        )
    };
    if auto_detect || auto_url.is_some() {
        if let Some(list) = autoproxy(url, auto_url.as_deref(), auto_detect) {
            // PAC result: semicolon list; empty means DIRECT.
            return pick_from_list(&list, scheme);
        }
    }
    let manual = manual?;
    let bypass: Vec<String> = bypass
        .unwrap_or_default()
        .split([';', ' '])
        .map(str::to_owned)
        .collect();
    if bypassed(host, &bypass) {
        return None;
    }
    pick_from_list(&manual, scheme)
}

fn autoproxy(url: &str, config_url: Option<&str>, detect: bool) -> Option<String> {
    let agent = wide("VelocityDM");
    let target = wide(url);
    let cfg_url = config_url.map(wide);
    // SAFETY: session handle closed below; strings outlive the calls.
    unsafe {
        let session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let mut opts: WINHTTP_AUTOPROXY_OPTIONS = std::mem::zeroed();
        if let Some(u) = &cfg_url {
            opts.dwFlags |= WINHTTP_AUTOPROXY_CONFIG_URL;
            opts.lpszAutoConfigUrl = u.as_ptr();
        }
        if detect {
            opts.dwFlags |= WINHTTP_AUTOPROXY_AUTO_DETECT;
            opts.dwAutoDetectFlags = WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
        }
        opts.fAutoLogonIfChallenged = 1;
        let mut info: WINHTTP_PROXY_INFO = std::mem::zeroed();
        let ok = WinHttpGetProxyForUrl(session, target.as_ptr(), &mut opts, &mut info);
        WinHttpCloseHandle(session);
        if ok == 0 {
            return None;
        }
        let proxy = take_wstr(info.lpszProxy);
        let _ = take_wstr(info.lpszProxyBypass);
        Some(proxy.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_from_the_browser() {
        let ok = |s: &str| valid_address(s);
        assert_eq!(
            ok("SOCKS5h://127.0.0.1:1080").as_deref(),
            Some("socks5h://127.0.0.1:1080")
        );
        assert_eq!(
            ok("https://p.example.test:443/").as_deref(),
            Some("https://p.example.test:443")
        );
        assert_eq!(ok("http://[::1]:80").as_deref(), Some("http://[::1]:80"));
        for bad in [
            "",
            "p:80",
            "file://x:1",
            "http://user:pw@p:80",
            "http://p",
            "http://p:0",
            "http://p:99999",
            "http://p/x:80",
            "http://a b:80",
            "http://[zz]:80",
            "http://p\r\n:80",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
    }

    #[test]
    fn proxy_list_parsing() {
        assert_eq!(
            pick_from_list("proxy:8080", "https").as_deref(),
            Some("http://proxy:8080")
        );
        assert_eq!(
            pick_from_list("http=a:1;https=b:2", "https").as_deref(),
            Some("http://b:2")
        );
        assert_eq!(pick_from_list("http=a:1;https=b:2", "ftp"), None);
        assert_eq!(
            pick_from_list("a:1; b:2", "http").as_deref(),
            Some("http://a:1")
        );
        assert_eq!(
            pick_from_list("socks=s:1080", "https").as_deref(),
            Some("socks4://s:1080")
        );
        assert_eq!(pick_from_list("", "http"), None);
    }

    #[test]
    fn bypass_rules() {
        let b: Vec<String> = ["<local>", "*.corp.test", "intranet.test", "10.*"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert!(bypassed("server", &b));
        assert!(bypassed("a.corp.test", &b));
        assert!(!bypassed("corp.test", &b));
        assert!(bypassed("intranet.test", &b));
        assert!(bypassed("www.intranet.test", &b));
        assert!(bypassed("10.1.2.3", &b));
        assert!(!bypassed("example.com", &b));
        assert!(wildcard("a*b*c", "axxbyyc"));
        assert!(!wildcard("a*b", "axxc"));
        assert!(wildcard("*", ""));
    }

    #[test]
    fn system_lookup_does_not_fail() {
        // Whatever this machine's settings are, the lookup must return without error.
        let _ = system_proxy_for("https://example.com/file.zip");
    }
}
