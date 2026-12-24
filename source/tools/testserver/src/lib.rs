//! `vdm-testserver`: a controllable HTTP server for testing the download engine.
//!
//! File content is generated deterministically from `(seed, version, offset)`, so a
//! test can verify any downloaded byte range with [`expected_bytes`] without
//! storing large files.
//!
//! # Endpoints
//!
//! | Path | Behaviour |
//! |---|---|
//! | `GET/HEAD /file/{size}` | Deterministic file of `size` bytes |
//! | `GET /changing/{size}?changeafter=K` | Like `/file`, but content and validators change after K requests |
//! | `GET /expiring/{size}?exp=UNIX` | Like `/file` until `exp`, then `403 Forbidden` |
//! | `GET /auth/basic/{size}?user=U&pass=P` | Requires HTTP Basic auth (default `user`/`pass`) |
//! | `GET /redirect/{n}?to=/file/10` | `n` chained redirects, then to `to` (`code=301/302/303/307/308`) |
//! | `GET /control/requests` | Number of requests served so far (plain text) |
//!
//! # Query options for file endpoints
//!
//! | Option | Effect |
//! |---|---|
//! | `seed=N` | Content seed (default 1) |
//! | `name=F` | Send `Content-Disposition: attachment` with filename `F` (RFC 5987 encoded) |
//! | `norange=1` | Ignore `Range`, never send `Accept-Ranges` |
//! | `nolength=1` | Chunked response without `Content-Length` (implies `norange`) |
//! | `rate=B` | Throttle each response to B bytes/second |
//! | `drop=B` | Abort the connection after sending B body bytes |
//! | `dropfirst=K` | Apply `drop` only to the first K requests for this URL |
//! | `shortfirst=K` | First K range requests for this URL get only half of the range (a valid, shorter `206`) |
//! | `failfirst=K` | First K requests for this URL get `503` with `Retry-After: 1` |
//! | `status=C` | Always answer with status C |
//! | `etag=0` / `lm=0` | Omit `ETag` / `Last-Modified` |

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, Response, StatusCode, Uri};
use axum::routing::get;
use axum::Router;
use base64::Engine as _;
use bytes::Bytes;
use futures_util::stream;
use tokio::sync::oneshot;

pub mod ftp;
pub mod socks;

/// Chunk size for generated bodies.
const CHUNK: usize = 64 * 1024;

// ---------------------------------------------------------------------------
// Deterministic content
// ---------------------------------------------------------------------------

fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn block(seed: u64, version: u64, index: u64) -> [u8; 8] {
    let key = seed ^ version.wrapping_mul(0xA24B_AED4_963E_E407);
    splitmix64(key ^ index.wrapping_mul(0x9FB2_1C65_1E98_DF25)).to_le_bytes()
}

/// Fill `buf` with the content of file `(seed, version)` starting at `offset`.
pub fn fill(seed: u64, version: u64, offset: u64, buf: &mut [u8]) {
    let mut pos = offset;
    let mut i = 0;
    while i < buf.len() {
        let b = block(seed, version, pos / 8);
        let within = (pos % 8) as usize;
        let n = (8 - within).min(buf.len() - i);
        buf[i..i + n].copy_from_slice(&b[within..within + n]);
        i += n;
        pos += n as u64;
    }
}

/// The bytes a file served with `seed` and `version` has at `[offset, offset+len)`.
pub fn expected_bytes(seed: u64, version: u64, offset: u64, len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    fill(seed, version, offset, &mut v);
    v
}

// ---------------------------------------------------------------------------
// Server state
// ---------------------------------------------------------------------------

/// One served request, recorded for test assertions.
#[derive(Debug, Clone)]
pub struct RequestRecord {
    pub method: String,
    pub uri: String,
    pub range: Option<String>,
    pub if_range: Option<String>,
    pub authorization: Option<String>,
    pub user_agent: Option<String>,
    pub cookie: Option<String>,
    pub referer: Option<String>,
}

#[derive(Default)]
struct Inner {
    log: Vec<RequestRecord>,
    per_url: HashMap<String, u64>,
    /// Folder served under `/static/` (see `TestServer::serve_dir`).
    static_root: Option<std::path::PathBuf>,
}

