//! Integration tests: drive vdm-testserver with libcurl (the same HTTP stack the
//! engine uses) and check every fault-injection behaviour.

use curl::easy::{Easy, List};
use vdm_testserver::{expected_bytes, TestServer};

struct Resp {
    status: u32,
    headers: Vec<String>,
    body: Vec<u8>,
    error: Option<curl::Error>,
}

impl Resp {
    fn header(&self, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        self.headers.iter().rev().find_map(|h| {
            h.to_ascii_lowercase()
                .starts_with(&prefix)
                .then(|| h[prefix.len()..].trim().to_owned())
        })
    }
}

fn fetch(url: &str, extra: &[&str], f: impl FnOnce(&mut Easy)) -> Resp {
    let mut easy = Easy::new();
    easy.url(url).unwrap();
    let mut list = List::new();
    for h in extra {
        list.append(h).unwrap();
    }
    easy.http_headers(list).unwrap();
    f(&mut easy);
    let mut headers = Vec::new();
    let mut body = Vec::new();
    let error = {
        let mut t = easy.transfer();
        t.header_function(|h| {
            headers.push(String::from_utf8_lossy(h).trim_end().to_owned());
            true
        })
        .unwrap();
        t.write_function(|d| {
            body.extend_from_slice(d);
            Ok(d.len())
        })
        .unwrap();
        t.perform().err()
    };
    let status = easy.response_code().unwrap_or(0);
    Resp {
        status,
        headers,
        body,
        error,
    }
}

fn get(url: &str, extra: &[&str]) -> Resp {
    fetch(url, extra, |_| {})
}

#[test]
fn full_file_matches_expected_content() {
    let s = TestServer::start().unwrap();
    let r = get(&s.url("/file/300000?seed=5"), &[]);
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-length").as_deref(), Some("300000"));
    assert_eq!(r.header("accept-ranges").as_deref(), Some("bytes"));
    assert!(r.header("etag").is_some());
    assert!(r.header("last-modified").is_some());
    assert_eq!(r.body, expected_bytes(5, 0, 0, 300000));
}

#[test]
fn range_request_returns_206_with_correct_slice() {
    let s = TestServer::start().unwrap();
    let r = get(&s.url("/file/100000?seed=2"), &["Range: bytes=1000-1999"]);
    assert_eq!(r.status, 206);
    assert_eq!(
        r.header("content-range").as_deref(),
        Some("bytes 1000-1999/100000")
    );
    assert_eq!(r.body, expected_bytes(2, 0, 1000, 1000));

    let r = get(&s.url("/file/100000?seed=2"), &["Range: bytes=99990-"]);
    assert_eq!(r.status, 206);
    assert_eq!(r.body, expected_bytes(2, 0, 99990, 10));

    let r = get(&s.url("/file/100000"), &["Range: bytes=100000-"]);
    assert_eq!(r.status, 416);
    assert_eq!(r.header("content-range").as_deref(), Some("bytes */100000"));
}

#[test]
fn if_range_mismatch_returns_full_200() {
    let s = TestServer::start().unwrap();
    let url = s.url("/file/5000");
    let etag = get(&url, &[]).header("etag").unwrap();
    let ok = get(&url, &["Range: bytes=10-19", &format!("If-Range: {etag}")]);
    assert_eq!(ok.status, 206);
    let stale = get(
        &url,
        &["Range: bytes=10-19", "If-Range: \"something-else\""],
    );
    assert_eq!(stale.status, 200);
    assert_eq!(stale.body.len(), 5000);
}

#[test]
fn norange_ignores_range_header() {
    let s = TestServer::start().unwrap();
    let r = get(&s.url("/file/4096?norange=1"), &["Range: bytes=0-9"]);
    assert_eq!(r.status, 200);
    assert!(r.header("accept-ranges").is_none());
    assert_eq!(r.body.len(), 4096);
}

#[test]
fn nolength_uses_chunked_encoding() {
    let s = TestServer::start().unwrap();
    let r = get(&s.url("/file/200000?nolength=1&seed=9"), &[]);
    assert_eq!(r.status, 200);
    assert!(r.header("content-length").is_none());
    assert_eq!(r.header("transfer-encoding").as_deref(), Some("chunked"));
    assert_eq!(r.body, expected_bytes(9, 0, 0, 200000));
}

#[test]
fn drop_aborts_mid_body_and_dropfirst_recovers() {
    let s = TestServer::start().unwrap();
    let url = s.url("/file/500000?drop=100000&dropfirst=1&seed=4");
    let first = get(&url, &[]);
    assert!(
        first.error.is_some(),
        "first request must fail mid-transfer"
    );
    assert!(
        first.body.len() >= 100000 && first.body.len() < 500000,
        "got {}",
        first.body.len()
    );
    assert_eq!(
        first.body[..],
        expected_bytes(4, 0, 0, first.body.len())[..]
    );
    let second = get(&url, &[]);
    assert!(second.error.is_none());
    assert_eq!(second.body.len(), 500000);
}

