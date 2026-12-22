//! End-to-end engine tests against vdm-testserver. Every completed file is
//! compared byte-for-byte with the server's deterministic content.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vdm_engine::{
    Checksum, DownloadError, DownloadState, Engine, EngineConfig, MemPersist, Status,
};
use vdm_testserver::{expected_bytes, TestServer};

fn cfg() -> EngineConfig {
    EngineConfig {
        retry_base: Duration::from_millis(50),
        retry_max: Duration::from_millis(400),
        checkpoint_interval: Duration::from_millis(200),
        min_split: 64 * 1024,
        connect_timeout: Duration::from_secs(5),
        stall_timeout: Duration::from_secs(10),
        ..EngineConfig::default()
    }
}

struct Run {
    state: DownloadState,
    persist: Arc<MemPersist>,
}

fn download(dir: &Path, url: String, conns: u32, tweak: impl FnOnce(&mut DownloadState)) -> Run {
    let persist = Arc::new(MemPersist::default());
    let engine = Engine::new(cfg(), persist.clone());
    let mut st = DownloadState::new(url, dir);
    st.id = 1;
    st.max_connections = conns;
    tweak(&mut st);
    let state = engine.start(st).wait();
    Run { state, persist }
}

fn assert_file(state: &DownloadState, seed: u64, version: u64, size: usize) {
    assert_eq!(state.status, Status::Completed, "error: {:?}", state.error);
    let path = state.final_path.as_ref().expect("final path");
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len(), size, "size");
    assert!(
        data == expected_bytes(seed, version, 0, size),
        "content mismatch"
    );
    assert!(state.temp_path.is_none());
}

fn ranged_requests(s: &TestServer) -> Vec<String> {
    s.requests().into_iter().filter_map(|r| r.range).collect()
}

#[test]
fn multi_connection_download_is_byte_exact() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 8 * 1024 * 1024;
    let r = download(
        d.path(),
        s.url(&format!("/file/{size}?seed=3&rate=4000000")),
        8,
        |_| {},
    );
    assert_file(&r.state, 3, 0, size);
    assert_eq!(
        r.state.final_path.as_ref().unwrap().file_name().unwrap(),
        size.to_string().as_str()
    );
    let ranges = ranged_requests(&s);
    assert!(
        ranges.len() >= 4,
        "expected several connections, got {ranges:?}"
    );
    assert!(r.state.resumable);
}

#[test]
fn dynamic_segmentation_speeds_up_per_connection_throttled_server() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    // Each connection is limited to 1 MB/s; one connection would need 4 s.
    let size = 4_000_000;
    let t = Instant::now();
    let r = download(
        d.path(),
        s.url(&format!("/file/{size}?seed=4&rate=1000000")),
        8,
        |_| {},
    );
    let secs = t.elapsed().as_secs_f64();
    assert_file(&r.state, 4, 0, size);
    assert!(secs < 2.5, "8 connections took {secs:.2}s");
}

#[test]
fn server_without_range_support_uses_one_connection() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 2 * 1024 * 1024;
    let r = download(
        d.path(),
        s.url(&format!("/file/{size}?seed=5&norange=1")),
        8,
        |_| {},
    );
    assert_file(&r.state, 5, 0, size);
    assert!(!r.state.resumable);
    assert_eq!(s.requests().len(), 1);
}

#[test]
fn unknown_length_chunked_download() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 1_500_000;
    let r = download(
        d.path(),
        s.url(&format!("/file/{size}?seed=6&nolength=1")),
        4,
        |_| {},
    );
    assert_file(&r.state, 6, 0, size);
    assert_eq!(r.state.total_size, Some(size as u64));
}

#[test]
fn dropped_connections_are_retried_and_resumed() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 3 * 1024 * 1024;
    let r = download(
        d.path(),
        s.url(&format!("/file/{size}?seed=7&drop=300000&dropfirst=1")),
        1,
        |_| {},
    );
    assert_file(&r.state, 7, 0, size);
    let ranges = ranged_requests(&s);
    assert!(ranges.len() >= 2, "{ranges:?}");
    assert!(
        ranges.iter().skip(1).all(|r| !r.starts_with("bytes=0-")),
        "retry must resume, not restart: {ranges:?}"
    );
}