/// Responses currently streaming a body, and the highest number seen.
#[derive(Default)]
struct Counters {
    active: AtomicUsize,
    peak: AtomicUsize,
}

struct ActiveGuard(Arc<Counters>);

impl ActiveGuard {
    fn new(c: Arc<Counters>) -> Self {
        let now = c.active.fetch_add(1, Ordering::SeqCst) + 1;
        c.peak.fetch_max(now, Ordering::SeqCst);
        ActiveGuard(c)
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Default)]
struct AppState(Arc<Mutex<Inner>>, Arc<Counters>);

impl AppState {
    /// Records the request and returns how many earlier requests had the same URI.
    fn record(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> u64 {
        let h = |name: header::HeaderName| {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let key = uri.to_string();
        let mut inner = self.0.lock().unwrap_or_else(|p| p.into_inner());
        inner.log.push(RequestRecord {
            method: method.to_string(),
            uri: key.clone(),
            range: h(header::RANGE),
            if_range: h(header::IF_RANGE),
            authorization: h(header::AUTHORIZATION),
            user_agent: h(header::USER_AGENT),
            cookie: h(header::COOKIE),
            referer: h(header::REFERER),
        });
        let c = inner.per_url.entry(key).or_insert(0);
        let prev = *c;
        *c += 1;
        prev
    }
}

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct FileOpts {
    seed: u64,
    name: Option<String>,
    norange: bool,
    nolength: bool,
    rate: Option<u64>,
    drop: Option<u64>,
    dropfirst: Option<u64>,
    shortfirst: u64,
    failfirst: u64,
    status: Option<u16>,
    etag: bool,
    lm: bool,
    changeafter: Option<u64>,
    exp: Option<u64>,
    user: String,
    pass: String,
    /// Require `Proxy-Authorization: Basic base64(<value>)` (value is `user:pass`).
    proxyauth: Option<String>,
}

impl FileOpts {
    fn parse(q: &HashMap<String, String>) -> Self {
        let num = |k: &str| q.get(k).and_then(|v| v.parse::<u64>().ok());
        let flag = |k: &str, default: bool| match q.get(k).map(String::as_str) {
            Some("1") | Some("true") => true,
            Some("0") | Some("false") => false,
            _ => default,
        };
        let nolength = flag("nolength", false);
        FileOpts {
            seed: num("seed").unwrap_or(1),
            name: q.get("name").cloned(),
            norange: flag("norange", false) || nolength,
            nolength,
            rate: num("rate").filter(|r| *r > 0),
            drop: num("drop"),
            dropfirst: num("dropfirst"),
            shortfirst: num("shortfirst").unwrap_or(0),
            failfirst: num("failfirst").unwrap_or(0),
            status: q.get("status").and_then(|v| v.parse::<u16>().ok()),
            etag: flag("etag", true),
            lm: flag("lm", true),
            changeafter: num("changeafter"),
            exp: num("exp"),
            user: q.get("user").cloned().unwrap_or_else(|| "user".into()),
            pass: q.get("pass").cloned().unwrap_or_else(|| "pass".into()),
            proxyauth: q.get("proxyauth").cloned(),
        }
    }
}

// ---------------------------------------------------------------------------
// Range parsing
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
enum RangeReq {
    None,
    /// Inclusive byte range.
    Satisfiable(u64, u64),
    Unsatisfiable,
}

fn parse_range(value: &str, size: u64) -> RangeReq {
    let Some(spec) = value.trim().strip_prefix("bytes=") else {
        return RangeReq::None;
    };
    if spec.contains(',') {
        // Multi-range is legal to ignore (RFC 9110 §14.2).
        return RangeReq::None;
    }
    let Some((a, b)) = spec.split_once('-') else {
        return RangeReq::None;
    };
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        // Suffix range: last N bytes.
        let Ok(n) = b.parse::<u64>() else {
            return RangeReq::None;
        };
        if n == 0 || size == 0 {
            return RangeReq::Unsatisfiable;
        }
        let n = n.min(size);
        return RangeReq::Satisfiable(size - n, size - 1);
    }
    let Ok(start) = a.parse::<u64>() else {
        return RangeReq::None;
    };
    if start >= size {
        return RangeReq::Unsatisfiable;
    }
    let end = if b.is_empty() {
        size - 1
    } else {
        match b.parse::<u64>() {
            Ok(e) if e >= start => e.min(size - 1),
            _ => return RangeReq::None,
        }
    };
    RangeReq::Satisfiable(start, end)
}

// ---------------------------------------------------------------------------
// Body generation
// ---------------------------------------------------------------------------

struct BodyState {
    seed: u64,
    version: u64,
    pos: u64,
    end: u64, // exclusive
    sent: u64,
    drop_at: Option<u64>,
    rate: Option<u64>,
    started: Instant,
    failed: bool,
    _active: Option<ActiveGuard>,
}

fn body_stream(st: BodyState) -> Body {
    let s = stream::unfold(st, |mut st| async move {
        if st.failed || st.pos >= st.end {
            return None;
        }
        if let Some(d) = st.drop_at {
            if st.sent >= d {
                st.failed = true;
                // Let the client drain what was already sent: on Windows a TCP
                // reset discards unread receive-buffer data, which would make the
                // drop point nondeterministic.
                tokio::time::sleep(Duration::from_millis(150)).await;
                let err =
                    std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "injected drop");
                return Some((Err(err), st));
            }
        }
        let mut n = ((st.end - st.pos) as usize).min(CHUNK);
        if let Some(rate) = st.rate {
            // Small chunks keep throttled output smooth (~20 chunks/s).
            n = n.min(((rate / 20).max(1)) as usize);
        }
        if let Some(d) = st.drop_at {
            n = n.min((d - st.sent) as usize).max(1);
        }
        if let Some(rate) = st.rate {
            let due = Duration::from_secs_f64(st.sent as f64 / rate as f64);
            let elapsed = st.started.elapsed();
            if due > elapsed {
                tokio::time::sleep(due - elapsed).await;
            }
        }
        let mut buf = vec![0u8; n];
        fill(st.seed, st.version, st.pos, &mut buf);
        st.pos += n as u64;
        st.sent += n as u64;
        Some((Ok::<Bytes, std::io::Error>(Bytes::from(buf)), st))
    });
    Body::from_stream(s)
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

fn simple(status: StatusCode, msg: &str) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from(msg.to_owned()))
        .unwrap_or_default()
}

