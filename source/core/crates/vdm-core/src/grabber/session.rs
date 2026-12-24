//! Sign-ins on a site's own login page: the cookies the user's sign-in window
//! collected, held in memory only, and which of them a request gets.

use url::Url;
use vdm_proto::SiteCookie;

/// More than any site sets; protects vdmcore from a runaway list.
pub const MAX_COOKIES: usize = 500;
const MAX_HEADER: usize = 16 * 1024;

/// Keep only cookies that can be sent safely in a header.
pub fn clean(cookies: Vec<SiteCookie>) -> Vec<SiteCookie> {
    let bad = |s: &str| s.chars().any(|c| c.is_control() || c == ';');
    cookies
        .into_iter()
        .filter(|c| {
            !c.name.is_empty()
                && !bad(&c.name)
                && !c.name.contains('=')
                && !bad(&c.value)
                && c.name.len() + c.value.len() <= 8192
                && !c.domain.trim_matches('.').is_empty()
        })
        .take(MAX_COOKIES)
        .collect()
}

fn domain_matches(host: &str, domain: &str) -> bool {
    let domain = domain.to_ascii_lowercase();
    match domain.strip_prefix('.') {
        Some(d) => host == d || host.ends_with(&format!(".{d}")),
        None => host == domain,
    }
}

fn path_matches(path: &str, of: &str) -> bool {
    let of = if of.starts_with('/') { of } else { "/" };
    path == of || (path.starts_with(of) && (of.ends_with('/') || path[of.len()..].starts_with('/')))
}

/// `Cookie:` value for a request to `u`; `None` when no cookie belongs to it.
pub fn cookie_header(u: &Url, cookies: &[SiteCookie], now: i64) -> Option<String> {
    let host = u.host_str()?.to_ascii_lowercase();
    let mut fit: Vec<&SiteCookie> = cookies
        .iter()
        .filter(|c| {
            domain_matches(&host, &c.domain)
                && path_matches(u.path(), &c.path)
                && (!c.secure || u.scheme() == "https")
                && c.expires.is_none_or(|t| t > now)
        })
        .collect();
    // More specific paths first, as browsers do.
    fit.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    let mut out = String::new();
    for c in fit {
        if out.len() + c.name.len() + c.value.len() + 3 > MAX_HEADER {
            break;
        }
        if !out.is_empty() {
            out.push_str("; ");
        }
        out.push_str(&c.name);
        out.push('=');
        out.push_str(&c.value);
    }
    (!out.is_empty()).then_some(out)
}

/// Addresses that end a session: never visited while signed in, or the first
/// "Log out" link would undo the sign-in.
pub fn ends_session(u: &Url) -> bool {
    let mut text = u.path().to_ascii_lowercase();
    if let Some(q) = u.query() {
        text.push('?');
        text.push_str(&q.to_ascii_lowercase());
    }
    text.split(['/', '?', '&', '=', '.', ';'])
        .map(|w| w.replace(['-', '_'], ""))
        .any(|w| {
            matches!(
                w.as_str(),
                "logout" | "logoff" | "signout" | "signoff" | "userlogout" | "dologout"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str, domain: &str, path: &str) -> SiteCookie {
        SiteCookie {
            name: name.into(),
            value: "v".into(),
            domain: domain.into(),
            path: path.into(),
            ..Default::default()
        }
    }

    fn header(url: &str, list: &[SiteCookie]) -> Option<String> {
        cookie_header(&Url::parse(url).unwrap(), list, 1000)
    }

    #[test]
    fn cookies_go_only_where_they_belong() {
        let mut secure = c("sec", ".x.test", "/");
        secure.secure = true;
        let mut old = c("old", "x.test", "/");
        old.expires = Some(999);
        let list = [
            c("host", "x.test", "/"),
            c("wide", ".x.test", "/"),
            c("deep", "x.test", "/a"),
            secure,
            old,
        ];
        assert_eq!(header("http://x.test/", &list).unwrap(), "host=v; wide=v");
        assert_eq!(
            header("https://x.test/a/b", &list).unwrap(),
            "deep=v; host=v; wide=v; sec=v"
        );
        assert_eq!(header("http://sub.x.test/ab", &list).unwrap(), "wide=v");
        assert_eq!(header("http://x.test/ab", &list).unwrap(), "host=v; wide=v");
        assert_eq!(header("http://notx.test/", &list), None);
        assert_eq!(header("http://x.test.evil.test/", &list), None);
    }

    #[test]
    fn unsafe_cookies_are_dropped() {
        let mut bad = c("a", "x.test", "/");
        bad.value = "1\r\nX: y".into();
        let mut two = c("b", "x.test", "/");
        two.value = "1; c=2".into();
        let list = clean(vec![bad, two, c("", "x.test", "/"), c("ok", "x.test", "/")]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "ok");
        assert!(
            !format!("{:?}", list[0]).contains("v\""),
            "value not logged"
        );
    }

    #[test]
    fn sign_out_links() {
        let e = |s: &str| ends_session(&Url::parse(s).unwrap());
        assert!(e("https://x.test/logout"));
        assert!(e("https://x.test/account/log-out.php?next=/"));
        assert!(e("https://x.test/index.php?action=logout"));
        assert!(e("https://x.test/users/sign_out"));
        assert!(!e("https://x.test/logout-guide.html"));
        assert!(!e("https://x.test/blog/out"));
    }
}