#[test]
fn non_resumable_download_restarts_after_drop() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 1024 * 1024;
    let r = download(
        d.path(),
        s.url(&format!(
            "/file/{size}?seed=8&norange=1&drop=200000&dropfirst=1"
        )),
        4,
        |_| {},
    );
    assert_file(&r.state, 8, 0, size);
}

#[test]
fn temporary_503_is_retried() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let r = download(
        d.path(),
        s.url("/file/100000?seed=9&failfirst=2"),
        2,
        |_| {},
    );
    assert_file(&r.state, 9, 0, 100000);
}

#[test]
fn http_404_fails_without_leaving_files() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let r = download(d.path(), s.url("/file/100?status=404"), 4, |_| {});
    assert_eq!(r.state.status, Status::Failed);
    assert_eq!(r.state.error, Some(DownloadError::HttpStatus(404)));
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
}

#[test]
fn expired_link_fails_with_403() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let r = download(d.path(), s.url("/expiring/100?exp=1"), 1, |_| {});
    assert_eq!(r.state.error, Some(DownloadError::HttpStatus(403)));
}

#[test]
fn retries_are_bounded() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let engine = Engine::new(
        EngineConfig {
            max_retries: 2,
            ..cfg()
        },
        persist,
    );
    let mut st = DownloadState::new(s.url("/file/100?status=503"), d.path());
    st.id = 1;
    let r = engine.start(st).wait();
    assert!(
        matches!(r.error, Some(DownloadError::RetriesExhausted(_))),
        "{:?}",
        r.error
    );
    assert_eq!(s.requests().len(), 3);
}

fn pause_after(engine: &Engine, st: DownloadState, wait: Duration) -> DownloadState {
    let h = engine.start(st);
    std::thread::sleep(wait);
    h.pause();
    h.wait()
}

fn assert_checkpoint_on_disk(state: &DownloadState, seed: u64, version: u64) {
    let temp = state.temp_path.as_ref().expect("part file");
    let data = std::fs::read(temp).unwrap();
    for s in &state.segments {
        let (a, b) = (s.start as usize, s.pos as usize);
        assert!(
            data[a..b] == expected_bytes(seed, version, s.start, b - a)[..],
            "checkpointed bytes {a}..{b} are not on disk"
        );
    }
}

/// A slow connection shows progress long before its write buffer is full.
#[test]
fn slow_connection_reports_progress() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let mut st = DownloadState::new(s.url("/file/900000?seed=15&rate=100000"), d.path());
    st.max_connections = 1;
    let config = EngineConfig {
        write_buffer: 1024 * 1024,
        ..cfg()
    };
    let h = Engine::new(config, Arc::new(MemPersist::default())).start(st);
    std::thread::sleep(Duration::from_secs(3));
    let seen = h.progress().downloaded;
    h.pause();
    let paused = h.wait();
    assert!(seen > 0 && seen < 900_000, "progress after 3 s: {seen}");
    assert_checkpoint_on_disk(&paused, 15, 0);
}

/// Pause mid-download, check that everything the checkpoint claims is really on
/// disk, then resume with a new engine (as after an app restart).
#[test]
fn pause_and_resume_after_restart() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 6_000_000;
    let url = s.url(&format!("/file/{size}?seed=10&rate=1500000"));
    let persist = Arc::new(MemPersist::default());
    let mut st = DownloadState::new(url, d.path());
    st.id = 7;
    st.max_connections = 2;
    let paused = pause_after(
        &Engine::new(cfg(), persist.clone()),
        st,
        Duration::from_millis(900),
    );
    assert_eq!(paused.status, Status::Paused, "{:?}", paused.error);
    let done_before = paused.downloaded();
    assert!(
        done_before > 0 && (done_before as usize) < size,
        "downloaded {done_before}"
    );
    assert_checkpoint_on_disk(&paused, 10, 0);
    assert_eq!(
        persist.last().unwrap(),
        paused,
        "store holds the final checkpoint"
    );

    let before = s.requests().len();
    // "Restart": brand-new engine, state loaded from the store.
    let resumed = Engine::new(cfg(), Arc::new(MemPersist::default()))
        .start(persist.last().unwrap())
        .wait();
    assert_file(&resumed, 10, 0, size);
    let new_ranges: Vec<_> = s
        .requests()
        .into_iter()
        .skip(before)
        .filter_map(|r| r.range)
        .collect();
    assert!(!new_ranges.is_empty());
    assert!(
        new_ranges.iter().all(|r| r != "bytes=0-"),
        "resume must not restart: {new_ranges:?}"
    );
    assert!(
        s.requests()
            .iter()
            .skip(before)
            .all(|r| r.if_range.is_some()),
        "resume uses If-Range"
    );
}

