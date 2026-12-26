//! Robustness of what vdmcore reads from clients and web sites: IPC frames
//! and requests, settings, and the site grabber's HTML, CSS, robots.txt,
//! address patterns and local paths. See `tools/fuzzkit`.

use url::Url;
use vdm_core::grabber::{filter, links, robots::Robots};
use vdm_fuzzkit::Fuzzer;

#[test]
fn ipc_frames_and_requests() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let req = br#"{"id":3,"type":"add","url":"https://h.test/a.zip","start":true,"headers":[["X-A","1"]],"media":{"variant":"v1","audio":["a"],"subtitles":[],"container":"mkv"}}"#;
    let mut framed = (req.len() as u32).to_le_bytes().to_vec();
    framed.extend_from_slice(req);
    Fuzzer::new(
        &[
            &framed,
            req,
            br#"{"id":1,"type":"hello","token":"x","client":"ui","protocol":1}"#,
            br#"{"id":2,"type":"set_settings","settings":{"max_parallel":99,"queues":[{"id":"","schedule":{"enabled":true,"start_time":"25:61"}}]}}"#,
            br#"{"id":4,"type":"grabber_save","project":{"start_url":"https://h.test/","exclude":["re:(a+)+$"]}}"#,
            br#"{"id":5,"type":"reorder","ids":[1,2,3],"before":-9223372036854775808}"#,
        ],
        &["\"type\":", "\"id\":", "{", "}", "[", "]", ",", "null", "1e999", "-0", "\\u0000", "\\ud800"],
    )
    .run("ipc", |b| {
        let _ = serde_json::from_slice::<vdm_proto::Request>(b);
        let mut r: &[u8] = b;
        rt.block_on(async {
            while let Ok(Some(f)) = vdm_core::ipc::read_frame(&mut r, 4096).await {
                assert!(f.len() <= 4096);
                let _ = serde_json::from_slice::<vdm_proto::Request>(&f);
            }
        });
    });
}

#[test]
fn settings_from_any_json_are_normalized() {
    Fuzzer::new(
        &[
            br#"{"max_parallel":0,"default_connections":99,"theme":"neon","default_dir":"rel","temp_dir":"","categories":[{"name":" X ","extensions":[".ZIP",""],"folder":"C:\\X"}],"network":{"proxy_mode":"x","site_logins":[{"host":"  ","username":"u"}]},"queues":[{"id":"main"},{"id":"main"},{"id":"","name":""}],"quota":{"hours":0,"megabytes":0},"updates":{"url":"  http://x  ","channel":"beta"},"scan":{"program":" C:\\a.exe "}}"#,
        ],
        &["\"queues\":", "\"id\":", "\"\"", "[", "]", "{", "}", "0", "4294967295", "\"days\":[7,255]"],
    )
    .run("settings", |b| {
        if let Ok(s) = serde_json::from_slice::<vdm_proto::Settings>(b) {
            let s = vdm_core::settings::normalize(s);
            assert!((1..=32).contains(&s.max_parallel));
            assert!((1..=32).contains(&s.default_connections));
            assert!(s.queues.iter().any(|q| q.id == "main"));
            let mut ids: Vec<&str> = s.queues.iter().map(|q| q.id.as_str()).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), s.queues.len(), "queue ids are unique");
            assert!(std::path::Path::new(&s.default_dir).is_absolute());
            assert_eq!(s.updates.channel, "stable");
            for q in &s.queues {
                assert!(q.schedule.days.iter().all(|d| *d < 7));
            }
        }
    });
}

#[test]
fn sign_in_cookies_never_break_a_header() {
    use vdm_core::grabber::session;
    let page = Url::parse("https://h.test/a/b?x=1").unwrap();
    Fuzzer::new(
        &[
            br#"[{"name":"sid","value":"a b","domain":".h.test","path":"/a","secure":true,"expires":99}]"#,
            br#"[{"name":"n","value":"v\r\nX: y","domain":"h.test","path":""}]"#,
        ],
        &["\\r\\n", ";", "=", "\\u0000", "{", "}", ",", "\"path\":", "\"domain\":\"h.test\"", "null"],
    )
    .run("cookies", |b| {
        if let Ok(v) = serde_json::from_slice::<Vec<vdm_proto::SiteCookie>>(b) {
            if let Some(h) = session::cookie_header(&page, &session::clean(v), 5) {
                assert!(!h.chars().any(char::is_control), "{h:?}");
                assert!(h.contains('='));
            }
        }
        if let Ok(u) = std::str::from_utf8(b) {
            if let Some(p) = vdm_engine::proxy::valid_address(u) {
                assert!(!p.contains(['@', ' ', '\r', '\n']), "{p:?}");
            }
            if let Ok(u) = Url::parse(u) {
                let _ = session::ends_session(&u);
            }
        }
    });
}

const PAGE: &[u8] = br#"<!doctype html><html><head><base href="https://h.test/dir/">
<meta http-equiv="refresh" content="5; url='next.html'">
<link rel="stylesheet" href="s.css"><link rel="icon" href="/favicon.ico">
<style>@import "a.css"; body{background:url( 'img/bg.png' )}</style></head>
<body><a href="page2.html#top">2</a><area href="//cdn.test/x.zip">
<img src="i.jpg" srcset="i-2x.jpg 2x, i-3x.jpg 3x,data:image/png;base64,AAAA 1x">
<video poster="p.jpg"><source src="v.mp4"></video><iframe src="f.html"></iframe>
<div style="background-image:url(&quot;q.gif&quot;)"></div>
<script src="j.js"></script><a href="javascript:alert(1)">x</a><a href="mailto:a@b">m</a>
</body></html>"#;

