//! Speed limits, per-host limits, network-change wake-up, FTP and proxies,
//! each against real protocol servers from vdm-testserver.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vdm_engine::{
    DownloadError, DownloadState, Engine, EngineConfig, Limits, MemPersist, ProxyConfig, Status,
};
use vdm_testserver::ftp::{FtpOptions, FtpServer};
use vdm_testserver::socks::Socks5Server;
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

fn state(url: String, dir: &Path, conns: u32) -> DownloadState {
    let mut st = DownloadState::new(url, dir);
    st.id = 1;
    st.max_connections = conns;
    st
}

fn assert_ok(st: &DownloadState, seed: u64, version: u64, size: usize) {
    assert_eq!(st.status, Status::Completed, "error: {:?}", st.error);
    let data = std::fs::read(st.final_path.as_ref().unwrap()).unwrap();
    assert_eq!(data.len(), size);
    assert!(
        data == expected_bytes(seed, version, 0, size),
        "content mismatch"
    );
}

// -- speed limits ---------------------------------------------------------------

#[test]
fn per_download_speed_limit() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let mut st = state(s.url("/file/1000000?seed=81"), d.path(), 4);
    st.speed_limit = Some(400_000);
    let t = Instant::now();
    let r = engine.start(st).wait();
    let secs = t.elapsed().as_secs_f64();
    assert_ok(&r, 81, 0, 1_000_000);
    assert!(
        (2.0..4.0).contains(&secs),
        "1 MB at 400 KB/s took {secs:.2}s"
    );
}

#[test]
fn global_limit_is_shared_between_downloads() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let limits = Limits::new(500_000, 0);
    let engine = Engine::with_limits(cfg(), Arc::new(MemPersist::default()), limits);
    let t = Instant::now();
    let mut a = state(s.url("/file/500000?seed=82"), &d.path().join("a"), 2);
    let mut b = state(s.url("/file/500000?seed=83"), &d.path().join("b"), 2);
    a.id = 1;
    b.id = 2;
    let (ha, hb) = (engine.start(a), engine.start(b));
    let (ra, rb) = (ha.wait(), hb.wait());
    let secs = t.elapsed().as_secs_f64();
    assert_ok(&ra, 82, 0, 500_000);
    assert_ok(&rb, 83, 0, 500_000);
    assert!(
        (1.6..3.5).contains(&secs),
        "1 MB total at 500 KB/s took {secs:.2}s"
    );
}

#[test]
fn speed_limit_can_be_lifted_while_running() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let mut st = state(s.url("/file/3000000?seed=84"), d.path(), 4);
    st.speed_limit = Some(100_000); // would take 30 s
    let t = Instant::now();
    let h = engine.start(st);
    std::thread::sleep(Duration::from_millis(1000));
    assert!(h.progress().downloaded < 400_000);
    h.set_speed_limit(None);
    let r = h.wait();
    assert_ok(&r, 84, 0, 3_000_000);
    assert!(
        t.elapsed() < Duration::from_secs(6),
        "took {:?}",
        t.elapsed()
    );
    assert_eq!(r.speed_limit, None);
}

// -- per-host limit and network change -----------------------------------------------

#[test]
fn per_host_connection_limit() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let limited = Engine::with_limits(cfg(), Arc::new(MemPersist::default()), Limits::new(0, 2));
    let r = limited
        .start(state(
            s.url("/file/4000000?seed=85&rate=2000000"),
            d.path(),
            8,
        ))
        .wait();
    assert_ok(&r, 85, 0, 4_000_000);
    assert!(s.peak_concurrency() <= 2, "peak {}", s.peak_concurrency());
    s.reset_peak();
    let free = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let r = free
        .start(state(
            s.url("/file/4000000?seed=86&rate=2000000"),
            &d.path().join("x"),
            8,
        ))
        .wait();
    assert_ok(&r, 86, 0, 4_000_000);
    assert!(
        s.peak_concurrency() > 2,
        "without a limit more connections are used"
    );
}

#[test]
fn network_change_cuts_retry_wait_short() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let slow_retry = EngineConfig {
        retry_base: Duration::from_secs(8),
        retry_max: Duration::from_secs(8),
        ..cfg()
    };
    let engine = Engine::new(slow_retry, Arc::new(MemPersist::default()));
    let t = Instant::now();
    let h = engine.start(state(s.url("/file/1000?seed=87&failfirst=1"), d.path(), 1));
    std::thread::sleep(Duration::from_millis(400));
    vdm_engine::network_changed();
    let r = h.wait();
    assert_ok(&r, 87, 0, 1000);
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "retry should not wait 4-8 s: {:?}",
        t.elapsed()
    );
}

