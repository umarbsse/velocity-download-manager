//! Link extraction from HTML and CSS, and link rewriting for offline copies.
//! HTML is tokenized by `lol_html` (a streaming HTML parser); no script runs.

use std::cell::RefCell;
use std::rc::Rc;

use lol_html::html_content::Element;
use lol_html::{element, text, HtmlRewriter, Settings};
use url::Url;

/// Links found on a page.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Links {
    /// Navigation targets (`a`, `area`, frames, meta refresh): possibly pages.
    pub pages: Vec<Url>,
    /// Embedded resources (images, media, scripts, stylesheets, CSS `url()`).
    pub files: Vec<Url>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Nav,
    Res,
    Srcset,
    Link,
}

const ATTRS: [(&str, &str, Kind); 18] = [
    ("a[href]", "href", Kind::Nav),
    ("area[href]", "href", Kind::Nav),
    ("iframe[src]", "src", Kind::Nav),
    ("frame[src]", "src", Kind::Nav),
    ("img[src]", "src", Kind::Res),
    ("img[srcset]", "srcset", Kind::Srcset),
    ("source[src]", "src", Kind::Res),
    ("source[srcset]", "srcset", Kind::Srcset),
    ("video[src]", "src", Kind::Res),
    ("video[poster]", "poster", Kind::Res),
    ("audio[src]", "src", Kind::Res),
    ("track[src]", "src", Kind::Res),
    ("embed[src]", "src", Kind::Res),
    ("object[data]", "data", Kind::Res),
    ("script[src]", "src", Kind::Res),
    ("input[src]", "src", Kind::Res),
    ("link[href]", "href", Kind::Link),
    ("body[background]", "background", Kind::Res),
];

/// Absolute http(s) address of `href` relative to `base` (no fragment).
pub fn resolve(base: &Url, href: &str) -> Option<Url> {
    let href = href.trim();
    if href.is_empty() || href.starts_with('#') {
        return None;
    }
    let mut u = base.join(href).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    u.set_fragment(None);
    Some(u)
}

/// `url(...)` and `@import` targets in a stylesheet (unresolved).
pub fn css_urls(css: &str) -> Vec<String> {
    let lower = css.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(at) = lower[i..].find("url(") {
        let start = i + at + 4;
        let Some(end) = lower[start..].find(')') else {
            break;
        };
        let v = css[start..start + end]
            .trim()
            .trim_matches(['"', '\''])
            .trim();
        if !v.is_empty() && !v.to_ascii_lowercase().starts_with("data:") {
            out.push(v.to_owned());
        }
        i = start + end;
    }
    let mut i = 0;
    while let Some(at) = lower[i..].find("@import") {
        let rest = css[i + at + 7..].trim_start();
        if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
            if let Some(end) = rest[1..].find(q) {
                out.push(rest[1..1 + end].to_owned());
            }
        }
        i += at + 7;
    }
    out
}

fn srcset_urls(v: &str) -> Vec<&str> {
    v.split(',')
        .filter_map(|c| c.split_whitespace().next())
        .collect()
}

fn refresh_target(content: &str) -> Option<&str> {
    let (_, rest) = content.split_once(';')?;
    let rest = rest.trim();
    let lower = rest.to_ascii_lowercase();
    let v = lower.strip_prefix("url").map(|_| rest[3..].trim_start())?;
    let v = v.strip_prefix('=')?.trim();
    Some(v.trim_matches(['"', '\'']))
}

/// Maps an absolute address to the value a rewritten link should have
/// (`None` keeps the original).
pub type RewriteFn<'a> = &'a dyn Fn(&Url) -> Option<String>;

