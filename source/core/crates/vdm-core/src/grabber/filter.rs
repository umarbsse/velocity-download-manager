//! Address filters, crawl scope and local file paths for the site grabber.

use percent_encoding::percent_decode_str;
use regex::Regex;
use url::Url;
use vdm_engine::sanitize::sanitize_filename;
use vdm_proto::GrabberProject;

/// Extensions treated as web pages (explored, not collected as files).
const PAGE_EXTS: [&str; 11] = [
    "html", "htm", "xhtml", "shtml", "php", "asp", "aspx", "jsp", "cfm", "cgi", "pl",
];

/// Canonical form used to recognise the same address twice: no fragment;
/// host case, default ports and `.`/`..` segments are normalised by `url`.
pub fn normalize(u: &Url) -> String {
    let mut u = u.clone();
    u.set_fragment(None);
    if u.query() == Some("") {
        u.set_query(None);
    }
    u.to_string()
}

/// Lower-case extension of the last path segment.
pub fn extension(u: &Url) -> Option<String> {
    let last = u.path_segments()?.next_back()?;
    let last = percent_decode_str(last).decode_utf8_lossy();
    let (stem, ext) = last.rsplit_once('.')?;
    (!stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= 10
        && ext.chars().all(|c| c.is_ascii_alphanumeric()))
    .then(|| ext.to_ascii_lowercase())
}

/// Could this address be a web page (no extension, or a page extension)?
pub fn page_like(u: &Url) -> bool {
    extension(u).is_none_or(|e| PAGE_EXTS.contains(&e.as_str()))
}

pub fn is_html(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|c| {
        let c = c
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        c == "text/html" || c == "application/xhtml+xml"
    })
}

/// Registrable domain ("site") of a host: `cdn.example.co.uk` → `example.co.uk`.
/// IP addresses and single-label names are their own site.
pub fn site_of(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') || !host.contains('.') {
        return host;
    }
    psl::domain_str(&host).map(str::to_owned).unwrap_or(host)
}

/// Case-insensitive `*`/`?` wildcard match.
pub fn glob(pattern: &str, s: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = s.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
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

#[derive(Debug, Clone)]
pub enum Pattern {
    Glob(String),
    Regex(Regex),
}

impl Pattern {
    pub fn parse(s: &str) -> Result<Pattern, String> {
        let s = s.trim();
        match s.strip_prefix("re:") {
            Some(r) => regex::RegexBuilder::new(r)
                .case_insensitive(true)
                .size_limit(1 << 20)
                .build()
                .map(Pattern::Regex)
                .map_err(|e| format!("invalid regular expression {r:?}: {e}")),
            None => Ok(Pattern::Glob(s.to_owned())),
        }
    }

    /// Wildcards without `*` at either end match anywhere in the address.
    pub fn matches(&self, url: &str) -> bool {
        match self {
            Pattern::Regex(r) => r.is_match(url),
            Pattern::Glob(g) => glob(&format!("*{}*", g.trim_matches('*')), url),
        }
    }
}

/// Compiled project filters.
#[derive(Debug, Clone)]
pub struct Filters {
    types: Vec<String>,
    include: Vec<Pattern>,
    exclude: Vec<Pattern>,
    scope: String,
    start_host: String,
    start_site: String,
    domains: Vec<String>,
}

impl Filters {
    pub fn new(p: &GrabberProject) -> Result<Filters, String> {
        let start = Url::parse(p.start_url.trim()).map_err(|e| format!("start address: {e}"))?;
        if !matches!(start.scheme(), "http" | "https") {
            return Err("the start address must be an http or https address".into());
        }
        let host = start.host_str().unwrap_or("").to_ascii_lowercase();
        let compile = |v: &[String]| -> Result<Vec<Pattern>, String> {
            v.iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| Pattern::parse(s))
                .collect()
        };
        Ok(Filters {
            types: p
                .file_types
                .iter()
                .map(|t| {
                    t.trim()
                        .trim_start_matches("*.")
                        .trim_start_matches('.')
                        .to_ascii_lowercase()
                })
                .filter(|t| !t.is_empty())
                .collect(),
            include: compile(&p.include)?,
            exclude: compile(&p.exclude)?,
            scope: p.scope.clone(),
            start_site: site_of(&host),
            start_host: host,
            domains: p
                .domains
                .iter()
                .map(|d| d.trim().trim_start_matches("*.").to_ascii_lowercase())
                .filter(|d| !d.is_empty())
                .collect(),
        })
    }

    /// May pages on this address be explored?
    pub fn in_scope(&self, u: &Url) -> bool {
        let Some(host) = u.host_str().map(str::to_ascii_lowercase) else {
            return false;
        };
        match self.scope.as_str() {
            "host" => host == self.start_host,
            "list" => {
                host == self.start_host
                    || self
                        .domains
                        .iter()
                        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
            }
            _ => site_of(&host) == self.start_site,
        }
    }

    pub fn excluded(&self, url: &str) -> bool {
        self.exclude.iter().any(|p| p.matches(url))
    }

    /// Is this file wanted (type, include and exclude patterns)?
    pub fn wants_file(&self, u: &Url) -> bool {
        let s = u.as_str();
        if self.excluded(s) {
            return false;
        }
        if !self.include.is_empty() && !self.include.iter().any(|p| p.matches(s)) {
            return false;
        }
        if self.types.is_empty() {
            return true;
        }
        let ext = extension(u).unwrap_or_default();
        self.types.iter().any(|t| glob(t, &ext))
    }
}