// -- FTP ------------------------------------------------------------------------

#[test]
fn ftp_segmented_download() {
    let ftp = FtpServer::start(FtpOptions::default()).unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let r = engine
        .start(state(
            ftp.url("/pub/file-3000000-91-rate1500000.bin"),
            d.path(),
            4,
        ))
        .wait();
    assert_ok(&r, 91, 0, 3_000_000);
    assert!(r.resumable);
    assert_eq!(
        r.final_path.as_ref().unwrap().file_name().unwrap(),
        "file-3000000-91-rate1500000.bin"
    );
    let rests = ftp
        .commands()
        .iter()
        .filter(|c| c.starts_with("REST "))
        .count();
    assert!(
        rests >= 2,
        "expected several ranged transfers: {:?}",
        ftp.commands()
    );
}

#[test]
fn ftp_pause_resume_and_changed_file() {
    let ftp = FtpServer::start(FtpOptions::default()).unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let url = ftp.url("/file-2000000-92-rate500000.bin");
    let h = Engine::new(cfg(), persist.clone()).start(state(url.clone(), d.path(), 2));
    std::thread::sleep(Duration::from_millis(800));
    h.pause();
    let paused = h.wait();
    assert_eq!(paused.status, Status::Paused, "{:?}", paused.error);
    assert!(paused.downloaded() > 0);
    assert!(
        paused.validators.last_modified.is_some(),
        "MDTM stored as validator"
    );

    // Unchanged: resumes and completes.
    let done = Engine::new(cfg(), Arc::new(MemPersist::default()))
        .start(paused.clone())
        .wait();
    assert_ok(&done, 92, 0, 2_000_000);

    // Changed between pause and resume: detected, not mixed.
    let mut st = state(
        ftp.url("/file-2000000-93-rate500000.bin"),
        &d.path().join("c"),
        2,
    );
    st.id = 2;
    let h = Engine::new(cfg(), persist).start(st);
    std::thread::sleep(Duration::from_millis(800));
    h.pause();
    let paused = h.wait();
    ftp.set_version(1);
    let r = Engine::new(cfg(), Arc::new(MemPersist::default()))
        .start(paused)
        .wait();
    assert_eq!(r.error, Some(DownloadError::RemoteChanged));
}

#[test]
fn ftp_errors_missing_file_and_login() {
    let ftp = FtpServer::start(FtpOptions {
        credentials: Some(("ann".into(), "s3cret".into())),
    })
    .unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let r = engine
        .start(state(
            ftp.url_with_login("ann", "wrong", "/file-10-1.bin"),
            d.path(),
            1,
        ))
        .wait();
    assert_eq!(r.error, Some(DownloadError::AuthFailed));
    let r = engine
        .start(state(
            ftp.url_with_login("ann", "s3cret", "/missing.bin"),
            d.path(),
            1,
        ))
        .wait();
    assert_eq!(r.error, Some(DownloadError::RemoteNotFound));
    // Credentials from the request (as saved site logins provide them).
    let mut st = state(ftp.url("/file-50000-94.bin"), d.path(), 2);
    st.request.username = Some("ann".into());
    st.request.password = Some("s3cret".into());
    assert_ok(&engine.start(st).wait(), 94, 0, 50_000);
    assert!(
        ftp.commands().iter().all(|c| !c.contains("s3cret")),
        "passwords are not logged"
    );
}

// -- proxies ------------------------------------------------------------------------

#[test]
fn http_proxy_with_authentication() {
    // The test server acts as the proxy: it receives absolute-form requests.
    let proxy = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let with_proxy = |user: Option<&str>| EngineConfig {
        proxy: ProxyConfig::Manual {
            url: format!("http://{}", proxy.addr()),
            username: user.map(str::to_owned),
            password: user.map(|_| "pp".to_owned()),
            bypass: Vec::new(),
        },
        ..cfg()
    };
    let url = "http://files.invalid/file/20000?seed=95&proxyauth=pu:pp".to_owned();
    let r = Engine::new(with_proxy(Some("pu")), Arc::new(MemPersist::default()))
        .start(state(url.clone(), d.path(), 2))
        .wait();
    assert_ok(&r, 95, 0, 20_000);
    assert!(
        proxy
            .requests()
            .iter()
            .any(|q| q.uri.starts_with("http://files.invalid/")),
        "request went through the proxy"
    );
    let r = Engine::new(with_proxy(None), Arc::new(MemPersist::default()))
        .start(state(url, &d.path().join("n"), 1))
        .wait();
    assert_eq!(r.error, Some(DownloadError::HttpStatus(407)));
}