fn etag_for(seed: u64, size: u64, version: u64) -> String {
    format!("\"{seed:x}-{size:x}-v{version}\"")
}

fn last_modified_for(version: u64) -> String {
    // 2026-01-01T00:00:00Z plus one day per version.
    let t = UNIX_EPOCH + Duration::from_secs(1_767_225_600 + version * 86_400);
    httpdate::fmt_http_date(t)
}

fn content_disposition(name: &str) -> String {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && c != '"' && c != '\\' && !c.is_ascii_control() {
                c
            } else {
                '_'
            }
        })
        .collect();
    let enc = utf8_percent_encode(name, NON_ALPHANUMERIC);
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{enc}")
}

#[allow(clippy::too_many_arguments)]
fn serve_file(
    method: &Method,
    headers: &HeaderMap,
    size: u64,
    opts: &FileOpts,
    prior: u64,
    version: u64,
    counters: Arc<Counters>,
) -> Response<Body> {
    if let Some(pa) = &opts.proxyauth {
        let want = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(pa)
        );
        let got = headers
            .get(header::PROXY_AUTHORIZATION)
            .and_then(|v| v.to_str().ok());
        if got != Some(want.as_str()) {
            let mut r = simple(
                StatusCode::PROXY_AUTHENTICATION_REQUIRED,
                "proxy authentication required",
            );
            r.headers_mut().insert(
                header::PROXY_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"vdm-proxy\""),
            );
            return r;
        }
    }
    if let Some(code) = opts.status {
        let status = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        return simple(status, "injected status");
    }
    if prior < opts.failfirst {
        let mut r = simple(
            StatusCode::SERVICE_UNAVAILABLE,
            "injected temporary failure",
        );
        r.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return r;
    }

    let etag = etag_for(opts.seed, size, version);
    let lm = last_modified_for(version);

    // If-Range: only honour Range when the validator still matches.
    let mut range_hdr = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    if let Some(ir) = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok()) {
        let ok = (opts.etag && ir == etag) || (opts.lm && ir == lm);
        if !ok {
            range_hdr = None;
        }
    }
    let range = if opts.norange {
        RangeReq::None
    } else {
        range_hdr.map_or(RangeReq::None, |r| parse_range(r, size))
    };

    let mut b = Response::builder();
    if opts.etag {
        b = b.header(header::ETAG, &etag);
    }
    if opts.lm {
        b = b.header(header::LAST_MODIFIED, &lm);
    }
    if !opts.norange {
        b = b.header(header::ACCEPT_RANGES, "bytes");
    }
    b = b.header(header::CONTENT_TYPE, "application/octet-stream");
    if let Some(name) = &opts.name {
        b = b.header(header::CONTENT_DISPOSITION, content_disposition(name));
    }

    let (status, start, end_incl) = match range {
        RangeReq::Unsatisfiable => {
            return b
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{size}"))
                .body(Body::empty())
                .unwrap_or_default();
        }
        RangeReq::Satisfiable(s, e) if prior < opts.shortfirst => {
            (StatusCode::PARTIAL_CONTENT, s, s + (e - s) / 2)
        }
        RangeReq::Satisfiable(s, e) => (StatusCode::PARTIAL_CONTENT, s, e),
        RangeReq::None => (StatusCode::OK, 0, size.saturating_sub(1)),
    };
    let len = if size == 0 { 0 } else { end_incl - start + 1 };
    b = b.status(status);
    if status == StatusCode::PARTIAL_CONTENT {
        b = b.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end_incl}/{size}"),
        );
    }
    if !opts.nolength {
        b = b.header(header::CONTENT_LENGTH, len);
    }
    if method == Method::HEAD {
        return b.body(Body::empty()).unwrap_or_default();
    }
    let drop_applies = opts.dropfirst.is_none_or(|k| prior < k);
    let st = BodyState {
        seed: opts.seed,
        version,
        pos: start,
        end: start + len,
        sent: 0,
        drop_at: if drop_applies { opts.drop } else { None },
        rate: opts.rate,
        started: Instant::now(),
        failed: false,
        _active: Some(ActiveGuard::new(counters)),
    };
    b.body(body_stream(st)).unwrap_or_default()
}

