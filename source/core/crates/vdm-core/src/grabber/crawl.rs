//! Breadth-first crawl within the project's limits. One request at a time,
//! paced by the project delay (or robots.txt `Crawl-delay`, if larger).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use url::Url;
use vdm_engine::Fetched;
use vdm_proto::{GrabbedFile, GrabberProject};

use super::filter::{self, Filters};
use super::links;
use super::robots::Robots;
use super::session::ends_session;

/// Largest page body read (bigger pages are parsed up to this size).
const MAX_PAGE: usize = 8 * 1024 * 1024;
const MAX_CSS: usize = 2 * 1024 * 1024;
const MAX_ROBOTS: usize = 512 * 1024;
/// robots.txt `Crawl-delay` is honoured up to this.
const MAX_CRAWL_DELAY: f64 = 30.0;

/// The network, as the crawler sees it.
pub trait Web {
    /// `max_body` 0 = response head only.
    fn fetch(&self, url: &str, max_body: usize) -> Result<Fetched, String>;
    /// The user signed in on the site: do not follow "Log out" links.
    fn signed_in(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Progress {
    pub pages: u32,
    pub files: u32,
    pub errors: u32,
    /// Pages found but not explored yet.
    pub waiting: u32,
    /// Link depth of the page being explored.
    pub depth: u32,
    /// Bytes read while exploring.
    pub bytes: u64,
    pub current: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub files: Vec<GrabbedFile>,
    pub progress: Progress,
    /// Why the crawl ended early (limit, robots.txt, stopped).
    pub message: Option<String>,
    pub stopped: bool,
}

struct Crawler<'a> {
    p: &'a GrabberProject,
    f: Filters,
    web: &'a dyn Web,
    cancel: &'a AtomicBool,
    report: &'a mut dyn FnMut(&Progress),
    robots: HashMap<String, Robots>,
    delay: Duration,
    last: Option<Instant>,
    progress: Progress,
    files: Vec<GrabbedFile>,
    seen_files: HashSet<String>,
    full: bool,
    robots_blocked: u32,
}

/// Explore `p.start_url`. Fails only when the project itself is invalid.
pub fn crawl(
    p: &GrabberProject,
    web: &dyn Web,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(&Progress),
) -> Result<Outcome, String> {
    let f = Filters::new(p)?;
    let start = Url::parse(p.start_url.trim()).map_err(|e| e.to_string())?;
    let mut c = Crawler {
        p,
        f,
        web,
        cancel,
        report,
        robots: HashMap::new(),
        delay: Duration::from_millis(u64::from(p.delay_ms)),
        last: None,
        progress: Progress::default(),
        files: Vec::new(),
        seen_files: HashSet::new(),
        full: false,
        robots_blocked: 0,
    };
    let message = c.run(start);
    let stopped = cancel.load(Ordering::SeqCst);
    c.progress.current = None;
    c.progress.waiting = 0;
    (c.report)(&c.progress);
    Ok(Outcome {
        files: c.files,
        progress: c.progress,
        message,
        stopped,
    })
}

fn origin(u: &Url) -> String {
    u.origin().ascii_serialization()
}

fn path_and_query(u: &Url) -> String {
    match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_owned(),
    }
}