#[test]
fn socks5h_proxy_with_authentication_resolves_names_remotely() {
    let target = TestServer::start().unwrap();
    let mut map = HashMap::new();
    map.insert("files.test".to_owned(), target.addr());
    let socks = Socks5Server::start(Some(("su".into(), "sp".into())), map).unwrap();
    let d = tempfile::tempdir().unwrap();
    let config = EngineConfig {
        proxy: ProxyConfig::Manual {
            url: format!("socks5h://{}", socks.addr()),
            username: Some("su".into()),
            password: Some("sp".into()),
            bypass: Vec::new(),
        },
        ..cfg()
    };
    let r = Engine::new(config, Arc::new(MemPersist::default()))
        .start(state(
            "http://files.test/file/300000?seed=96".into(),
            d.path(),
            3,
        ))
        .wait();
    assert_ok(&r, 96, 0, 300_000);
    assert!(
        socks.targets().iter().all(|t| t == "files.test:80"),
        "{:?}",
        socks.targets()
    );
    assert!(!socks.targets().is_empty());
}

#[test]
fn proxy_bypass_goes_direct() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let config = EngineConfig {
        // Nothing listens on port 9: using the proxy would fail.
        proxy: ProxyConfig::Manual {
            url: "http://127.0.0.1:9".into(),
            username: None,
            password: None,
            bypass: vec!["127.0.0.1".into()],
        },
        ..cfg()
    };
    let r = Engine::new(config, Arc::new(MemPersist::default()))
        .start(state(s.url("/file/1000?seed=97"), d.path(), 1))
        .wait();
    assert_ok(&r, 97, 0, 1000);
}

// -- synchronization support ------------------------------------------------------

#[test]
fn check_remote_detects_changes_and_replace_path_overwrites() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    // /changing switches to version 1 after the given number of requests.
    let url = s.url("/changing/50000?seed=111&changeafter=3");
    let done = engine.start(state(url, d.path(), 1)).wait(); // request 1
    assert_ok(&done, 111, 0, 50_000);
    assert!(
        !engine.check_remote(&done).unwrap(),
        "same version: unchanged"
    ); // request 2
    assert!(!engine.check_remote(&done).unwrap(), "still unchanged"); // request 3
    assert!(
        engine.check_remote(&done).unwrap(),
        "ETag/Last-Modified changed"
    ); // request 4 → version 1

    // Download again, replacing the existing file in place.
    let old_path = done.final_path.clone().unwrap();
    let mut again = done.clone();
    again.segments.clear();
    again.total_size = None;
    again.temp_path = None;
    again.final_path = None;
    again.status = Status::Queued;
    again.replace_path = Some(old_path.clone());
    let r = engine.start(again).wait();
    assert_eq!(
        r.final_path.as_ref(),
        Some(&old_path),
        "same file, no numbered copy"
    );
    assert!(
        std::fs::read(&old_path).unwrap() == expected_bytes(111, 1, 0, 50_000),
        "new version in place"
    );
    assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
    assert!(r.replace_path.is_none());

    // FTP: size + MDTM comparison.
    let ftp = FtpServer::start(FtpOptions::default()).unwrap();
    let f = engine
        .start(state(ftp.url("/file-1000-112.bin"), &d.path().join("f"), 1))
        .wait();
    assert_ok(&f, 112, 0, 1000);
    assert!(!engine.check_remote(&f).unwrap());
    ftp.set_version(3);
    assert!(engine.check_remote(&f).unwrap());

    // Errors are reported, not treated as "unchanged".
    let gone = DownloadState {
        request: vdm_engine::Request {
            url: s.url("/file/10?status=404"),
            ..Default::default()
        },
        final_url: None,
        ..done
    };
    assert_eq!(
        engine.check_remote(&gone),
        Err(DownloadError::HttpStatus(404))
    );
}