async fn h_file(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(size): Path<u64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    let prior = app.record(&method, &uri, &headers);
    let opts = FileOpts::parse(&q);
    serve_file(&method, &headers, size, &opts, prior, 0, app.1.clone())
}

async fn h_changing(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(size): Path<u64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    let prior = app.record(&method, &uri, &headers);
    let opts = FileOpts::parse(&q);
    let version = match opts.changeafter {
        Some(k) if prior >= k => 1,
        _ => 0,
    };
    serve_file(
        &method,
        &headers,
        size,
        &opts,
        prior,
        version,
        app.1.clone(),
    )
}

async fn h_expiring(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(size): Path<u64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    let prior = app.record(&method, &uri, &headers);
    let opts = FileOpts::parse(&q);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if opts.exp.is_some_and(|exp| now > exp) {
        return simple(StatusCode::FORBIDDEN, "link expired");
    }
    serve_file(&method, &headers, size, &opts, prior, 0, app.1.clone())
}

async fn h_basic(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(size): Path<u64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    let prior = app.record(&method, &uri, &headers);
    let opts = FileOpts::parse(&q);
    let want = format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", opts.user, opts.pass))
    );
    let got = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if got != Some(want.as_str()) {
        let mut r = simple(StatusCode::UNAUTHORIZED, "authentication required");
        r.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"vdm-test\""),
        );
        return r;
    }
    serve_file(&method, &headers, size, &opts, prior, 0, app.1.clone())
}