impl Crawler<'_> {
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Wait out the delay since the previous request (interruptible).
    fn pace(&mut self) {
        if let Some(last) = self.last {
            while last.elapsed() < self.delay && !self.stopped() {
                std::thread::sleep((self.delay - last.elapsed()).min(Duration::from_millis(50)));
            }
        }
        self.last = Some(Instant::now());
    }

    fn get(&mut self, url: &str, max: usize) -> Result<Fetched, String> {
        self.pace();
        let r = self.web.fetch(url, max);
        if let Ok(f) = &r {
            self.progress.bytes += f.body.len() as u64;
        }
        r
    }

    fn allowed(&mut self, u: &Url) -> bool {
        if self.web.signed_in() && ends_session(u) {
            return false;
        }
        if !self.p.respect_robots {
            return true;
        }
        let key = origin(u);
        if !self.robots.contains_key(&key) {
            let r = match self.get(&format!("{key}/robots.txt"), MAX_ROBOTS) {
                Ok(f) if f.status < 300 => Robots::parse(&String::from_utf8_lossy(&f.body)),
                Ok(f) if f.status < 500 => Robots::allow_all(),
                // Server error or unreachable: RFC 9309 says assume full disallow.
                _ => Robots::deny_all(),
            };
            if let Some(d) = r.crawl_delay {
                let d = Duration::from_secs_f64(d.min(MAX_CRAWL_DELAY));
                self.delay = self.delay.max(d);
            }
            self.robots.insert(key.clone(), r);
        }
        let ok = self.robots[&key].allowed(&path_and_query(u));
        if !ok {
            self.robots_blocked += 1;
        }
        ok
    }

    fn run(&mut self, start: Url) -> Option<String> {
        let mut queue: VecDeque<(Url, u32, String)> = VecDeque::new();
        let mut seen_pages: HashSet<String> = HashSet::new();
        seen_pages.insert(filter::normalize(&start));
        queue.push_back((start.clone(), 0, String::new()));
        if !self.allowed(&start) {
            return Some("robots.txt does not allow exploring the start page".into());
        }
        while let Some((url, depth, referer)) = queue.pop_front() {
            if self.stopped() {
                return Some("Stopped".into());
            }
            if self.full {
                break;
            }
            if self.progress.pages >= self.p.max_pages {
                return Some(format!("Stopped at the page limit ({})", self.p.max_pages));
            }
            if self.f.excluded(url.as_str()) || !self.allowed(&url) {
                continue;
            }
            self.progress.current = Some(url.to_string());
            self.progress.waiting = queue.len() as u32;
            self.progress.depth = depth;
            (self.report)(&self.progress);
            let page = match self.get(url.as_str(), MAX_PAGE) {
                Ok(p) if p.status < 400 => p,
                _ => {
                    self.progress.errors += 1;
                    continue;
                }
            };
            let final_url = Url::parse(&page.final_url).unwrap_or_else(|_| url.clone());
            if final_url != url {
                // Redirected: never explore outside the scope, never twice.
                if !self.f.in_scope(&final_url) || !seen_pages.insert(filter::normalize(&final_url))
                {
                    continue;
                }
            }
            if !filter::is_html(page.content_type.as_deref()) {
                // Looked like a page but is a file.
                self.consider(&final_url, &referer, page.content_type.clone(), page.size);
                continue;
            }
            self.progress.pages += 1;
            if self.p.save_pages {
                self.add(GrabbedFile {
                    url: final_url.to_string(),
                    referer: referer.clone(),
                    kind: "page".into(),
                    content_type: page.content_type.clone(),
                    size: (!page.truncated).then_some(page.body.len() as u64),
                    local_path: filter::local_path(&final_url, true, self.p.preserve_structure),
                    status: "found".into(),
                    download_id: None,
                });
            }
            let (found, _) = links::process(&page.body, &final_url, None);
            for nav in found.pages {
                if filter::page_like(&nav) {
                    if depth < self.p.max_depth
                        && self.f.in_scope(&nav)
                        && seen_pages.insert(filter::normalize(&nav))
                    {
                        queue.push_back((nav, depth + 1, final_url.to_string()));
                    }
                } else {
                    self.consider(&nav, final_url.as_str(), None, None);
                }
            }
            for res in found.files {
                let css = filter::extension(&res).as_deref() == Some("css");
                self.consider(&res, final_url.as_str(), None, None);
                // Whole-site copies also need what stylesheets refer to.
                if css && self.p.save_pages && self.f.in_scope(&res) && !self.full {
                    self.scan_css(&res);
                }
            }
        }
        if self.full {
            return Some(format!("Stopped at the file limit ({})", self.p.max_files));
        }
        if self.stopped() {
            return Some("Stopped".into());
        }
        (self.robots_blocked > 0).then(|| {
            format!(
                "robots.txt asked not to visit {} address{}",
                self.robots_blocked,
                if self.robots_blocked == 1 { "" } else { "es" }
            )
        })
    }

    fn scan_css(&mut self, css: &Url) {
        if !self.allowed(css) {
            return;
        }
        let Ok(r) = self.get(css.as_str(), MAX_CSS) else {
            self.progress.errors += 1;
            return;
        };
        if r.status >= 400 {
            return;
        }
        let base = Url::parse(&r.final_url).unwrap_or_else(|_| css.clone());
        for href in links::css_urls(&String::from_utf8_lossy(&r.body)) {
            if let Some(u) = links::resolve(&base, &href) {
                self.consider(&u, css.as_str(), None, None);
            }
        }
    }

    fn add(&mut self, f: GrabbedFile) {
        if self.files.len() as u32 >= self.p.max_files {
            self.full = true;
            return;
        }
        self.files.push(f);
        self.progress.files = self.files.len() as u32;
        (self.report)(&self.progress);
    }

    /// Collect `u` if it passes the filters.
    fn consider(
        &mut self,
        u: &Url,
        referer: &str,
        mut ctype: Option<String>,
        mut size: Option<u64>,
    ) {
        if self.full || self.stopped() || !self.seen_files.insert(filter::normalize(u)) {
            return;
        }
        if !self.p.files_from_other_sites && !self.f.in_scope(u) {
            return;
        }
        if !self.f.wants_file(u) || !self.allowed(u) {
            return;
        }
        if (self.p.min_size.is_some() || self.p.max_size.is_some()) && size.is_none() {
            match self.get(u.as_str(), 0) {
                Ok(r) if r.status < 400 => {
                    size = r.size;
                    ctype = ctype.or(r.content_type);
                }
                _ => {
                    self.progress.errors += 1;
                    return;
                }
            }
        }
        if let Some(s) = size {
            if self.p.min_size.is_some_and(|m| s < m) || self.p.max_size.is_some_and(|m| s > m) {
                return;
            }
        } else if self.p.min_size.is_some() || self.p.max_size.is_some() {
            // Size unknown: cannot prove it fits, so leave it out.
            return;
        }
        self.add(GrabbedFile {
            url: u.to_string(),
            referer: referer.to_owned(),
            kind: "file".into(),
            content_type: ctype,
            size,
            local_path: filter::local_path(u, false, self.p.preserve_structure),
            status: "found".into(),
            download_id: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        pages: HashMap<String, (u32, &'static str, String)>,
        log: RefCell<Vec<(String, usize)>>,
    }

    impl Fake {
        fn page(&mut self, url: &str, ctype: &'static str, body: &str) -> &mut Self {
            self.pages.insert(url.into(), (200, ctype, body.into()));
            self
        }
        fn requested(&self, url: &str) -> bool {
            self.log.borrow().iter().any(|(u, _)| u == url)
        }
    }

    impl Web for Fake {
        fn fetch(&self, url: &str, max: usize) -> Result<Fetched, String> {
            self.log.borrow_mut().push((url.into(), max));
            let Some((status, ct, body)) = self.pages.get(url) else {
                if url.ends_with("/robots.txt") {
                    return Ok(Fetched {
                        file_name: String::new(),
                        status: 404,
                        final_url: url.into(),
                        ..Default::default()
                    });
                }
                return Ok(Fetched {
                    file_name: String::new(),
                    status: 404,
                    final_url: url.into(),
                    ..Default::default()
                });
            };
            let size = body.len() as u64;
            // Files report a size through a fake header.
            let size = body
                .strip_prefix("SIZE=")
                .and_then(|s| s.parse().ok())
                .unwrap_or(size);
            Ok(Fetched {
                file_name: String::new(),
                status: *status,
                final_url: url.into(),
                content_type: Some((*ct).into()),
                size: Some(size),
                body: if max == 0 {
                    Vec::new()
                } else {
                    body.clone().into_bytes()
                },
                ..Default::default()
            })
        }
    }

    fn site() -> Fake {
        let mut w = Fake::default();
        w.page(
            "http://x.test/",
            "text/html",
            r#"<a href="/a.html">a</a><a href="/b/">b</a><img src="/i/1.jpg"><a href="/f.zip">zip</a>
               <a href="http://other.test/page.html">o</a><img src="http://cdn.other.test/c.jpg">"#,
        )
        .page(
            "http://x.test/a.html",
            "text/html",
            r#"<a href="/">home</a><a href="/deep.html">deep</a><img src="/i/2.png"><img src="/i/1.jpg">"#,
        )
        .page("http://x.test/b/", "text/html", r#"<img src="big.jpg"><img src="small.jpg">"#)
        .page("http://x.test/deep.html", "text/html", r#"<img src="/i/deep.jpg">"#)
        .page("http://x.test/b/big.jpg", "image/jpeg", "SIZE=500000")
        .page("http://x.test/b/small.jpg", "image/jpeg", "SIZE=100")
        .page("http://other.test/page.html", "text/html", r#"<img src="/never.jpg">"#);
        w
    }

    fn project() -> GrabberProject {
        GrabberProject {
            start_url: "http://x.test/".into(),
            file_types: vec!["jpg".into(), "png".into(), "zip".into()],
            delay_ms: 0,
            ..Default::default()
        }
    }

    fn urls(o: &Outcome) -> Vec<String> {
        let mut v: Vec<String> = o.files.iter().map(|f| f.url.clone()).collect();
        v.sort();
        v
    }

    fn run(p: &GrabberProject, w: &Fake) -> Outcome {
        crawl(p, w, &AtomicBool::new(false), &mut |_| {}).unwrap()
    }

    #[test]
    fn depth_scope_and_dedup() {
        let w = site();
        let mut p = project();
        p.max_depth = 1;
        let o = run(&p, &w);
        assert_eq!(
            urls(&o),
            [
                "http://cdn.other.test/c.jpg",
                "http://x.test/b/big.jpg",
                "http://x.test/b/small.jpg",
                "http://x.test/f.zip",
                "http://x.test/i/1.jpg",
                "http://x.test/i/2.png",
            ]
        );
        assert_eq!(o.progress.pages, 3);
        assert!(!w.requested("http://x.test/deep.html"), "depth limit");
        assert!(
            !w.requested("http://other.test/page.html"),
            "other sites are not explored"
        );
        assert!(
            !w.requested("http://x.test/f.zip"),
            "files are not fetched while exploring"
        );
        assert_eq!(o.message, None);
        p.max_depth = 2;
        assert!(urls(&run(&p, &w)).contains(&"http://x.test/i/deep.jpg".to_owned()));
        p.files_from_other_sites = false;
        assert!(!urls(&run(&p, &w)).iter().any(|u| u.contains("other.test")));
    }

    #[test]
    fn robots_txt_is_obeyed_unless_turned_off() {
        let mut w = site();
        w.page(
            "http://x.test/robots.txt",
            "text/plain",
            "User-agent: *\nDisallow: /b/\nDisallow: /i/2\n",
        );
        let p = project();
        let o = run(&p, &w);
        let u = urls(&o);
        assert!(!w.requested("http://x.test/b/"));
        assert!(
            !u.iter().any(|x| x.contains("/b/") || x.ends_with("2.png")),
            "{u:?}"
        );
        assert!(o.message.unwrap().contains("robots.txt"));
        let mut p = project();
        p.respect_robots = false;
        assert!(urls(&run(&p, &w)).contains(&"http://x.test/i/2.png".to_owned()));
        // Whole site disallowed.
        w.page(
            "http://x.test/robots.txt",
            "text/plain",
            "User-agent: *\nDisallow: /\n",
        );
        let o = run(&project(), &w);
        assert!(o.files.is_empty());
        assert!(o.message.unwrap().contains("start page"));
    }

    #[test]
    fn log_out_links_are_not_followed_while_signed_in() {
        struct SignedIn(Fake);
        impl Web for SignedIn {
            fn fetch(&self, url: &str, max: usize) -> Result<Fetched, String> {
                self.0.fetch(url, max)
            }
            fn signed_in(&self) -> bool {
                true
            }
        }
        let mut w = Fake::default();
        w.page(
            "http://x.test/",
            "text/html",
            r#"<a href="/logout">out</a><a href="/a.html">a</a>"#,
        )
        .page("http://x.test/logout", "text/html", "bye")
        .page("http://x.test/a.html", "text/html", "a");
        let w = SignedIn(w);
        let o = crawl(&project(), &w, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(o.progress.pages, 2);
        assert!(!w.0.requested("http://x.test/logout"));
        assert!(o.progress.bytes > 0);
        // Not signed in: an ordinary page.
        assert_eq!(run(&project(), &w.0).progress.pages, 3);
    }

    #[test]
    fn size_filters_and_limits() {
        let w = site();
        let mut p = project();
        p.min_size = Some(1000);
        p.file_types = vec!["jpg".into()];
        p.files_from_other_sites = false;
        let o = run(&p, &w);
        // Unknown sizes (404 responses here) are left out; big.jpg passes.
        assert_eq!(urls(&o), ["http://x.test/b/big.jpg"]);
        assert!(w
            .log
            .borrow()
            .iter()
            .any(|(u, m)| u == "http://x.test/b/big.jpg" && *m == 0));
        let mut p = project();
        p.max_files = 2;
        let o = run(&p, &w);
        assert_eq!(o.files.len(), 2);
        assert!(o.message.unwrap().contains("file limit"));
        let mut p = project();
        p.max_pages = 1;
        let o = run(&p, &w);
        assert!(o.message.unwrap().contains("page limit"));
        assert_eq!(o.progress.pages, 1);
    }

    #[test]
    fn whole_site_saves_pages_and_follows_css() {
        let mut w = Fake::default();
        w.page(
            "http://x.test/",
            "text/html",
            r#"<link rel="stylesheet" href="/s.css"><a href="p.php?id=2">p</a>"#,
        )
        .page(
            "http://x.test/s.css",
            "text/css",
            "body{background:url(img/bg.png)}",
        )
        .page("http://x.test/p.php?id=2", "text/html", "<p>hi</p>");
        let p = GrabberProject {
            start_url: "http://x.test/".into(),
            save_pages: true,
            delay_ms: 0,
            ..Default::default()
        };
        let o = run(&p, &w);
        let pages: Vec<&GrabbedFile> = o.files.iter().filter(|f| f.kind == "page").collect();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].local_path, "x.test/index.html");
        assert!(urls(&o).contains(&"http://x.test/img/bg.png".to_owned()));
        assert!(urls(&o).contains(&"http://x.test/s.css".to_owned()));
    }

    #[test]
    fn exclude_patterns_and_stop() {
        let w = site();
        let mut p = project();
        p.exclude = vec!["/b/".into()];
        let u = urls(&run(&p, &w));
        assert!(!u.iter().any(|x| x.contains("/b/")));
        assert!(!w.requested("http://x.test/b/"));
        let stop = AtomicBool::new(true);
        let o = crawl(&project(), &w, &stop, &mut |_| {}).unwrap();
        assert!(o.stopped);
        assert_eq!(o.message.as_deref(), Some("Stopped"));
    }
}