/// FNV-1a, for short stable suffixes.
fn short_hash(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", h as u32)
}

/// Relative path (`/`-separated, every component sanitized) where `u` is saved.
/// With `preserve`: `<host>/<path>`; otherwise only the file name. Pages get
/// `index.html` for folder addresses and an `.html` extension; a query string
/// adds a short hash so `a.php?id=1` and `a.php?id=2` stay apart.
pub fn local_path(u: &Url, page: bool, preserve: bool) -> String {
    let segs: Vec<String> = u
        .path_segments()
        .map(|s| {
            s.map(|c| percent_decode_str(c).decode_utf8_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let (dirs, last) = match segs.split_last() {
        Some((l, d)) => (d.to_vec(), l.clone()),
        None => (Vec::new(), String::new()),
    };
    let mut name = if last.is_empty() {
        if page {
            "index.html".to_owned()
        } else {
            "index".to_owned()
        }
    } else {
        last
    };
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_owned(), Some(e.to_ascii_lowercase())),
        _ => (name.clone(), None),
    };
    let html = matches!(ext.as_deref(), Some("html" | "htm"));
    if let Some(q) = u.query().filter(|q| !q.is_empty()) {
        let suffix = short_hash(q);
        name = match (&ext, page && !html) {
            (Some(e), false) => format!("{stem}_{suffix}.{e}"),
            (Some(e), true) => format!("{stem}.{e}_{suffix}.html"),
            (None, true) => format!("{stem}_{suffix}.html"),
            (None, false) => format!("{stem}_{suffix}"),
        };
    } else if page && !html {
        name = format!("{name}.html");
    }
    let clean = |c: &str| {
        let s = sanitize_filename(c);
        if s.chars().all(|c| c == '.') {
            "_".to_owned()
        } else {
            s
        }
    };
    let mut parts = Vec::new();
    if preserve {
        let host = u.host_str().unwrap_or("site");
        parts.push(clean(&match u.port() {
            Some(p) => format!("{host}_{p}"),
            None => host.to_owned(),
        }));
        parts.extend(dirs.iter().filter(|d| !d.is_empty()).map(|d| clean(d)));
    }
    parts.push(clean(&name));
    parts.join("/")
}

/// Relative link from the page saved at `from` to the file saved at `to`
/// (both `/`-separated paths from [`local_path`]), percent-encoded for HTML.
pub fn relative_link(from: &str, to: &str) -> String {
    let from_dirs: Vec<&str> = from.split('/').collect();
    let from_dirs = &from_dirs[..from_dirs.len().saturating_sub(1)];
    let to_parts: Vec<&str> = to.split('/').collect();
    let common = from_dirs
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count()
        .min(to_parts.len().saturating_sub(1));
    let mut out: Vec<String> = vec!["..".to_owned(); from_dirs.len() - common];
    out.extend(
        to_parts[common..]
            .iter()
            .map(|p| percent_encoding::utf8_percent_encode(p, LINK_ENCODE).to_string()),
    );
    out.join("/")
}

const LINK_ENCODE: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'?')
    .add(b'<')
    .add(b'>')
    .add(b'\'');

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn project(start: &str) -> GrabberProject {
        GrabberProject {
            start_url: start.into(),
            ..Default::default()
        }
    }

    #[test]
    fn normalization_and_extensions() {
        assert_eq!(
            normalize(&u("HTTP://Example.COM:80/a/./b/../c.JPG?#frag")),
            "http://example.com/a/c.JPG"
        );
        assert_eq!(
            extension(&u("http://x.test/a/Photo.JPG")).as_deref(),
            Some("jpg")
        );
        assert_eq!(extension(&u("http://x.test/a/")), None);
        assert_eq!(extension(&u("http://x.test/.hidden")), None);
        assert!(page_like(&u("http://x.test/a/")));
        assert!(page_like(&u("http://x.test/list.php?p=2")));
        assert!(!page_like(&u("http://x.test/a.zip")));
        assert!(is_html(Some("text/html; charset=utf-8")));
        assert!(!is_html(Some("image/png")));
    }

    #[test]
    fn sites_and_scope() {
        assert_eq!(site_of("cdn.Example.co.uk"), "example.co.uk");
        assert_eq!(site_of("127.0.0.1"), "127.0.0.1");
        assert_eq!(site_of("localhost"), "localhost");
        let f = Filters::new(&project("https://www.example.com/start")).unwrap();
        assert!(f.in_scope(&u("http://img.example.com/x")));
        assert!(!f.in_scope(&u("http://example.org/x")));
        let mut p = project("https://www.example.com/");
        p.scope = "host".into();
        let f = Filters::new(&p).unwrap();
        assert!(!f.in_scope(&u("http://img.example.com/x")));
        p.scope = "list".into();
        p.domains = vec!["*.other.test".into()];
        let f = Filters::new(&p).unwrap();
        assert!(f.in_scope(&u("http://a.other.test/x")));
        assert!(f.in_scope(&u("http://www.example.com/x")));
        assert!(!f.in_scope(&u("http://example.com/x")));
        assert!(Filters::new(&project("ftp://x.test/")).is_err());
    }

    #[test]
    fn file_filters() {
        let mut p = project("http://x.test/");
        p.file_types = vec!["JPG".into(), ".png".into(), "mp?".into()];
        p.include = vec!["/gallery/".into()];
        p.exclude = vec!["re:thumb_\\d+".into()];
        let f = Filters::new(&p).unwrap();
        assert!(f.wants_file(&u("http://x.test/gallery/a.jpg")));
        assert!(f.wants_file(&u("http://x.test/gallery/a.mp3")));
        assert!(!f.wants_file(&u("http://x.test/other/a.jpg")));
        assert!(!f.wants_file(&u("http://x.test/gallery/thumb_12.jpg")));
        assert!(!f.wants_file(&u("http://x.test/gallery/a.gif")));
        p.exclude = vec!["re:(".into()];
        assert!(Filters::new(&p).unwrap_err().contains("regular expression"));
        assert!(glob("a*c?", "abbbcd"));
        assert!(!glob("a*c", "abd"));
    }

    #[test]
    fn local_paths_are_safe_and_distinct() {
        assert_eq!(
            local_path(&u("http://x.test/"), true, true),
            "x.test/index.html"
        );
        assert_eq!(
            local_path(&u("http://x.test/docs/"), true, true),
            "x.test/docs/index.html"
        );
        assert_eq!(
            local_path(&u("http://x.test/a/b.php"), true, true),
            "x.test/a/b.php.html"
        );
        assert_eq!(
            local_path(&u("http://x.test:8080/a%20b/c.jpg"), false, true),
            "x.test_8080/a b/c.jpg"
        );
        assert_eq!(
            local_path(&u("http://x.test/a/c.jpg"), false, false),
            "c.jpg"
        );
        let one = local_path(&u("http://x.test/list.php?p=1"), true, true);
        let two = local_path(&u("http://x.test/list.php?p=2"), true, true);
        assert_ne!(one, two);
        assert!(
            one.starts_with("x.test/list.php_") && one.ends_with(".html"),
            "{one}"
        );
        let img = local_path(&u("http://x.test/img.jpg?v=3"), false, true);
        assert!(
            img.starts_with("x.test/img_") && img.ends_with(".jpg"),
            "{img}"
        );
        // Hostile names are sanitized; `..` cannot survive URL parsing.
        let p = local_path(&u("http://x.test/a/..%2F..%2Fwin.ini"), false, true);
        assert!(!p.split('/').any(|c| c == ".."), "{p}");
        let p = local_path(&u("http://x.test/CON/a:b*.txt"), false, true);
        assert!(!p.contains(':') && !p.contains('*'), "{p}");
    }

    #[test]
    fn relative_links() {
        assert_eq!(
            relative_link("x.test/index.html", "x.test/img/a.jpg"),
            "img/a.jpg"
        );
        assert_eq!(
            relative_link("x.test/a/b/p.html", "x.test/img/a b.jpg"),
            "../../img/a%20b.jpg"
        );
        assert_eq!(
            relative_link("x.test/a/p.html", "x.test/a/q.html"),
            "q.html"
        );
        assert_eq!(
            relative_link("x.test/p.html", "cdn.test/x.js"),
            "../cdn.test/x.js"
        );
        assert_eq!(relative_link("p.html", "a#b.jpg"), "a%23b.jpg");
    }
}