async fn h_redirect(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(n): Path<u32>,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    let to = q.get("to").cloned().unwrap_or_else(|| "/file/1024".into());
    if !to.starts_with('/') {
        return simple(StatusCode::BAD_REQUEST, "'to' must be a local path");
    }
    let code = q
        .get("code")
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(302);
    let status = match code {
        301 | 302 | 303 | 307 | 308 => StatusCode::from_u16(code).unwrap_or(StatusCode::FOUND),
        _ => StatusCode::FOUND,
    };
    let location = if n <= 1 {
        to
    } else {
        use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
        format!(
            "/redirect/{}?code={code}&to={}",
            n - 1,
            utf8_percent_encode(&to, NON_ALPHANUMERIC)
        )
    };
    Response::builder()
        .status(status)
        .header(header::LOCATION, location)
        .body(Body::empty())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Synthetic HLS (deterministic content; see `hls_*` helpers for expected bytes)
// ---------------------------------------------------------------------------

/// Key served at `/hls/key` for encrypted test streams.
pub const HLS_KEY: [u8; 16] = *b"vdm-test-aes-key";

/// Plain content of segment `i` (each `size` bytes) of stream `seed`.
pub fn hls_segment_bytes(seed: u64, i: u64, size: usize) -> Vec<u8> {
    expected_bytes(seed, 0, i * size as u64, size)
}

/// Content of the init segment (fragmented MP4 streams).
pub fn hls_init_bytes(seed: u64) -> Vec<u8> {
    expected_bytes(seed, 2, 0, 1000)
}

fn q_num(q: &HashMap<String, String>, k: &str, d: u64) -> u64 {
    q.get(k).and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// `/hls/media.m3u8?segs=N&size=S&seed=K[&enc=1][&init=1][&rate=B][&failseg=I][&live=1][&drm=1]`
async fn h_hls_media(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    let (segs, size, seed) = (
        q_num(&q, "segs", 4),
        q_num(&q, "size", 10000),
        q_num(&q, "seed", 1),
    );
    let mut extra = String::new();
    if let Some(r) = q.get("rate") {
        extra.push_str(&format!("&rate={r}"));
    }
    let mut body = String::from(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n",
    );
    if q.get("drm").map(String::as_str) == Some("1") {
        body.push_str("#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n");
    }
    if q.get("init").map(String::as_str) == Some("1") {
        body.push_str(&format!("#EXT-X-MAP:URI=\"/hls/init?seed={seed}\"\n"));
    }
    if q.get("enc").map(String::as_str) == Some("1") {
        body.push_str("#EXT-X-KEY:METHOD=AES-128,URI=\"/hls/key\"\n");
    }
    let failseg = q.get("failseg").and_then(|v| v.parse::<u64>().ok());
    for i in 0..segs {
        let fail = if failseg == Some(i) {
            "&failfirst=1"
        } else {
            ""
        };
        let enc = if q.get("enc").map(String::as_str) == Some("1") {
            "&enc=1"
        } else {
            ""
        };
        body.push_str(&format!(
            "#EXTINF:4.0,\n/hls/seg/{i}?size={size}&seed={seed}{enc}{extra}{fail}\n"
        ));
    }
    if q.get("live").map(String::as_str) != Some("1") {
        body.push_str("#EXT-X-ENDLIST\n");
    }
    Response::builder()
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap_or_default()
}

/// Master playlist with two variants and a separate English audio rendition.
async fn h_hls_master(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    let (segs, size, seed) = (
        q_num(&q, "segs", 4),
        q_num(&q, "size", 10000),
        q_num(&q, "seed", 1),
    );
    let body = format!(
        "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"/hls/media.m3u8?segs={segs}&size={size}&seed={a}\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,AUDIO=\"aud\"\n/hls/media.m3u8?segs={segs}&size={size}&seed={lo}\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,AUDIO=\"aud\"\n/hls/media.m3u8?segs={segs}&size={size}&seed={hi}\n",
        a = seed + 100,
        lo = seed,
        hi = seed + 1
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "application/vnd.apple.mpegurl")
        .body(Body::from(body))
        .unwrap_or_default()
}

async fn h_hls_segment(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(i): Path<u64>,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    let prior = app.record(&method, &uri, &headers);
    if prior < q_num(&q, "failfirst", 0) {
        return simple(
            StatusCode::SERVICE_UNAVAILABLE,
            "injected temporary failure",
        );
    }
    let (size, seed) = (q_num(&q, "size", 10000) as usize, q_num(&q, "seed", 1));
    let mut data = hls_segment_bytes(seed, i, size);
    if q.get("enc").map(String::as_str) == Some("1") {
        use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        let mut iv = [0u8; 16];
        iv[8..].copy_from_slice(&i.to_be_bytes()); // default IV = media sequence
        data = cbc::Encryptor::<aes::Aes128>::new(&HLS_KEY.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(&data);
    }
    if let Some(rate) = q
        .get("rate")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|r| *r > 0)
    {
        tokio::time::sleep(Duration::from_secs_f64(data.len() as f64 / rate as f64)).await;
    }
    Response::builder()
        .header(header::CONTENT_TYPE, "video/mp2t")
        .body(Body::from(data))
        .unwrap_or_default()
}

async fn h_hls_init(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    Response::builder()
        .header(header::CONTENT_TYPE, "video/mp4")
        .body(Body::from(hls_init_bytes(q_num(&q, "seed", 1))))
        .unwrap_or_default()
}

/// A web page that loads a stream after a moment (for browser-extension tests).
/// `src` = stream address (default: a 6-segment single-track playlist).
async fn h_hls_page(Query(q): Query<HashMap<String, String>>) -> Response<Body> {
    let src = q
        .get("src")
        .cloned()
        .unwrap_or_else(|| "/hls/media.m3u8?segs=6&size=50000&seed=72".into());
    let src = serde_json_string(&src);
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Stream test page</title></head>\
<body style=\"font:16px sans-serif\"><h1>Stream test page</h1><p id=\"s\">loading…</p>\
<script>setTimeout(() => fetch({src}).then(r => r.text()).then(t => document.getElementById('s').textContent = 'loaded ' + t.length + ' bytes'), 2500);</script>\
</body></html>"
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Body::from(html))
        .unwrap_or_default()
}

/// A JavaScript string literal (quotes and escapes) for `s`.
fn serde_json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

async fn h_hls_key(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    Response::builder()
        .body(Body::from(HLS_KEY.to_vec()))
        .unwrap_or_default()
}

/// Files from the folder given to `TestServer::serve_dir` (no ranges; tests only).
async fn h_static(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(path): Path<String>,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    let root = app
        .0
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .static_root
        .clone();
    let Some(root) = root else {
        return simple(StatusCode::NOT_FOUND, "no static folder");
    };
    // Only plain relative names; nothing outside the folder.
    let rel = std::path::Path::new(&path);
    if rel
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return simple(StatusCode::BAD_REQUEST, "bad path");
    }
    let Ok(data) = std::fs::read(root.join(rel)) else {
        return simple(StatusCode::NOT_FOUND, "not found");
    };
    let ct = match rel.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "m3u8" => "application/vnd.apple.mpegurl",
        "mpd" => "application/dash+xml",
        "ts" => "video/mp2t",
        "mp4" | "m4s" => "video/mp4",
        "m4a" => "audio/mp4",
        "vtt" => "text/vtt",
        "html" => "text/html; charset=utf-8",
        "css" => "text/css",
        "js" => "text/javascript",
        "txt" => "text/plain",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        _ => "application/octet-stream",
    };
    // Validators, so "only new/changed" checks can be tested: the ETag is a
    // hash of the content.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in &data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    Response::builder()
        .header(header::CONTENT_TYPE, ct)
        .header(header::ETAG, format!("\"{h:016x}\""))
        .body(Body::from(data))
        .unwrap_or_default()
}