#[test]
fn failfirst_returns_503_then_succeeds() {
    let s = TestServer::start().unwrap();
    let url = s.url("/file/1000?failfirst=2");
    assert_eq!(get(&url, &[]).status, 503);
    let r = get(&url, &[]);
    assert_eq!(r.status, 503);
    assert_eq!(r.header("retry-after").as_deref(), Some("1"));
    assert_eq!(get(&url, &[]).status, 200);
}

#[test]
fn injected_status_codes() {
    let s = TestServer::start().unwrap();
    for code in [404u32, 410, 500, 502] {
        assert_eq!(
            get(&s.url(&format!("/file/10?status={code}")), &[]).status,
            code
        );
    }
}

#[test]
fn rate_limit_is_enforced() {
    let s = TestServer::start().unwrap();
    let t = std::time::Instant::now();
    let r = get(&s.url("/file/100000?rate=200000"), &[]);
    let secs = t.elapsed().as_secs_f64();
    assert_eq!(r.body.len(), 100000);
    assert!(secs >= 0.4, "100 KB at 200 KB/s took only {secs:.2}s");
}

#[test]
fn redirect_chain_is_followed() {
    let s = TestServer::start().unwrap();
    let r = fetch(&s.url("/redirect/3?to=/file/777%3Fseed%3D3"), &[], |e| {
        e.follow_location(true).unwrap();
    });
    assert_eq!(r.status, 200);
    assert_eq!(r.body, expected_bytes(3, 0, 0, 777));
    let hops = s
        .requests()
        .iter()
        .filter(|q| q.uri.starts_with("/redirect/"))
        .count();
    assert_eq!(hops, 3);
}

#[test]
fn basic_auth_required() {
    let s = TestServer::start().unwrap();
    let url = s.url("/auth/basic/64?user=alice&pass=s3cret");
    let r = get(&url, &[]);
    assert_eq!(r.status, 401);
    assert!(r.header("www-authenticate").unwrap().starts_with("Basic"));
    let r = fetch(&url, &[], |e| {
        e.username("alice").unwrap();
        e.password("s3cret").unwrap();
    });
    assert_eq!(r.status, 200);
    assert_eq!(r.body.len(), 64);
}

#[test]
fn expiring_url_returns_403_after_expiry() {
    let s = TestServer::start().unwrap();
    assert_eq!(get(&s.url("/expiring/10?exp=1"), &[]).status, 403);
    assert_eq!(get(&s.url("/expiring/10?exp=99999999999"), &[]).status, 200);
}

#[test]
fn changing_file_changes_content_and_validators() {
    let s = TestServer::start().unwrap();
    let url = s.url("/changing/2048?changeafter=1&seed=8");
    let a = get(&url, &[]);
    let b = get(&url, &[]);
    assert_eq!(a.body, expected_bytes(8, 0, 0, 2048));
    assert_eq!(b.body, expected_bytes(8, 1, 0, 2048));
    assert_ne!(a.header("etag"), b.header("etag"));
    assert_ne!(a.header("last-modified"), b.header("last-modified"));
}

#[test]
fn content_disposition_encodes_unicode_names() {
    let s = TestServer::start().unwrap();
    let r = get(&s.url("/file/1?name=r%C3%A9sum%C3%A9%20v2.pdf"), &[]);
    let cd = r.header("content-disposition").unwrap();
    assert!(cd.contains("filename=\"r_sum_ v2.pdf\""), "{cd}");
    assert!(
        cd.contains("filename*=UTF-8''r%C3%A9sum%C3%A9%20v2%2Epdf"),
        "{cd}"
    );
}

#[test]
fn head_returns_headers_without_body() {
    let s = TestServer::start().unwrap();
    let r = fetch(&s.url("/file/123456"), &[], |e| {
        e.nobody(true).unwrap();
    });
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-length").as_deref(), Some("123456"));
    assert!(r.body.is_empty());
}

#[test]
fn request_log_records_headers() {
    let s = TestServer::start().unwrap();
    get(
        &s.url("/file/10"),
        &[
            "Cookie: a=b",
            "Referer: https://example.test/",
            "User-Agent: vdm-test",
        ],
    );
    let log = s.requests();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].cookie.as_deref(), Some("a=b"));
    assert_eq!(log[0].referer.as_deref(), Some("https://example.test/"));
    assert_eq!(log[0].user_agent.as_deref(), Some("vdm-test"));
}