#[test]
fn grabber_html_and_css() {
    let page = Url::parse("https://h.test/dir/index.html").unwrap();
    let rewrite = |u: &Url| -> Option<String> { Some(format!("local/{}", u.path().len())) };
    Fuzzer::new(
        &[PAGE, b"a { b: url(x) } @import url(\"y.css\");"],
        &[
            "<a href=",
            "<img src=",
            "srcset=\"",
            "<base href=",
            "url(",
            "@import",
            "<style>",
            "</style>",
            "<!--",
            "-->",
            "<![CDATA[",
            "&#x",
            ";",
            "'",
            "\"",
            " ",
            "\\",
            "<script>",
        ],
    )
    .run("grabber html", |b| {
        let (l, _) = links::process(b, &page, None);
        for u in l.pages.iter().chain(&l.files) {
            assert!(matches!(u.scheme(), "http" | "https"), "{u}");
        }
        let (l2, out) = links::process(b, &page, Some(&rewrite));
        assert_eq!(l.pages.len(), l2.pages.len());
        // Rewriting never grows a page without bound.
        assert!(
            out.len() <= b.len() * 4 + 4096,
            "{} -> {}",
            b.len(),
            out.len()
        );
        let _ = links::css_urls(&String::from_utf8_lossy(b));
    });
}

#[test]
fn robots_txt() {
    Fuzzer::new(
        &[
            b"User-agent: *\nDisallow: /private/\nAllow: /private/ok$\nCrawl-delay: 2\n\nUser-agent: velocity\nDisallow: /*.zip$\n",
            b"user-agent: other\ndisallow: /\n",
        ],
        &["User-agent:", "Disallow:", "Allow:", "Crawl-delay:", "*", "$", "\n", "#", "%2F", "1e308", "-5"],
    )
    .run_str("robots", |s| {
        let r = Robots::parse(s);
        for p in ["/", "/private/x", "/a.zip", "/%E2%82%AC", "", "/x?y=*$"] {
            let _ = r.allowed(p);
        }
        // A long path against many wildcards must stay fast.
        let long = format!("/{}", "a*".repeat(500));
        let _ = r.allowed(&long);
    });
}

#[test]
fn grabber_patterns_paths_and_links() {
    Fuzzer::new(
        &[
            b"https://h.test/a/b/../c/%2e%2e/./img.JPG?x=1&y=2#frag",
            b"http://[::1]:8080/con/aux.txt",
            b"https://xn--bcher-kva.example/\xe2\x80\xae/",
            b"re:^https?://h\\.test/(a|b)+/.*\\.(jpg|png)$",
            b"*.example.*/**/thumb_??.jpg",
        ],
        &[
            "re:", "*", "?", "/", "..", "%2e", "%00", "(", ")+", "{1000}", "[", "\\", ":", "@",
        ],
    )
    .run_str("grabber paths", |s| {
        if let Ok(p) = filter::Pattern::parse(s) {
            let _ = p.matches("https://h.test/a/b/c.jpg");
            let _ = p.matches(&"a".repeat(5000));
        }
        let _ = filter::glob(s, "https://h.test/a/b/thumb_01.jpg");
        let _ = filter::site_of(s);
        if let Ok(u) = Url::parse(s) {
            let _ = filter::normalize(&u);
            let _ = filter::extension(&u);
            for page in [false, true] {
                for preserve in [false, true] {
                    let p = filter::local_path(&u, page, preserve);
                    for comp in p.split('/') {
                        assert!(!comp.is_empty() && comp != "." && comp != "..", "{p:?}");
                        assert!(
                            !comp.contains(['\\', ':', '*', '?', '"', '<', '>', '|']),
                            "{p:?}"
                        );
                    }
                    let base = std::path::Path::new(r"C:\Grab");
                    let joined = vdm_engine::sanitize::safe_join(base, &p)
                        .unwrap_or_else(|e| panic!("{p:?}: {e:?}"));
                    assert!(joined.starts_with(base));
                }
            }
            let _ =
                filter::relative_link("h.test/a/b/index.html", &filter::local_path(&u, true, true));
        }
    });
}

#[test]
fn copied_text() {
    Fuzzer::new(
        &[
            "Get (https://a.test/x(1).zip), “http://b.test/y.exe”…".as_bytes(),
            br#"<a href="https://a.test/x.zip?a=1&amp;b=2">x</a><a href='ftp://a.test/z.zip'>"#,
            b"https://a.test/g?response-content-disposition=attachment;filename=%22x.zip%22",
        ],
        &[
            "http://",
            "https://",
            "href=",
            "\"",
            "'",
            "filename=",
            ")",
            "\u{2026}",
            "\u{130}",
        ],
    )
    .run("clipboard", |b| {
        let s = String::from_utf8_lossy(b).into_owned();
        let c = vdm_core::clipboard::Copied {
            text: s.clone(),
            html: s,
        };
        let l = vdm_core::clipboard::links(&c, &|e| e == "zip" || e == "exe");
        assert!(l.len() <= 200 && l.iter().all(|u| Url::parse(u).is_ok()));
    });
}