/// `<static folder>/robots.txt` at the server root, when it exists.
/// A page that signs its visitor in at once (sets a session cookie).
async fn h_login() -> impl axum::response::IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/html"),
            (header::SET_COOKIE, "sid=test; Path=/; HttpOnly"),
        ],
        "<!DOCTYPE html><title>Members</title><h1>Signed in</h1>",
    )
}

async fn h_robots(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    let root = app
        .0
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .static_root
        .clone();
    match root.and_then(|r| std::fs::read(r.join("robots.txt")).ok()) {
        Some(data) => Response::builder()
            .header(header::CONTENT_TYPE, "text/plain")
            .body(Body::from(data))
            .unwrap_or_default(),
        None => simple(StatusCode::NOT_FOUND, "no robots.txt"),
    }
}

/// A Windows Media file of the static folder as an MMS-over-HTTP stream: the
/// first request gets the header, the one with `xPlayStrm=1` also the packets.
async fn h_mms(
    State(app): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response<Body> {
    app.record(&method, &uri, &headers);
    let root = app
        .0
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .static_root
        .clone();
    let data = match root {
        Some(r) if !name.contains(['/', '\\', ':']) && name != ".." => {
            std::fs::read(r.join(&name)).ok()
        }
        _ => None,
    };
    let play = headers
        .get_all("pragma")
        .iter()
        .any(|v| v.as_bytes().windows(11).any(|w| w == b"xPlayStrm=1"));
    let Some(body) = data.as_deref().and_then(|d| mms_chunks(d, play)) else {
        return simple(StatusCode::NOT_FOUND, "no such stream");
    };
    Response::builder()
        .header(header::CONTENT_TYPE, "application/x-mms-framed")
        .header(header::PRAGMA, "no-cache,client-id=1")
        .body(Body::from(body))
        .unwrap_or_default()
}

/// Frame an ASF file as `$H` (header), `$D` (packets) and `$E` (end) chunks.
fn mms_chunks(asf: &[u8], play: bool) -> Option<Vec<u8>> {
    const FILE_PROPERTIES: [u8; 16] = [
        0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53,
        0x65,
    ];
    let u64_at = |o: usize| -> Option<usize> {
        let b: [u8; 8] = asf.get(o..o + 8)?.try_into().ok()?;
        usize::try_from(u64::from_le_bytes(b)).ok()
    };
    let head = u64_at(16)?;
    let start = head.checked_add(50)?;
    let props = asf
        .get(..head)?
        .windows(16)
        .position(|w| w == FILE_PROPERTIES)?;
    let packet = u32::from_le_bytes(asf.get(props + 92..props + 96)?.try_into().ok()?) as usize;
    let end = head.checked_add(u64_at(head + 16)?)?.min(asf.len());
    let mut out = Vec::new();
    let mut chunk = |kind: u8, seq: u32, body: &[u8]| {
        let len = (body.len() + 8) as u16;
        out.extend_from_slice(&[b'$', kind]);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&[0, 0x0C]);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(body);
    };
    chunk(b'H', 0, asf.get(..start)?);
    if play && packet > 0 {
        for (i, p) in asf.get(start..end)?.chunks(packet).enumerate() {
            chunk(b'D', i as u32, p);
        }
        out.extend_from_slice(&[b'$', b'E', 4, 0, 0, 0, 0, 0]);
    }
    Some(out)
}