#[test]
fn changed_remote_file_is_detected_with_validators() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let mut st = DownloadState::new(
        s.url("/changing/4000000?seed=11&changeafter=1&rate=1000000"),
        d.path(),
    );
    st.id = 1;
    st.max_connections = 1;
    let paused = pause_after(
        &Engine::new(cfg(), persist.clone()),
        st,
        Duration::from_millis(500),
    );
    assert_eq!(paused.status, Status::Paused);
    let r = Engine::new(cfg(), persist).start(paused).wait();
    assert_eq!(r.status, Status::Failed);
    assert_eq!(r.error, Some(DownloadError::RemoteChanged));
}

#[test]
fn changed_remote_file_is_detected_without_validators() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let url = s.url("/changing/4000000?seed=12&changeafter=1&rate=1000000&etag=0&lm=0");
    let mut st = DownloadState::new(url, d.path());
    st.id = 1;
    st.max_connections = 1;
    let paused = pause_after(
        &Engine::new(cfg(), persist.clone()),
        st,
        Duration::from_millis(500),
    );
    assert_eq!(paused.status, Status::Paused);
    assert!(paused.validators.is_empty());
    let r = Engine::new(cfg(), persist).start(paused).wait();
    assert_eq!(
        r.error,
        Some(DownloadError::RemoteChanged),
        "overlap check must catch the change"
    );
}

#[test]
fn unchanged_file_without_validators_resumes_via_overlap_check() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let size = 3_000_000;
    let mut st = DownloadState::new(
        s.url(&format!("/file/{size}?seed=13&rate=1000000&etag=0&lm=0")),
        d.path(),
    );
    st.id = 1;
    st.max_connections = 2;
    let paused = pause_after(
        &Engine::new(cfg(), persist.clone()),
        st,
        Duration::from_millis(600),
    );
    assert_eq!(paused.status, Status::Paused);
    let before = s.requests().len();
    let r = Engine::new(cfg(), persist).start(paused.clone()).wait();
    assert_file(&r, 13, 0, size);
    // At least one resumed request started below its checkpoint (the overlap).
    let resumed_ranges: Vec<_> = s
        .requests()
        .into_iter()
        .skip(before)
        .filter_map(|r| r.range)
        .collect();
    let starts: Vec<u64> = resumed_ranges
        .iter()
        .filter_map(|r| r.strip_prefix("bytes=")?.split('-').next()?.parse().ok())
        .collect();
    assert!(
        paused
            .segments
            .iter()
            .any(|seg| !seg.is_done() && starts.contains(&(seg.pos - 16 * 1024))),
        "expected overlap request; checkpoint {:?}, requests {resumed_ranges:?}",
        paused.segments
    );
}

#[test]
fn missing_part_file_restarts_cleanly() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let size = 2_000_000;
    let mut st = DownloadState::new(
        s.url(&format!("/file/{size}?seed=14&rate=1000000")),
        d.path(),
    );
    st.id = 1;
    st.max_connections = 1;
    let paused = pause_after(
        &Engine::new(cfg(), persist.clone()),
        st,
        Duration::from_millis(400),
    );
    assert_eq!(paused.status, Status::Paused, "{paused:?}");
    std::fs::remove_file(paused.temp_path.as_ref().unwrap()).unwrap();
    let r = Engine::new(cfg(), persist).start(paused).wait();
    assert_file(&r, 14, 0, size);
}