/// Find the links on a page; with `rewrite`, also return the page with its
/// links replaced (and any `<base>` removed, since links become relative).
pub fn process(html: &[u8], page: &Url, rewrite: Option<RewriteFn<'_>>) -> (Links, Vec<u8>) {
    let links = Rc::new(RefCell::new(Links::default()));
    let base = Rc::new(RefCell::new(page.clone()));
    let css = Rc::new(RefCell::new(String::new()));
    let mut out = Vec::new();
    {
        let mut handlers = Vec::new();
        {
            let base = base.clone();
            handlers.push(element!("base[href]", move |el: &mut Element| {
                if let Some(h) = el.get_attribute("href") {
                    let b = base.borrow().clone();
                    if let Ok(u) = b.join(h.trim()) {
                        *base.borrow_mut() = u;
                    }
                }
                if rewrite.is_some() {
                    el.remove();
                }
                Ok(())
            }));
        }
        for (sel, attr, kind) in ATTRS {
            let (links, base) = (links.clone(), base.clone());
            handlers.push(element!(sel, move |el: &mut Element| {
                let Some(v) = el.get_attribute(attr) else {
                    return Ok(());
                };
                let b = base.borrow().clone();
                let kind = if kind == Kind::Link {
                    let rel = el
                        .get_attribute("rel")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if [
                        "stylesheet",
                        "icon",
                        "preload",
                        "apple-touch-icon",
                        "manifest",
                    ]
                    .iter()
                    .any(|r| rel.split_whitespace().any(|x| x == *r))
                    {
                        Kind::Res
                    } else {
                        return Ok(());
                    }
                } else {
                    kind
                };
                if kind == Kind::Srcset {
                    let mut new = v.clone();
                    for c in srcset_urls(&v) {
                        if let Some(u) = resolve(&b, c) {
                            if let Some(r) = rewrite.and_then(|f| f(&u)) {
                                new = new.replacen(c, &r, 1);
                            }
                            links.borrow_mut().files.push(u);
                        }
                    }
                    if new != v {
                        el.set_attribute(attr, &new)?;
                    }
                    return Ok(());
                }
                if let Some(u) = resolve(&b, &v) {
                    if let Some(r) = rewrite.and_then(|f| f(&u)) {
                        el.set_attribute(attr, &r)?;
                    }
                    let mut l = links.borrow_mut();
                    match kind {
                        Kind::Nav => l.pages.push(u),
                        _ => l.files.push(u),
                    }
                }
                Ok(())
            }));
        }
        {
            let (links, base) = (links.clone(), base.clone());
            handlers.push(element!("meta[http-equiv]", move |el: &mut Element| {
                let eq = el.get_attribute("http-equiv").unwrap_or_default();
                if !eq.eq_ignore_ascii_case("refresh") {
                    return Ok(());
                }
                let content = el.get_attribute("content").unwrap_or_default();
                if let Some(u) = refresh_target(&content).and_then(|t| resolve(&base.borrow(), t)) {
                    links.borrow_mut().pages.push(u);
                }
                Ok(())
            }));
        }
        {
            let (links, base) = (links.clone(), base.clone());
            handlers.push(element!("[style]", move |el: &mut Element| {
                let style = el.get_attribute("style").unwrap_or_default();
                let b = base.borrow().clone();
                for c in css_urls(&style) {
                    if let Some(u) = resolve(&b, &c) {
                        links.borrow_mut().files.push(u);
                    }
                }
                Ok(())
            }));
        }
        {
            let (links, base, css) = (links.clone(), base.clone(), css.clone());
            handlers.push(text!("style", move |t| {
                css.borrow_mut().push_str(t.as_str());
                if t.last_in_text_node() {
                    let text = std::mem::take(&mut *css.borrow_mut());
                    let b = base.borrow().clone();
                    for c in css_urls(&text) {
                        if let Some(u) = resolve(&b, &c) {
                            links.borrow_mut().files.push(u);
                        }
                    }
                }
                Ok(())
            }));
        }
        let settings = handlers
            .into_iter()
            .fold(Settings::new(), |s, h| s.append_element_content_handler(h));
        let mut rw = HtmlRewriter::new(settings, |c: &[u8]| out.extend_from_slice(c));
        // A malformed page still yields the links found before the problem.
        let ok = rw.write(html).is_ok();
        if ok {
            let _ = rw.end();
        }
    }
    let links = links.borrow().clone();
    (links, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[Url]) -> Vec<String> {
        v.iter().map(|u| u.to_string()).collect()
    }

    const PAGE: &str = r##"<!doctype html><html><head>
<link rel="stylesheet" href="/css/site.css"><link rel="alternate" href="/feed.xml">
<meta http-equiv="Refresh" content="30; URL='/next.html'">
<style>body { background: url("img/bg.png") } @import 'more.css';</style>
</head><body>
<a href="sub/page.html#top">Sub</a> <a href="mailto:x@y.test">mail</a> <a href="javascript:void(0)">js</a>
<a href="https://other.test/x.zip">zip</a> <a href="#local">here</a>
<img src="a.jpg" srcset="a-2x.jpg 2x, a-3x.jpg 3x"><video src="v.mp4" poster="p.jpg"></video>
<div style="background-image:url(div.gif)"></div><script src="app.js"></script>
</body></html>"##;

    #[test]
    fn finds_pages_and_files() {
        let base = Url::parse("http://x.test/dir/index.html").unwrap();
        let (l, _) = process(PAGE.as_bytes(), &base, None);
        assert_eq!(
            s(&l.pages),
            [
                "http://x.test/next.html",
                "http://x.test/dir/sub/page.html",
                "https://other.test/x.zip"
            ]
        );
        let files = s(&l.files);
        for f in [
            "http://x.test/css/site.css",
            "http://x.test/dir/img/bg.png",
            "http://x.test/dir/more.css",
            "http://x.test/dir/a.jpg",
            "http://x.test/dir/a-2x.jpg",
            "http://x.test/dir/a-3x.jpg",
            "http://x.test/dir/v.mp4",
            "http://x.test/dir/p.jpg",
            "http://x.test/dir/div.gif",
            "http://x.test/dir/app.js",
        ] {
            assert!(files.contains(&f.to_owned()), "{f} missing from {files:?}");
        }
        assert!(!files.iter().any(|f| f.contains("feed.xml")));
    }

    #[test]
    fn base_element_changes_resolution_and_is_dropped_when_rewriting() {
        let html = r#"<head><base href="http://cdn.test/root/"></head><img src="i.png"><a href="p.html">p</a>"#;
        let page = Url::parse("http://x.test/").unwrap();
        let (l, _) = process(html.as_bytes(), &page, None);
        assert_eq!(s(&l.files), ["http://cdn.test/root/i.png"]);
        let map = |u: &Url| (u.path() == "/root/i.png").then(|| "local/i.png".to_owned());
        let (_, out) = process(html.as_bytes(), &page, Some(&map));
        let out = String::from_utf8(out).unwrap();
        assert!(!out.contains("<base"), "{out}");
        assert!(out.contains(r#"src="local/i.png""#), "{out}");
        assert!(
            out.contains(r#"href="p.html""#),
            "unmapped links stay: {out}"
        );
    }

    #[test]
    fn rewrites_srcset_and_keeps_the_rest_of_the_page() {
        let html = r#"<p>Text &amp; more</p><img src="a.jpg" srcset="a.jpg 1x, b.jpg 2x">"#;
        let page = Url::parse("http://x.test/").unwrap();
        let map = |u: &Url| Some(format!("L{}", u.path()));
        let (_, out) = process(html.as_bytes(), &page, Some(&map));
        assert_eq!(
            String::from_utf8(out).unwrap(),
            r#"<p>Text &amp; more</p><img src="L/a.jpg" srcset="L/a.jpg 1x, L/b.jpg 2x">"#
        );
    }

    #[test]
    fn css_scanning() {
        assert_eq!(
            css_urls("a{b:URL( 'x.png' )} c{d:url(data:image/png;base64,AA)} @import \"y.css\";"),
            ["x.png", "y.css"]
        );
    }
}