async fn h_count(State(app): State<AppState>) -> Result<String, Infallible> {
    let n = app.0.lock().map(|i| i.log.len()).unwrap_or(0);
    Ok(n.to_string())
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/file/{size}", get(h_file))
        .route("/changing/{size}", get(h_changing))
        .route("/expiring/{size}", get(h_expiring))
        .route("/auth/basic/{size}", get(h_basic))
        .route("/redirect/{n}", get(h_redirect))
        .route("/control/requests", get(h_count))
        .route("/hls/media.m3u8", get(h_hls_media))
        .route("/hls/master.m3u8", get(h_hls_master))
        .route("/hls/seg/{i}", get(h_hls_segment))
        .route("/hls/init", get(h_hls_init))
        .route("/hls/key", get(h_hls_key))
        .route("/hls/page", get(h_hls_page))
        .route("/static/{*path}", get(h_static))
        .route("/robots.txt", get(h_robots))
        .route("/mms/{name}", get(h_mms))
        .route("/login", get(h_login))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Public handle
// ---------------------------------------------------------------------------

/// A running test server. Dropping it shuts the server down.
pub struct TestServer {
    addr: SocketAddr,
    state: AppState,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestServer {
    /// Start a server on `127.0.0.1:<random port>` in a background thread with
    /// its own Tokio runtime. Suitable for synchronous tests.
    pub fn start() -> std::io::Result<Self> {
        Self::start_on("127.0.0.1:0".parse().expect("valid addr"))
    }

    /// Start on a specific address in a background thread.
    pub fn start_on(addr: SocketAddr) -> std::io::Result<Self> {
        let std_listener = std::net::TcpListener::bind(addr)?;
        std_listener.set_nonblocking(true)?;
        let addr = std_listener.local_addr()?;
        let state = AppState::default();
        let app = router(state.clone());
        let (tx, rx) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vdm-testserver".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(4)
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        eprintln!("vdm-testserver: runtime error: {e}");
                        return;
                    }
                };
                rt.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(std_listener) {
                        Ok(l) => l,
                        Err(e) => {
                            eprintln!("vdm-testserver: listener error: {e}");
                            return;
                        }
                    };
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(async {
                            let _ = rx.await;
                        })
                        .await;
                });
            })?;
        Ok(TestServer {
            addr,
            state,
            shutdown: Some(tx),
            thread: Some(thread),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Absolute URL for a path such as `/file/1024?seed=3`.
    /// Serve the files of `dir` under `/static/` (and its `robots.txt` at `/robots.txt`).
    pub fn serve_dir(&self, dir: impl Into<std::path::PathBuf>) {
        self.state
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .static_root = Some(dir.into());
    }

    pub fn url(&self, path_and_query: &str) -> String {
        format!("http://{}{}", self.addr, path_and_query)
    }

    /// Snapshot of all requests served so far.
    /// Highest number of responses that were streaming at the same time.
    pub fn peak_concurrency(&self) -> usize {
        self.state.1.peak.load(Ordering::SeqCst)
    }

    pub fn reset_peak(&self) {
        self.state.1.peak.store(0, Ordering::SeqCst);
    }

    pub fn requests(&self) -> Vec<RequestRecord> {
        self.state
            .0
            .lock()
            .map(|i| i.log.clone())
            .unwrap_or_default()
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Serve on an existing Tokio runtime until `shutdown` resolves. Used by the binary.
pub async fn serve(
    listener: tokio::net::TcpListener,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    serve_with(listener, None, shutdown).await
}

/// Like [`serve`], also serving `static_root` under `/static/`.
pub async fn serve_with(
    listener: tokio::net::TcpListener,
    static_root: Option<std::path::PathBuf>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let state = AppState::default();
    state
        .0
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .static_root = static_root;
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_is_offset_consistent() {
        let whole = expected_bytes(7, 0, 0, 1000);
        for start in [0usize, 1, 7, 8, 9, 333, 999] {
            let part = expected_bytes(7, 0, start as u64, 1000 - start);
            assert_eq!(&whole[start..], &part[..], "offset {start}");
        }
    }

    #[test]
    fn versions_and_seeds_differ() {
        assert_ne!(expected_bytes(1, 0, 0, 64), expected_bytes(1, 1, 0, 64));
        assert_ne!(expected_bytes(1, 0, 0, 64), expected_bytes(2, 0, 0, 64));
    }

    #[test]
    fn range_parsing() {
        assert_eq!(
            parse_range("bytes=0-99", 1000),
            RangeReq::Satisfiable(0, 99)
        );
        assert_eq!(
            parse_range("bytes=500-", 1000),
            RangeReq::Satisfiable(500, 999)
        );
        assert_eq!(
            parse_range("bytes=-100", 1000),
            RangeReq::Satisfiable(900, 999)
        );
        assert_eq!(
            parse_range("bytes=900-5000", 1000),
            RangeReq::Satisfiable(900, 999)
        );
        assert_eq!(parse_range("bytes=1000-", 1000), RangeReq::Unsatisfiable);
        assert_eq!(parse_range("bytes=5-2", 1000), RangeReq::None);
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), RangeReq::None);
        assert_eq!(parse_range("items=0-1", 1000), RangeReq::None);
    }
}