#[test]
fn redirects_and_content_disposition_name() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let url = s.url(
        "/redirect/2?to=%2Ffile%2F1000%3Fseed%3D15%26name%3DQ4%2520R%25C3%25A9sum%25C3%25A9.pdf",
    );
    let r = download(d.path(), url, 2, |_| {});
    assert_file(&r.state, 15, 0, 1000);
    assert_eq!(
        r.state.final_path.unwrap().file_name().unwrap(),
        "Q4 Résumé.pdf"
    );
    assert!(r.state.final_url.unwrap().contains("/file/1000"));
}

#[test]
fn existing_file_is_never_overwritten() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("data.bin"), b"keep me").unwrap();
    let r = download(d.path(), s.url("/file/5000?seed=16"), 2, |st| {
        st.file_name = Some("data.bin".into());
        st.user_file_name = true;
    });
    assert_file(&r.state, 16, 0, 5000);
    assert_eq!(
        r.state.final_path.as_ref().unwrap().file_name().unwrap(),
        "data (2).bin"
    );
    assert_eq!(
        std::fs::read(d.path().join("data.bin")).unwrap(),
        b"keep me"
    );
}

#[test]
fn checksum_is_verified() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    // SHA-256 of the 1000-byte file with seed 17.
    use sha2::Digest;
    let good: String = sha2::Sha256::digest(expected_bytes(17, 0, 0, 1000))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let r = download(d.path(), s.url("/file/1000?seed=17"), 1, |st| {
        st.checksum = Checksum::parse(&good);
    });
    assert_file(&r.state, 17, 0, 1000);

    let bad = format!("sha256:{}", "0".repeat(64));
    let r = download(d.path(), s.url("/file/1000?seed=17"), 1, |st| {
        st.checksum = Checksum::parse(&bad);
    });
    assert_eq!(r.state.status, Status::Failed);
    assert!(matches!(
        r.state.error,
        Some(DownloadError::ChecksumMismatch { .. })
    ));
    assert!(
        r.state.temp_path.as_ref().unwrap().exists(),
        "part file kept for inspection"
    );
}

#[test]
fn zero_length_file() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let r = download(d.path(), s.url("/file/0?name=empty.txt"), 4, |_| {});
    assert_file(&r.state, 1, 0, 0);
    assert_eq!(
        r.state.final_path.unwrap().file_name().unwrap(),
        "empty.txt"
    );
}

#[test]
fn basic_auth_credentials_are_sent() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let r = download(
        d.path(),
        s.url("/auth/basic/300000?seed=18&user=ann&pass=pw"),
        4,
        |st| {
            st.request.username = Some("ann".into());
            st.request.password = Some("pw".into());
        },
    );
    assert_file(&r.state, 18, 0, 300000);
    let no_creds = download(
        d.path(),
        s.url("/auth/basic/10?user=ann&pass=pw"),
        1,
        |_| {},
    );
    assert_eq!(no_creds.state.error, Some(DownloadError::HttpStatus(401)));
}

#[test]
fn custom_headers_cookie_referer_and_user_agent_are_sent() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let r = download(d.path(), s.url("/file/10"), 1, |st| {
        st.request.cookie = Some("sid=abc".into());
        st.request.referer = Some("https://origin.test/page".into());
        st.request.user_agent = Some("TestAgent/1".into());
        st.request.headers.push(("Range".into(), "bytes=5-".into())); // must be ignored
        st.request
            .headers
            .push(("X-Evil\r\nInjected".into(), "1".into())); // must be dropped
    });
    assert_file(&r.state, 1, 0, 10);
    let req = &s.requests()[0];
    assert_eq!(req.cookie.as_deref(), Some("sid=abc"));
    assert_eq!(req.referer.as_deref(), Some("https://origin.test/page"));
    assert_eq!(req.user_agent.as_deref(), Some("TestAgent/1"));
    assert_eq!(req.range.as_deref(), Some("bytes=0-"));
}

#[test]
fn large_file_many_connections() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let size = 64 * 1024 * 1024;
    let r = download(
        d.path(),
        s.url(&format!("/file/{size}?seed=19")),
        16,
        |_| {},
    );
    assert_file(&r.state, 19, 0, size);
    assert!(r.persist.count() >= 2);
}
