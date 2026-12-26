//! End-to-end tests of the real vdmcore.exe over its named pipe.
//! Each test runs an isolated instance (own data dir and pipe name, no tray).

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use vdm_core::ipc::{read_frame, write_frame};
use vdm_testserver::{expected_bytes, hls_segment_bytes, TestServer};

struct Core {
    child: Child,
    pipe: String,
    data: PathBuf,
}

impl Core {
    fn start(data: &Path) -> Core {
        let n: u64 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as u64;
        let pipe = format!(r"\\.\pipe\vdm-test-{}-{n}", std::process::id());
        Core::start_with(data, pipe)
    }
    fn start_with(data: &Path, pipe: String) -> Core {
        Core::start_env(data, pipe, &[])
    }
    fn start_env(data: &Path, pipe: String, envs: &[(&str, String)]) -> Core {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_vdmcore"));
        cmd.env("VDM_DATA_DIR", data)
            .env("VDM_PIPE_NAME", &pipe)
            .env("VDM_NO_TRAY", "1");
        for (k, v) in envs {
            cmd.env(k, v);
        }
        let child = cmd.spawn().unwrap();
        Core {
            child,
            pipe,
            data: data.to_path_buf(),
        }
    }
    fn token(&self) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(t) = std::fs::read_to_string(self.data.join("ipc.token")) {
                if t.len() == 64 {
                    return t;
                }
            }
            assert!(Instant::now() < deadline, "vdmcore did not start");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Client {
    pipe: NamedPipeClient,
    next: u64,
    events: Vec<Value>,
}

impl Client {
    async fn connect(core: &Core) -> Client {
        let token = core.token();
        let mut c = Client::raw(&core.pipe).await;
        let r = c
            .call(json!({"type": "hello", "token": token, "client": "test", "protocol": 1}))
            .await;
        assert_eq!(r["ok"], true, "{r}");
        c
    }
    async fn raw(pipe: &str) -> Client {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match ClientOptions::new().open(pipe) {
                Ok(p) => {
                    return Client {
                        pipe: p,
                        next: 1,
                        events: Vec::new(),
                    }
                }
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(e) => panic!("cannot connect to {pipe}: {e}"),
            }
        }
    }
    async fn send(&mut self, mut req: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        req["id"] = json!(id);
        write_frame(&mut self.pipe, &serde_json::to_vec(&req).unwrap())
            .await
            .unwrap();
        id
    }
    async fn recv(&mut self) -> Option<Value> {
        let f = tokio::time::timeout(
            Duration::from_secs(20),
            read_frame(&mut self.pipe, 64 << 20),
        )
        .await
        .ok()?
        .ok()??;
        Some(serde_json::from_slice(&f).unwrap())
    }
    async fn call(&mut self, req: Value) -> Value {
        let id = self.send(req).await;
        loop {
            let m = self.recv().await.expect("connection closed or timed out");
            if m["type"] == "response" && m["id"] == id {
                return m;
            }
            self.events.push(m);
        }
    }
    /// Wait for an event matching `pred` (looking at already-buffered events first).
    async fn wait_event(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        if let Some(i) = self.events.iter().position(&pred) {
            return self.events.remove(i);
        }
        loop {
            let m = self.recv().await.expect("no matching event before timeout");
            if pred(&m) {
                return m;
            }
        }
    }
}

fn changed_with_status(id: i64, status: &'static str) -> impl Fn(&Value) -> bool {
    move |m| {
        m["event"] == "changed" && m["download"]["id"] == id && m["download"]["status"] == status
    }
}

#[tokio::test]
async fn rejects_bad_token_and_requests_before_hello() {
    let data = tempfile::tempdir().unwrap();
    let core = Core::start(data.path());
    core.token();
    let mut c = Client::raw(&core.pipe).await;
    let r = c.call(json!({"type": "list"})).await;
    assert_eq!(r["ok"], false);
    assert_eq!(r["error"], "hello required");
    assert!(c.recv().await.is_none(), "server must close the connection");

    let mut c = Client::raw(&core.pipe).await;
    let r = c
        .call(json!({"type": "hello", "token": "0".repeat(64), "client": "t", "protocol": 1}))
        .await;
    assert_eq!(r["error"], "invalid token");

    let mut c = Client::raw(&core.pipe).await;
    let r = c
        .call(json!({"type": "hello", "token": core.token(), "client": "t", "protocol": 999}))
        .await;
    assert_eq!(r["ok"], false);
}

#[tokio::test]
async fn download_lifecycle_over_ipc() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    assert_eq!(c.call(json!({"type": "subscribe"})).await["ok"], true);

    // Settings round trip.
    let s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    assert!(s["categories"].as_array().unwrap().len() >= 5);
    let mut s2 = s.clone();
    s2["max_parallel"] = json!(2);
    let r = c
        .call(json!({"type": "set_settings", "settings": s2}))
        .await;
    assert_eq!(r["result"]["max_parallel"], 2);
    c.wait_event(|m| m["event"] == "settings_changed").await;

    // Add and complete.
    let size = 3_000_000usize;
    let url = server.url(&format!(
        "/file/{size}?seed=41&rate=2000000&name=report.pdf"
    ));
    let r = c
        .call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true, "connections": 4}))
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let id = r["result"]["id"].as_i64().unwrap();
    assert_eq!(
        r["result"]["category"], "",
        "type unknown until the server names the file"
    );
    c.wait_event(|m| m["event"] == "progress" && m["items"][0]["id"] == id)
        .await;
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    assert!(path.ends_with("report.pdf"));
    assert_eq!(done["download"]["category"], "Documents");
    assert!(
        Path::new(&path).starts_with(&out),
        "explicit folder: file is not moved"
    );
    assert!(std::fs::read(&path).unwrap() == expected_bytes(41, 0, 0, size));
    let zone = std::fs::read_to_string(format!("{path}:Zone.Identifier")).unwrap();
    assert!(zone.contains("ZoneId=3"), "Mark of the Web: {zone}");

    let list = c.call(json!({"type": "list"})).await;
    assert_eq!(list["result"][0]["status"], "completed");
    let detail = c.call(json!({"type": "detail", "download_id": id})).await;
    assert_eq!(detail["result"]["info"]["downloaded"], size);
    assert!(detail["result"]["etag"].is_string());

    // Pause and resume a slow download.
    let url = server.url("/file/4000000?seed=42&rate=500000");
    let r = c.call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true, "connections": 2})).await;
    let id2 = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id2, "downloading")).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    c.call(json!({"type": "pause", "ids": [id2]})).await;
    let paused = c.wait_event(changed_with_status(id2, "paused")).await;
    assert!(paused["download"]["downloaded"].as_u64().unwrap() > 0);
    c.call(json!({"type": "resume", "ids": [id2]})).await;
    c.wait_event(changed_with_status(id2, "downloading")).await;
    let done2 = c.wait_event(changed_with_status(id2, "completed")).await;
    let p2 = done2["download"]["final_path"].as_str().unwrap().to_owned();
    assert!(std::fs::read(&p2).unwrap() == expected_bytes(42, 0, 0, 4_000_000));

    // A file another program holds open: the download stays in the list, with a message.
    {
        use std::os::windows::fs::OpenOptionsExt;
        let _open = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // reading only: no deleting
            .open(&p2)
            .unwrap();
        for permanent in [false, true] {
            let r = c
                .call(json!({"type": "remove", "ids": [id2], "delete_files": true, "permanent": permanent}))
                .await;
            assert_eq!(r["ok"], false, "{r}");
            assert!(r["error"].as_str().unwrap().contains(&p2), "{r}");
            assert!(Path::new(&p2).exists());
        }
        let list = c.call(json!({"type": "list"})).await;
        assert!(list["result"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == id2));
    }

    // Remove with file deletion (Recycle Bin).
    c.call(json!({"type": "remove", "ids": [id2], "delete_files": true}))
        .await;
    c.wait_event(|m| m["event"] == "removed" && m["ids"][0] == id2)
        .await;
    assert!(!Path::new(&p2).exists());

    // Invalid input is rejected with a message, not a crash.
    let r = c
        .call(json!({"type": "add", "url": "file:///C:/Windows/win.ini", "start": true}))
        .await;
    assert_eq!(r["ok"], false);
    let r = c
        .call(json!({"type": "add", "url": "https://x.test/a", "dest_dir": "relative\\dir"}))
        .await;
    assert_eq!(r["ok"], false);
    let r = c.call(json!({"type": "frobnicate"})).await;
    assert_eq!(r["ok"], false);

    // Shutdown ends the process.
    c.call(json!({"type": "shutdown"})).await;
    let mut core = core;
    let deadline = Instant::now() + Duration::from_secs(10);
    while core.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "vdmcore did not exit");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn killed_service_resumes_downloads_on_restart() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let size = 6_000_000usize;
    let url = server.url(&format!("/file/{size}?seed=43&rate=400000"));

    let core = Core::start(data.path());
    let pipe = core.pipe.clone();
    let id = {
        let mut c = Client::connect(&core).await;
        c.call(json!({"type": "subscribe"})).await;
        let r = c.call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true, "connections": 3})).await;
        let id = r["result"]["id"].as_i64().unwrap();
        tokio::time::sleep(Duration::from_millis(3500)).await; // > one checkpoint
        id
    };
    drop(core); // TerminateProcess: no clean shutdown
                // A killed process leaves its token file; remove it so the test waits for the new one.
    let _ = std::fs::remove_file(data.path().join("ipc.token"));
    tokio::time::sleep(Duration::from_millis(300)).await;

    let before = server.requests().len();
    let core = Core::start_with(data.path(), format!("{pipe}-2"));
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    // Recovered automatically: no resume request needed.
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    assert!(std::fs::read(&path).unwrap() == expected_bytes(43, 0, 0, size));
    let resumed: Vec<_> = server
        .requests()
        .into_iter()
        .skip(before)
        .filter_map(|r| r.range)
        .collect();
    assert!(
        resumed.iter().all(|r| r != "bytes=0-"),
        "must resume, not restart: {resumed:?}"
    );
}

#[test]
fn second_instance_exits_immediately() {
    let data = tempfile::tempdir().unwrap();
    let core = Core::start(data.path());
    core.token();
    let status = Command::new(env!("CARGO_BIN_EXE_vdmcore"))
        .env("VDM_DATA_DIR", data.path().join("other"))
        .env("VDM_PIPE_NAME", &core.pipe)
        .env("VDM_NO_TRAY", "1")
        .status()
        .unwrap();
    assert!(status.success());
}

/// Writes the shared IPC fixtures consumed by the C# contract tests.
#[test]
fn write_ipc_fixtures() {
    use vdm_proto::*;
    let info = DownloadInfo {
        id: 12,
        url: "https://example.test/file.zip".into(),
        file_name: Some("file.zip".into()),
        dest_dir: r"C:\Users\u\Downloads\Compressed".into(),
        final_path: None,
        category: "Compressed".into(),
        status: "downloading".into(),
        error: None,
        total: Some(10_000_000_000),
        downloaded: 4_000_000_000,
        speed: 1_234_567,
        connections: 8,
        max_connections: 8,
        resumable: true,
        created_at: 1_796_966_866,
        completed_at: None,
        speed_limit: Some(512_000),
        queue_id: "main".into(),
        position: 3000,
        media: false,
        note: None,
        referer: Some("https://example.test/page".into()),
        description: "Holiday pictures".into(),
        last_try_at: Some(1_796_966_900),
        after: AfterDownload {
            hide_dialog: true,
            actions: vec![AfterAction {
                kind: "exit".into(),
                ..Default::default()
            }],
        },
    };
    let fixtures: Vec<(&str, Value)> = vec![
        (
            "event_progress",
            serde_json::to_value(ServerMessage::Event(Event::Progress {
                items: vec![ProgressItem {
                    id: 12,
                    status: "downloading".into(),
                    file_name: Some("file.zip".into()),
                    downloaded: 4_000_000_000,
                    total: Some(10_000_000_000),
                    speed: 1_234_567,
                    connections: 8,
                }],
            }))
            .unwrap(),
        ),
        (
            "event_changed",
            serde_json::to_value(ServerMessage::Event(Event::Changed {
                download: info.clone(),
            }))
            .unwrap(),
        ),
        (
            "event_removed",
            serde_json::to_value(ServerMessage::Event(Event::Removed { ids: vec![3, 4] })).unwrap(),
        ),
        (
            "response_list",
            serde_json::to_value(ServerMessage::Response(Response::ok(5, vec![info.clone()])))
                .unwrap(),
        ),
        (
            "response_error",
            serde_json::to_value(ServerMessage::Response(Response::err(
                6,
                "no such download",
            )))
            .unwrap(),
        ),
        (
            "response_detail",
            serde_json::to_value(ServerMessage::Response(Response::ok(
                7,
                DownloadDetail {
                    info: info.clone(),
                    segments: vec![
                        SegmentInfo {
                            start: 0,
                            end: Some(5_000_000_000),
                            pos: 2_000_000_000,
                            active: true,
                        },
                        SegmentInfo {
                            start: 5_000_000_000,
                            end: Some(10_000_000_000),
                            pos: 7_000_000_000,
                            active: false,
                        },
                    ],
                    final_url: Some("https://cdn.example.test/file.zip".into()),
                    content_type: Some("application/zip".into()),
                    etag: Some("\"abc\"".into()),
                    last_modified: None,
                    checksum: None,
                    referer: None,
                },
            )))
            .unwrap(),
        ),
        (
            "response_settings",
            serde_json::to_value(ServerMessage::Response(Response::ok(
                8,
                Settings {
                    default_dir: r"C:\Users\u\Downloads".into(),
                    categories: vec![Category {
                        name: "Video".into(),
                        extensions: vec!["mp4".into(), "mkv".into()],
                        folder: r"C:\Users\u\Downloads\Video".into(),
                        sites: vec![],
                    }],
                    ..Settings::default()
                },
            )))
            .unwrap(),
        ),
        (
            "request_add",
            serde_json::to_value(Request {
                id: 9,
                body: RequestBody::Add(AddRequest {
                    url: "https://example.test/a.iso".into(),
                    start: true,
                    connections: Some(16),
                    ..Default::default()
                }),
            })
            .unwrap(),
        ),
        (
            "response_pending",
            serde_json::to_value(ServerMessage::Response(Response::ok(
                11,
                vec![PendingAdd {
                    pending_id: 3,
                    add: AddRequest {
                        url: "https://example.test/b.zip".into(),
                        referer: Some("https://page.example.test/".into()),
                        cookie: Some("sid=abc".into()),
                        start: true,
                        page_title: Some("Downloads page".into()),
                        ..Default::default()
                    },
                }],
            )))
            .unwrap(),
        ),
        (
            "event_pending_add",
            serde_json::to_value(ServerMessage::Event(Event::PendingAdd)).unwrap(),
        ),
        (
            "event_update",
            serde_json::to_value(ServerMessage::Event(Event::Update {
                status: vdm_proto::UpdateStatus {
                    current_version: "0.1.0".into(),
                    key_configured: true,
                    state: "available".into(),
                    checked_at: 1_796_966_000,
                    latest: Some(vdm_proto::UpdateOffer {
                        version: "0.2.0".into(),
                        published_at: 1_796_900_000,
                        notes: "Faster downloads.".into(),
                        notes_url: Some("https://example.test/notes".into()),
                        size: 98_765_432,
                    }),
                    error: None,
                    downloaded: 0,
                },
            }))
            .unwrap(),
        ),
        (
            "event_grabber",
            serde_json::to_value(ServerMessage::Event(Event::Grabber {
                run: GrabberRun {
                    project_id: 4,
                    state: "crawling".into(),
                    pages: 12,
                    files: 40,
                    errors: 1,
                    pages_waiting: 9,
                    depth: 2,
                    bytes: 345_678,
                    current: Some("https://site.example.test/gallery/".into()),
                    message: None,
                    started_at: Some(1_796_966_866),
                    finished_at: None,
                },
            }))
            .unwrap(),
        ),
        (
            "response_grabber_results",
            serde_json::to_value(ServerMessage::Response(Response::ok(
                12,
                GrabberResults {
                    run: GrabberRun {
                        project_id: 4,
                        state: "ready".into(),
                        pages: 3,
                        files: 1,
                        message: Some("robots.txt asked not to visit 2 addresses".into()),
                        started_at: Some(1_796_966_866),
                        finished_at: Some(1_796_966_900),
                        ..Default::default()
                    },
                    files: vec![GrabbedFile {
                        url: "https://site.example.test/img/a.jpg".into(),
                        referer: "https://site.example.test/".into(),
                        kind: "file".into(),
                        content_type: Some("image/jpeg".into()),
                        size: Some(123_456),
                        local_path: "site.example.test/img/a.jpg".into(),
                        status: "unchanged".into(),
                        download_id: Some(77),
                    }],
                },
            )))
            .unwrap(),
        ),
        (
            "request_grabber_save",
            serde_json::to_value(Request {
                id: 13,
                body: RequestBody::GrabberSave {
                    project: GrabberProject {
                        name: "Gallery".into(),
                        start_url: "https://site.example.test/".into(),
                        file_types: vec!["jpg".into(), "png".into()],
                        exclude: vec!["re:thumb_\\d+".into()],
                        min_size: Some(10_000),
                        ..Default::default()
                    },
                },
            })
            .unwrap(),
        ),
        (
            "request_remove",
            serde_json::to_value(Request {
                id: 10,
                body: RequestBody::Remove {
                    ids: vec![1, 2],
                    delete_files: true,
                    permanent: false,
                },
            })
            .unwrap(),
        ),
    ];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/ipc-fixtures");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, v) in fixtures {
        let text = serde_json::to_string_pretty(&v).unwrap() + "\n";
        let path = dir.join(format!("{name}.json"));
        // Round-trip check: the fixture must parse back into the Rust types.
        if name.starts_with("request") {
            serde_json::from_value::<Request>(v.clone()).unwrap();
        } else {
            serde_json::from_value::<ServerMessage>(v.clone()).unwrap();
        }
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            std::fs::write(&path, text).unwrap();
        }
    }
}

#[tokio::test]
async fn browser_handoff_confirmation_and_duplicates() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    // Browser settings are visible on their own and default to confirm + no cookies.
    let b = c.call(json!({"type": "get_browser_config"})).await["result"].clone();
    assert_eq!(b["confirm_dialog"], true);
    assert_eq!(b["send_cookies"], false);
    assert!(b["extensions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e == "zip"));

    // With confirmation: parked, event emitted, nothing downloaded yet.
    let url = server.url("/file/1000?seed=51&name=a.zip");
    let r = c.call(json!({"type": "browser_add", "add": {"url": url, "dest_dir": out.to_string_lossy(), "referer": "https://site.test/", "cookie": "sid=1"}})).await;
    assert_eq!(r["result"]["awaiting_confirmation"], true, "{r}");
    c.wait_event(|m| m["event"] == "pending_add").await;
    let p = c.call(json!({"type": "take_pending_adds"})).await["result"].clone();
    assert_eq!(p.as_array().unwrap().len(), 1);
    assert_eq!(p[0]["add"]["cookie"], "sid=1");
    assert_eq!(p[0]["add"]["referer"], "https://site.test/");
    assert!(c.call(json!({"type": "take_pending_adds"})).await["result"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(c.call(json!({"type": "list"})).await["result"]
        .as_array()
        .unwrap()
        .is_empty());

    // The UI confirms by adding it normally; a second add of the same URL is a duplicate.
    let r = c
        .call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true}))
        .await;
    let id = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id, "completed")).await;
    let dup = c
        .call(json!({"type": "add", "url": url, "start": true}))
        .await;
    assert_eq!(dup["ok"], false);
    assert!(
        dup["error"]
            .as_str()
            .unwrap()
            .starts_with(&format!("duplicate:{id}:")),
        "{dup}"
    );
    let again = c.call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true, "allow_duplicate": true})).await;
    let id2 = again["result"]["id"].as_i64().unwrap();
    let done2 = c.wait_event(changed_with_status(id2, "completed")).await;
    assert!(done2["download"]["final_path"]
        .as_str()
        .unwrap()
        .ends_with("a (2).zip"));

    // Without confirmation: starts directly (duplicates allowed, numbered name).
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["browser"]["confirm_dialog"] = json!(false);
    s["browser"]["extensions"] = json!([" .ZIP", "iso", ""]);
    let saved = c.call(json!({"type": "set_settings", "settings": s})).await;
    assert_eq!(
        saved["result"]["browser"]["extensions"],
        json!(["zip", "iso"])
    );
    let r = c
        .call(
            json!({"type": "browser_add", "add": {"url": url, "dest_dir": out.to_string_lossy()}}),
        )
        .await;
    assert_eq!(r["result"]["started"], true, "{r}");
    let id3 = r["result"]["download"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id3, "completed")).await;

    let r = c
        .call(json!({"type": "browser_add", "add": {"url": "javascript:alert(1)"}}))
        .await;
    assert_eq!(r["ok"], false);
}

#[tokio::test]
async fn logins_secrets_and_speed_limits() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    // Saved site login: user name in settings, password in Credential Manager.
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["network"]["site_logins"] = json!([{"host": "127.0.0.1", "username": "ann"}]);
    s["network"]["proxy_mode"] = json!("none");
    c.call(json!({"type": "set_settings", "settings": s.clone()}))
        .await;
    let r = c.call(json!({"type": "set_secret", "kind": "site", "key": "127.0.0.1", "username": "ann", "password": "pw-91x"})).await;
    assert_eq!(r["ok"], true, "{r}");
    let secrets = c.call(json!({"type": "list_secrets"})).await;
    assert!(secrets["result"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "site:127.0.0.1"));
    assert!(
        !secrets.to_string().contains("pw-91x"),
        "passwords are never returned"
    );
    let url = server.url("/auth/basic/100000?seed=101&user=ann&pass=pw-91x");
    let r = c
        .call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true}))
        .await;
    let id = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id, "completed")).await;
    c.call(json!({"type": "set_secret", "kind": "site", "key": "127.0.0.1", "username": "", "password": ""})).await;
    let secrets = c.call(json!({"type": "list_secrets"})).await;
    assert!(!secrets["result"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "site:127.0.0.1"));

    // Password typed for one download survives a service restart.
    let url = server.url("/auth/basic/50000?seed=102&user=bob&pass=pw-77y");
    let r = c.call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": false, "username": "bob", "password": "pw-77y"})).await;
    let id2 = r["result"]["id"].as_i64().unwrap();
    let pipe = core.pipe.clone();
    drop(c);
    drop(core);
    let _ = std::fs::remove_file(data.path().join("ipc.token"));
    let core = Core::start_with(data.path(), format!("{pipe}-2"));
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    c.call(json!({"type": "resume", "ids": [id2]})).await;
    c.wait_event(changed_with_status(id2, "completed")).await;
    assert!(vdm_core::creds::read(&vdm_core::creds::download_target(id2)).is_some());
    c.call(json!({"type": "remove", "ids": [id2], "delete_files": false}))
        .await;
    c.wait_event(|m| m["event"] == "removed").await;
    assert!(
        vdm_core::creds::read(&vdm_core::creds::download_target(id2)).is_none(),
        "removed with the download"
    );

    // Global speed limit from settings (200 KB/s), then a per-download limit change.
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["network"]["global_speed_limit_kbps"] = json!(200);
    c.call(json!({"type": "set_settings", "settings": s.clone()}))
        .await;
    let t = std::time::Instant::now();
    let r = c.call(json!({"type": "add", "url": server.url("/file/600000?seed=103"), "dest_dir": out.to_string_lossy(), "start": true, "connections": 4})).await;
    let id3 = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id3, "completed")).await;
    let secs = t.elapsed().as_secs_f64();
    assert!(secs >= 2.2, "600 KB at 200 KB/s finished in {secs:.2}s");

    s["network"]["global_speed_limit_kbps"] = json!(0);
    c.call(json!({"type": "set_settings", "settings": s})).await;
    let r = c.call(json!({"type": "add", "url": server.url("/file/2000000?seed=104"), "dest_dir": out.to_string_lossy(), "start": true, "connections": 2})).await;
    let id4 = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id4, "downloading")).await;
    let r = c
        .call(json!({"type": "set_speed_limit", "download_id": id4, "bytes_per_sec": 100000}))
        .await;
    assert_eq!(r["ok"], true);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let d = c.call(json!({"type": "detail", "download_id": id4})).await;
    assert!(
        d["result"]["info"]["downloaded"].as_u64().unwrap() < 1_000_000,
        "limit applied while running"
    );
    c.call(json!({"type": "set_speed_limit", "download_id": id4, "bytes_per_sec": null}))
        .await;
    c.wait_event(changed_with_status(id4, "completed")).await;
}

fn queue_state(c: &Value, id: &str) -> Value {
    c["result"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["id"] == id)
        .cloned()
        .unwrap()
}

#[tokio::test]
async fn queues_scheduler_quota_and_sync() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let actions = data.path().join("actions.log");
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let core = Core::start_env(
        data.path(),
        format!(r"\\.\pipe\vdm-qtest-{n}"),
        &[
            (
                "VDM_TEST_ACTIONS_LOG",
                actions.to_string_lossy().into_owned(),
            ),
            ("VDM_TEST_SYNC_SECONDS", "2".into()),
        ],
    );
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    // A "night" queue: one download at a time, shut down when finished (logged only).
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["network"]["proxy_mode"] = json!("none");
    s["queues"].as_array_mut().unwrap().push(
        json!({"id": "night", "name": "Night", "max_parallel": 1, "after": {"kind": "shutdown"}}),
    );
    let saved = c
        .call(json!({"type": "set_settings", "settings": s.clone()}))
        .await;
    assert_eq!(saved["result"]["queues"][2]["id"], "night", "{saved}");

    let mut ids = Vec::new();
    for seed in [121, 122, 123] {
        let url = server.url(&format!("/file/400000?seed={seed}&rate=800000"));
        let r = c.call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true, "queue_id": "night"})).await;
        assert_eq!(r["result"]["queue_id"], "night", "{r}");
        ids.push(r["result"]["id"].as_i64().unwrap());
    }
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let st = c.call(json!({"type": "queue_status"})).await;
    let night = queue_state(&st, "night");
    assert_eq!(night["running"], false);
    assert_eq!(
        night["waiting"], 3,
        "stopped queue holds its downloads: {st}"
    );

    // Reorder: the third download first.
    c.call(json!({"type": "reorder", "ids": [ids[2]], "before": ids[0]}))
        .await;
    c.events.clear();
    c.call(json!({"type": "start_queue", "queue_id": "night"}))
        .await;
    let mut completed = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while completed.len() < 3 && Instant::now() < deadline {
        let m = c
            .wait_event(|m| m["event"] == "changed" || m["event"] == "queues")
            .await;
        if m["event"] == "queues" {
            let q = m["queues"]
                .as_array()
                .unwrap()
                .iter()
                .find(|q| q["id"] == "night")
                .unwrap()
                .clone();
            assert!(
                q["downloading"].as_u64().unwrap() <= 1,
                "max_parallel 1: {q}"
            );
        } else if m["download"]["status"] == "completed" {
            completed.push(m["download"]["id"].as_i64().unwrap());
        }
    }
    assert_eq!(
        completed,
        vec![ids[2], ids[0], ids[1]],
        "runs in queue order"
    );
    // Finished queue: stops itself and runs its action.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let st = c.call(json!({"type": "queue_status"})).await;
        if queue_state(&st, "night")["running"] == false && actions.exists() {
            break;
        }
        assert!(Instant::now() < deadline, "queue did not finish: {st}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(
        std::fs::read_to_string(&actions).unwrap().trim(),
        "shutdown"
    );

    // Stopping a queue returns running downloads to waiting (not paused); moving to Main starts them.
    let url = server.url("/file/3000000?seed=124&rate=300000");
    let r = c.call(json!({"type": "add", "url": url, "dest_dir": out.to_string_lossy(), "start": true, "queue_id": "night"})).await;
    let slow = r["result"]["id"].as_i64().unwrap();
    c.call(json!({"type": "start_queue", "queue_id": "night"}))
        .await;
    c.wait_event(changed_with_status(slow, "downloading")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    c.events.clear();
    c.call(json!({"type": "stop_queue", "queue_id": "night"}))
        .await;
    let back = c.wait_event(changed_with_status(slow, "queued")).await;
    assert!(back["download"]["downloaded"].as_u64().unwrap() > 0);
    c.call(json!({"type": "move_to_queue", "ids": [slow], "queue_id": "main"}))
        .await;
    c.wait_event(changed_with_status(slow, "downloading")).await;
    c.call(json!({"type": "pause", "ids": [slow]})).await;
    c.wait_event(changed_with_status(slow, "paused")).await;

    // Quota: more than 1 MB was already downloaded this hour, so with a 1 MB
    // per hour quota a new download is held back until the quota is lifted.
    s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["quota"] = json!({"enabled": true, "megabytes": 1, "hours": 1});
    c.call(json!({"type": "set_settings", "settings": s.clone()}))
        .await;
    let r = c.call(json!({"type": "add", "url": server.url("/file/600000?seed=125"), "dest_dir": out.to_string_lossy(), "start": true})).await;
    let big = r["result"]["id"].as_i64().unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let st = c.call(json!({"type": "queue_status"})).await;
    assert_eq!(queue_state(&st, "main")["quota_reached"], true, "{st}");
    assert_eq!(queue_state(&st, "main")["waiting"], 1, "held back: {st}");
    s["quota"]["enabled"] = json!(false);
    c.call(json!({"type": "set_settings", "settings": s.clone()}))
        .await;
    c.wait_event(changed_with_status(big, "completed")).await;

    // Schedule: a start time in the current minute starts the queue.
    let mut started = false;
    for _ in 0..2 {
        let now = vdm_core::schedule::local_now();
        let q = s["queues"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|q| q["id"] == "night")
            .unwrap();
        q["schedule"] = json!({"enabled": true, "start_time": now.hhmm()});
        c.call(json!({"type": "set_settings", "settings": s.clone()}))
            .await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let st = c.call(json!({"type": "queue_status"})).await;
        if queue_state(&st, "night")["running"] == true {
            started = true;
            break;
        }
    }
    assert!(started, "scheduled start did not happen");

    // Synchronization: a changed file on the server is downloaded again in place.
    c.call(json!({"type": "start_queue", "queue_id": "sync"}))
        .await;
    let url = server.url("/changing/60000?seed=126&changeafter=2");
    let r = c.call(json!({"type": "add", "url": url, "dest_dir": out.join("sync").to_string_lossy(), "start": true, "queue_id": "sync"})).await;
    let sid = r["result"]["id"].as_i64().unwrap();
    let first = c.wait_event(changed_with_status(sid, "completed")).await;
    let path = first["download"]["final_path"].as_str().unwrap().to_owned();
    assert!(std::fs::read(&path).unwrap() == expected_bytes(126, 0, 0, 60_000));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if std::fs::read(&path)
            .map(|d| d == expected_bytes(126, 1, 0, 60_000))
            .unwrap_or(false)
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "changed file was not synchronized"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    assert_eq!(
        std::fs::read_dir(out.join("sync")).unwrap().count(),
        1,
        "replaced in place, no numbered copy"
    );
}

#[tokio::test]
async fn media_probe_and_stream_download() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    let master = server.url("/hls/master.m3u8?segs=4&size=8000&seed=60");
    let info = c
        .call(json!({"type": "media_probe", "add": {"url": master}}))
        .await;
    assert_eq!(info["ok"], true, "{info}");
    assert_eq!(info["result"]["kind"], "hls");
    assert_eq!(info["result"]["variants"][0]["height"], 1080);
    assert_eq!(info["result"]["audio"][0]["language"], "en");

    // DRM and live streams are refused with a clear message.
    let drm = c.call(json!({"type": "add", "url": server.url("/hls/media.m3u8?drm=1"), "start": true, "media": {}})).await;
    assert_eq!(drm["ok"], false);
    assert!(drm["error"].as_str().unwrap().contains("DRM"), "{drm}");
    let live = c.call(json!({"type": "add", "url": server.url("/hls/media.m3u8?live=1"), "start": true, "media": {}})).await;
    assert!(live["error"].as_str().unwrap().contains("live"), "{live}");

    // Single-track TS stream needs no FFmpeg; named after the page title.
    let media = server.url("/hls/media.m3u8?segs=6&size=9000&seed=61&enc=1");
    let r = c
        .call(
            json!({"type": "add", "url": media, "dest_dir": out.to_string_lossy(), "start": true,
        "page_title": "My: Lecture?", "media": {"container": "ts"}}),
        )
        .await;
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["result"]["media"], true);
    assert_eq!(r["result"]["file_name"], "My_ Lecture_.ts");
    let id = r["result"]["id"].as_i64().unwrap();
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    let want: Vec<u8> = (0..6)
        .flat_map(|i| hls_segment_bytes(61, i, 9000))
        .collect();
    assert!(std::fs::read(&path).unwrap() == want);
    assert_eq!(done["download"]["downloaded"], 54000);

    // A stream's address cannot be swapped.
    let r = c
        .call(json!({"type": "refresh_url", "download_id": id, "url": media}))
        .await;
    assert_eq!(r["ok"], false);
}

fn grabber_ready(id: i64) -> impl Fn(&Value) -> bool {
    move |m| {
        m["event"] == "grabber"
            && m["run"]["project_id"] == id
            && matches!(
                m["run"]["state"].as_str(),
                Some("ready" | "stopped" | "failed")
            )
    }
}

/// A small site: two pages, images, a zip, a stylesheet with a background
/// image, and a folder robots.txt forbids.
fn write_site(root: &Path, server: &TestServer) {
    let s = root.join("static");
    std::fs::create_dir_all(s.join("img")).unwrap();
    std::fs::create_dir_all(s.join("private")).unwrap();
    let abs = server.url("/static/img/a.jpg");
    std::fs::write(
        s.join("index.html"),
        format!(
            r#"<html><head><link rel="stylesheet" href="style.css"></head><body>
<a href="/static/page2.html">Next</a> <a href="file.zip">zip</a>
<img src="{abs}"> <img src="img/b.png"> <img src="/static/private/secret.jpg">
<a href="https://example.invalid/away.html">away</a></body></html>"#
        ),
    )
    .unwrap();
    std::fs::write(
        s.join("page2.html"),
        r#"<a href="/static/index.html">Home</a><img src="img/c.jpg">"#,
    )
    .unwrap();
    std::fs::write(s.join("style.css"), "body { background: url(img/bg.gif) }").unwrap();
    for (n, len) in [
        ("a.jpg", 3000),
        ("b.png", 2000),
        ("c.jpg", 1000),
        ("bg.gif", 500),
    ] {
        std::fs::write(s.join("img").join(n), vec![n.as_bytes()[0]; len]).unwrap();
    }
    std::fs::write(s.join("private").join("secret.jpg"), b"secret").unwrap();
    std::fs::write(s.join("file.zip"), vec![7u8; 4000]).unwrap();
    std::fs::write(
        s.join("robots.txt"),
        "User-agent: *\nDisallow: /static/private/\n",
    )
    .unwrap();
}

#[tokio::test]
async fn site_grabber_preview_download_and_only_new() {
    let server = TestServer::start().unwrap();
    let site = tempfile::tempdir().unwrap();
    write_site(site.path(), &server);
    server.serve_dir(site.path().join("static"));
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    // Invalid projects are refused.
    let bad = c
        .call(json!({"type": "grabber_save", "project": {"start_url": "ftp://x/"}}))
        .await;
    assert_eq!(bad["ok"], false);
    let bad = c
        .call(json!({"type": "grabber_save", "project": {"start_url": server.url("/static/index.html"), "exclude": ["re:("]}}))
        .await;
    assert!(
        bad["error"]
            .as_str()
            .unwrap()
            .contains("regular expression"),
        "{bad}"
    );

    let r = c
        .call(json!({"type": "grabber_save", "project": {
            "start_url": server.url("/static/index.html"), "template": "images",
            "file_types": ["jpg", "png", "gif"], "delay_ms": 0,
            "dest_dir": out.to_string_lossy()}}))
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let pid = r["result"]["id"].as_i64().unwrap();
    assert_eq!(r["result"]["name"], "127.0.0.1");
    assert_eq!(r["result"]["respect_robots"], true);

    let r = c
        .call(json!({"type": "grabber_start", "project_id": pid, "download_all": false}))
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let done = c.wait_event(grabber_ready(pid)).await;
    assert_eq!(done["run"]["state"], "ready", "{done}");
    assert_eq!(done["run"]["pages"], 2);
    assert!(done["run"]["message"]
        .as_str()
        .unwrap()
        .contains("robots.txt"));
    let res = c
        .call(json!({"type": "grabber_results", "project_id": pid}))
        .await;
    let mut urls: Vec<String> = res["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["url"].as_str().unwrap().to_owned())
        .collect();
    urls.sort();
    assert_eq!(
        urls,
        [
            server.url("/static/img/a.jpg"),
            server.url("/static/img/b.png"),
            server.url("/static/img/c.jpg"),
        ]
    );
    let log = server.requests();
    assert!(
        !log.iter().any(|r| r.uri.contains("private")),
        "robots.txt obeyed"
    );
    assert!(
        !log.iter().any(|r| r.uri.contains("img/")),
        "files are not fetched while exploring"
    );

    // Download two of the three; the folder structure is kept.
    let pick = [
        server.url("/static/img/a.jpg"),
        server.url("/static/img/c.jpg"),
    ];
    let r = c
        .call(json!({"type": "grabber_download", "project_id": pid, "urls": pick}))
        .await;
    assert_eq!(r["result"], 2, "{r}");
    let host = format!("127.0.0.1_{}", server.addr().port());
    let a = out.join(&host).join("static").join("img").join("a.jpg");
    let c_jpg = out.join(&host).join("static").join("img").join("c.jpg");
    for _ in 0..2 {
        c.wait_event(|m| m["event"] == "changed" && m["download"]["status"] == "completed")
            .await;
    }
    assert_eq!(std::fs::read(&a).unwrap(), vec![b'a'; 3000]);
    assert_eq!(std::fs::read(&c_jpg).unwrap(), vec![b'c'; 1000]);
    assert!(!out
        .join(&host)
        .join("static")
        .join("img")
        .join("b.png")
        .exists());

    // Run again: downloaded files are unchanged; the third is new.
    c.call(json!({"type": "grabber_start", "project_id": pid, "download_all": false}))
        .await;
    c.wait_event(grabber_ready(pid)).await;
    let status = |res: &Value, name: &str| -> String {
        res["result"]["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["url"].as_str().unwrap().ends_with(name))
            .map(|f| f["status"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let res = c
        .call(json!({"type": "grabber_results", "project_id": pid}))
        .await;
    assert_eq!(status(&res, "a.jpg"), "unchanged");
    assert_eq!(status(&res, "c.jpg"), "unchanged");
    assert_eq!(status(&res, "b.png"), "found");

    // The server's copy of a.jpg changes: detected, and replaced in place.
    std::fs::write(site.path().join("static/img/a.jpg"), vec![b'A'; 3500]).unwrap();
    c.call(json!({"type": "grabber_start", "project_id": pid, "download_all": false}))
        .await;
    c.wait_event(grabber_ready(pid)).await;
    let res = c
        .call(json!({"type": "grabber_results", "project_id": pid}))
        .await;
    assert_eq!(status(&res, "a.jpg"), "changed");
    c.call(json!({"type": "grabber_download", "project_id": pid, "urls": [server.url("/static/img/a.jpg")]}))
        .await;
    c.wait_event(|m| m["event"] == "changed" && m["download"]["status"] == "completed")
        .await;
    assert_eq!(std::fs::read(&a).unwrap(), vec![b'A'; 3500]);
    let names: Vec<_> = std::fs::read_dir(a.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 2, "replaced, not renamed: {names:?}");

    // Projects survive a restart; delete removes them.
    let list = c.call(json!({"type": "grabber_list"})).await;
    assert_eq!(list["result"].as_array().unwrap().len(), 1);
    assert_eq!(list["result"][0]["run"]["state"], "downloading");
    let r = c
        .call(json!({"type": "grabber_delete", "project_id": pid}))
        .await;
    assert_eq!(r["ok"], true);
    let list = c.call(json!({"type": "grabber_list"})).await;
    assert!(list["result"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn site_grabber_whole_site_copy_with_rewritten_links() {
    let server = TestServer::start().unwrap();
    let site = tempfile::tempdir().unwrap();
    write_site(site.path(), &server);
    server.serve_dir(site.path().join("static"));
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("copy");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let r = c
        .call(json!({"type": "grabber_save", "project": {
            "name": "Copy", "start_url": server.url("/static/index.html"), "template": "site",
            "save_pages": true, "rewrite_links": true, "files_from_other_sites": false,
            "delay_ms": 0, "dest_dir": out.to_string_lossy()}}))
        .await;
    let pid = r["result"]["id"].as_i64().unwrap();
    c.call(json!({"type": "grabber_start", "project_id": pid, "download_all": true}))
        .await;
    c.wait_event(grabber_ready(pid)).await;

    let root = out
        .join(format!("127.0.0.1_{}", server.addr().port()))
        .join("static");
    let expect = [
        "index.html",
        "page2.html",
        "style.css",
        "file.zip",
        "img/a.jpg",
        "img/b.png",
        "img/c.jpg",
        "img/bg.gif",
    ];
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let index = std::fs::read_to_string(root.join("index.html")).unwrap_or_default();
        let page2 = std::fs::read_to_string(root.join("page2.html")).unwrap_or_default();
        if expect.iter().all(|p| root.join(p).exists())
            && index.contains(r#"href="page2.html""#)
            && page2.contains(r#"href="index.html""#)
        {
            break;
        }
        if Instant::now() >= deadline {
            let files: Vec<String> = walk(&out);
            let res = c
                .call(json!({"type": "grabber_results", "project_id": pid}))
                .await;
            panic!("site copy incomplete: {files:?}\n{index}\n{res}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let index = std::fs::read_to_string(root.join("index.html")).unwrap();
    // Absolute links now point at the local copies; others are unchanged.
    assert!(index.contains(r#"src="img/a.jpg""#), "{index}");
    assert!(index.contains(r#"href="page2.html""#), "{index}");
    assert!(
        index.contains("https://example.invalid/away.html"),
        "{index}"
    );
    assert!(index.contains("/static/private/secret.jpg"), "{index}");
    assert!(!root.join("private").exists(), "robots.txt obeyed");
    let page2 = std::fs::read_to_string(root.join("page2.html")).unwrap();
    assert!(page2.contains(r#"href="index.html""#), "{page2}");
    assert_eq!(
        std::fs::read(root.join("file.zip")).unwrap(),
        vec![7u8; 4000]
    );
}

fn walk(p: &Path) -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let path = e.path();
            if path.is_dir() {
                v.extend(walk(&path));
            } else {
                v.push(path.to_string_lossy().into_owned());
            }
        }
    }
    v
}

fn testhelper() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_vdmcore")).with_file_name("vdm-testhelper.exe")
}

fn signed_update(
    key: &vdm_update::SigningKey,
    url: String,
    installer: &[u8],
    version: &str,
    published_at: i64,
) -> Vec<u8> {
    let m = vdm_update::Manifest {
        product: "velocity".into(),
        channel: "stable".into(),
        version: version.into(),
        published_at,
        expires_at: published_at + 30 * 86_400,
        notes: "Faster downloads.".into(),
        notes_url: None,
        installer: vdm_update::Installer {
            url,
            sha256: vdm_update::sha256_hex(installer),
            size: installer.len() as u64,
            arch: "x64".into(),
        },
    };
    serde_json::to_vec(&vdm_update::sign(&m, key).unwrap()).unwrap()
}

fn update_state(state: &'static str) -> impl Fn(&Value) -> bool {
    move |m| m["event"] == "update" && m["status"]["state"] == state
}

#[tokio::test]
async fn update_check_download_install_and_virus_scan() {
    let helper = testhelper();
    assert!(helper.is_file(), "build vdm-testhelper first");
    let installer = std::fs::read(&helper).unwrap();
    let server = TestServer::start().unwrap();
    let site = tempfile::tempdir().unwrap();
    server.serve_dir(site.path());
    let key = vdm_update::signing_key_from_seed([9; 32]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    std::fs::write(site.path().join("setup.exe"), &installer).unwrap();
    let setup_url = server.url("/static/setup.exe");
    std::fs::write(
        site.path().join("update.json"),
        signed_update(&key, setup_url.clone(), &installer, "9.0.0", now - 60),
    )
    .unwrap();
    std::fs::write(site.path().join("clean.bin"), b"nothing to see").unwrap();
    std::fs::write(site.path().join("bad.bin"), b"xx VDM-TEST-THREAT xx").unwrap();

    let data = tempfile::tempdir().unwrap();
    let marker = data.path().join("installer-args.txt");
    let n = std::process::id();
    let mut core = Core::start_env(
        data.path(),
        format!(r"\\.\pipe\vdm-test-update-{n}"),
        &[
            (
                "VDM_UPDATE_PUBKEY",
                vdm_update::public_key_hex(&key.verifying_key()),
            ),
            ("VDM_TESTHELPER_OUT", marker.to_string_lossy().into_owned()),
        ],
    );
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    // Nothing is contacted until the user asks for it.
    let r = c.call(json!({"type": "update_status"})).await;
    assert_eq!(r["result"]["key_configured"], true, "{r}");
    assert_eq!(r["result"]["state"], "idle");
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["updates"]["url"] = json!(server.url("/static/update.json"));
    s["scan"] =
        json!({"enabled": true, "program": helper.to_string_lossy(), "args": ["scan", "{file}"]});
    let r = c.call(json!({"type": "set_settings", "settings": s})).await;
    assert_eq!(r["ok"], true, "{r}");

    // Check: a signed newer version is offered.
    let r = c.call(json!({"type": "update_check"})).await;
    assert_eq!(r["result"]["state"], "available", "{r}");
    assert_eq!(r["result"]["latest"]["version"], "9.0.0");
    assert_eq!(r["result"]["latest"]["notes"], "Faster downloads.");
    assert_eq!(r["result"]["latest"]["size"], installer.len() as u64);

    // Download: verified against the signed size and SHA-256.
    let r = c.call(json!({"type": "update_download"})).await;
    assert_eq!(r["ok"], true, "{r}");
    let ready = c.wait_event(update_state("ready")).await;
    assert_eq!(ready["status"]["downloaded"], installer.len() as u64);
    let saved = data
        .path()
        .join("updates")
        .join("Velocity-9.0.0-setup-x64.exe");
    assert_eq!(std::fs::read(&saved).unwrap(), installer);

    // Virus scan: a clean file gets no note, a flagged one does.
    let dl = data.path().join("dl");
    let add = |name: &str| {
        json!({"type": "add", "url": server.url(&format!("/static/{name}")), "start": true,
               "dest_dir": dl.to_string_lossy()})
    };
    let clean = c.call(add("clean.bin")).await["result"]["id"]
        .as_i64()
        .unwrap();
    c.wait_event(changed_with_status(clean, "completed")).await;
    let bad = c.call(add("bad.bin")).await["result"]["id"]
        .as_i64()
        .unwrap();
    let flagged = c
        .wait_event(move |m| {
            m["event"] == "changed"
                && m["download"]["id"] == bad
                && m["download"]["note"]
                    .as_str()
                    .is_some_and(|n| n.contains("Virus scan"))
        })
        .await;
    assert!(flagged["download"]["note"]
        .as_str()
        .unwrap()
        .contains("exit code 2"));
    let d = c
        .call(json!({"type": "detail", "download_id": clean}))
        .await;
    assert!(d["result"]["info"]["note"].is_null(), "{d}");

    // A tampered installer on disk is refused at install time.
    std::fs::write(&saved, b"tampered").unwrap();
    let r = c.call(json!({"type": "update_install"})).await;
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("does not match"));
    assert!(!marker.exists(), "the tampered installer must not run");

    // Refused by the user (the installer ends with an error): Velocity stays.
    let refuse = data.path().join("installer-args.txt.fail");
    std::fs::write(&refuse, "").unwrap();
    let r = c.call(json!({"type": "update_download"})).await;
    assert_eq!(r["ok"], true, "{r}");
    c.wait_event(update_state("ready")).await;
    let r = c.call(json!({"type": "update_install"})).await;
    assert_eq!(r["ok"], true, "{r}");
    c.wait_event(update_state("installing")).await;
    let back = c.wait_event(update_state("ready")).await;
    assert!(back["status"]["error"].is_string(), "{back}");
    std::fs::remove_file(&refuse).unwrap();
    std::fs::remove_file(&marker).unwrap();

    // Download again and install: the installer runs with silent switches and
    // vdmcore exits.
    let r = c.call(json!({"type": "update_download"})).await;
    assert_eq!(r["ok"], true, "{r}");
    c.wait_event(update_state("ready")).await;
    let r = c.call(json!({"type": "update_install"})).await;
    assert_eq!(r["ok"], true, "{r}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while core.child.try_wait().unwrap().is_none() {
        assert!(
            Instant::now() < deadline,
            "vdmcore did not exit after install"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() {
        assert!(Instant::now() < deadline, "installer did not run");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        "/SILENT\n/SUPPRESSMSGBOXES\n/NORESTART\n/LAUNCH"
    );
    drop(c);

    // Restarted: the offer is remembered; older or forged information is refused.
    let core = Core::start_env(
        data.path(),
        format!(r"\\.\pipe\vdm-test-update2-{n}"),
        &[(
            "VDM_UPDATE_PUBKEY",
            vdm_update::public_key_hex(&key.verifying_key()),
        )],
    );
    let mut c = Client::connect(&core).await;
    let r = c.call(json!({"type": "update_status"})).await;
    assert_eq!(r["result"]["state"], "available", "{r}");
    std::fs::write(
        site.path().join("update.json"),
        signed_update(&key, setup_url.clone(), &installer, "9.0.1", now - 3600),
    )
    .unwrap();
    let r = c.call(json!({"type": "update_check"})).await;
    assert!(
        r["result"]["error"].as_str().unwrap().contains("older"),
        "{r}"
    );
    let other = vdm_update::signing_key_from_seed([10; 32]);
    std::fs::write(
        site.path().join("update.json"),
        signed_update(&other, setup_url, &installer, "9.0.2", now),
    )
    .unwrap();
    let r = c.call(json!({"type": "update_check"})).await;
    assert!(
        r["result"]["error"]
            .as_str()
            .unwrap()
            .contains("not signed with a trusted key"),
        "{r}"
    );
}

#[test]
fn shutdown_command_stops_the_running_service() {
    let data = tempfile::tempdir().unwrap();
    let n = std::process::id();
    let pipe = format!(r"\\.\pipe\vdm-test-shutdown-{n}");
    let mut core = Core::start_with(data.path(), pipe.clone());
    let _ = core.token();
    let status = Command::new(env!("CARGO_BIN_EXE_vdmcore"))
        .arg("--shutdown")
        .env("VDM_DATA_DIR", data.path())
        .env("VDM_PIPE_NAME", &pipe)
        .status()
        .unwrap();
    assert!(status.success());
    // By the time --shutdown returns, the service has exited.
    assert!(
        core.child.try_wait().unwrap().is_some() || {
            std::thread::sleep(Duration::from_millis(500));
            core.child.try_wait().unwrap().is_some()
        }
    );
    assert!(!data.path().join("ipc.token").exists());
    // Nothing running: still succeeds.
    let status = Command::new(env!("CARGO_BIN_EXE_vdmcore"))
        .arg("--shutdown")
        .env("VDM_DATA_DIR", data.path())
        .env("VDM_PIPE_NAME", &pipe)
        .status()
        .unwrap();
    assert!(status.success());
}

#[tokio::test]
async fn site_video_through_ytdlp_with_expired_address_refresh() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let answer = data.path().join("ytdlp.json");
    let ytdlp_json = |video_url: String| {
        json!({
            "title": "Test: Clip", "extractor_key": "TestSite", "duration": 10,
            "formats": [
                {"format_id": "18", "ext": "mp4", "protocol": "https", "url": video_url,
                 "vcodec": "avc1.42001E", "acodec": "mp4a.40.2", "height": 360, "fps": 30, "tbr": 500.0,
                 "filesize": 2_500_000, "downloader_options": {"http_chunk_size": 1_000_000},
                 "http_headers": {"User-Agent": "SiteAgent/1.0", "Accept-Language": "en"}},
                {"format_id": "140", "ext": "m4a", "protocol": "https", "url": server.url("/file/300000?seed=78"),
                 "vcodec": "none", "acodec": "mp4a.40.2", "abr": 128.0, "filesize": 300_000, "language": "en"},
                {"format_id": "drm", "ext": "mp4", "protocol": "https", "url": server.url("/file/1"),
                 "vcodec": "avc1", "height": 2160, "has_drm": true}
            ]
        })
        .to_string()
    };
    // The first answer's address has expired (403); the page read again gives a fresh one.
    std::fs::write(
        &answer,
        ytdlp_json(server.url("/expiring/2500000?seed=77&exp=1")),
    )
    .unwrap();
    let core = Core::start_env(
        data.path(),
        format!(r"\\.\pipe\vdm-test-{}-site", std::process::id()),
        &[(
            "VDM_TESTHELPER_YTDLP",
            answer.to_string_lossy().into_owned(),
        )],
    );
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["media"]["ytdlp_path"] = json!(testhelper().to_string_lossy());
    assert_eq!(
        c.call(json!({"type": "set_settings", "settings": s})).await["ok"],
        true
    );

    let st = c.call(json!({"type": "ytdlp_status"})).await;
    assert_eq!(st["result"]["version"], "2099.01.01", "{st}");

    let page = "https://video.test/watch?v=1";
    let info = c
        .call(json!({"type": "media_probe", "add": {"url": page, "media": {"source": "site"}}}))
        .await;
    assert_eq!(info["ok"], true, "{info}");
    assert_eq!(info["result"]["kind"], "site");
    assert_eq!(info["result"]["title"], "Test: Clip");
    let variants = info["result"]["variants"].as_array().unwrap();
    assert_eq!(variants.len(), 1, "the DRM format is not offered: {info}");
    assert_eq!(variants[0]["size"], 2_500_000);

    let r = c
        .call(
            json!({"type": "add", "url": page, "dest_dir": out.to_string_lossy(), "start": true,
            "page_title": "Test Clip - Site", "media": {"source": "site"}}),
        )
        .await;
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(
        r["result"]["file_name"], "Test_ Clip.mp4",
        "named after the video title"
    );
    let id = r["result"]["id"].as_i64().unwrap();
    std::fs::write(&answer, ytdlp_json(server.url("/file/2500000?seed=77"))).unwrap();

    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    let got = std::fs::read(&path).unwrap();
    assert_eq!(got.len(), 2_500_000);
    assert!(
        got == vdm_testserver::expected_bytes(77, 0, 0, 2_500_000),
        "content differs"
    );

    // Sound only, from the cached page.
    let r = c
        .call(
            json!({"type": "add", "url": page, "dest_dir": out.to_string_lossy(), "start": true,
            "allow_duplicate": true, "media": {"source": "site", "audio_only": true}}),
        )
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let id = r["result"]["id"].as_i64().unwrap();
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    assert!(path.ends_with(".m4a"), "{path}");
    assert!(std::fs::read(&path).unwrap() == vdm_testserver::expected_bytes(78, 0, 0, 300_000));

    // The extension read the open page: the menu does not wait for yt-dlp, and
    // a page that told the addresses (Facebook) is never read again.
    std::fs::remove_file(&answer).unwrap();
    let told = json!({"title": "AC/DC: Live", "formats": [
        {"format_id": "hd", "ext": "mp4", "video_ext": "mp4", "url": server.url("/file/400000?seed=79")}
    ]})
    .to_string();
    let page2 = "https://video.test/watch?v=2";
    let info = c
        .call(json!({"type": "media_probe", "add": {"url": page2, "page_media": told, "media": {"source": "site"}}}))
        .await;
    assert_eq!(info["result"]["variants"][0]["label"], "HD", "{info}");
    let r = c
        .call(
            json!({"type": "add", "url": page2, "dest_dir": out.to_string_lossy(), "start": true,
            "page_media": told, "media": {"source": "site", "video": "hd"}}),
        )
        .await;
    assert_eq!(r["result"]["file_name"], "AC_DC_ Live.mp4", "{r}");
    let id = r["result"]["id"].as_i64().unwrap();
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    assert!(std::fs::read(&path).unwrap() == vdm_testserver::expected_bytes(79, 0, 0, 400_000));

    // Picked in the browser's video panel: the download window is asked for
    // like for any file, and learns the name and size before it starts.
    let picked = json!({"url": page2, "page_media": told, "page_title": "Tab title", "media": {"source": "site", "video": "hd"}});
    let r = c.call(json!({"type": "browser_add", "add": picked})).await;
    assert_eq!(r["result"]["awaiting_confirmation"], true, "{r}");
    let p = c.call(json!({"type": "take_pending_adds"})).await;
    let add = p["result"][0]["add"].clone();
    assert_eq!(add["page_media"], told, "kept for the download");
    assert_eq!(add["media"]["video"], "hd");
    let r = c.call(json!({"type": "probe_url", "add": add})).await;
    assert_eq!(r["result"]["file_name"], "AC_DC_ Live.mp4", "{r}");
    assert_eq!(r["result"]["category"], "Video", "{r}");

    // A list without addresses (YouTube): shown at once, the choice is matched
    // to what yt-dlp reports.
    std::fs::write(&answer, ytdlp_json(server.url("/file/2500000?seed=77"))).unwrap();
    let list = json!({"listing": true, "formats": [
        {"format_id": "134", "ext": "mp4", "vcodec": "avc1", "acodec": "none", "height": 360, "fps": 30, "url": page}
    ]})
    .to_string();
    let page3 = "https://video.test/watch?v=3";
    let info = c
        .call(json!({"type": "media_probe", "add": {"url": page3, "page_media": list, "media": {"source": "site"}}}))
        .await;
    assert_eq!(info["result"]["variants"][0]["label"], "360p", "{info}");
    let r = c
        .call(
            json!({"type": "add", "url": page3, "dest_dir": out.to_string_lossy(), "start": true,
            "page_media": list, "media": {"source": "site", "video": "134"}}),
        )
        .await;
    let id = r["result"]["id"].as_i64().expect("added");
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap().to_owned();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 2_500_000);

    // A site that turns programs away is asked again as a browser, then with
    // the cookies the browser sent; the cookie file is gone afterwards.
    let (log, need) = (
        data.path().join("ytdlp.json.log"),
        data.path().join("ytdlp.json.need"),
    );
    let calls = |log: &std::path::Path| -> Vec<String> {
        let t = std::fs::read_to_string(log).unwrap();
        std::fs::write(log, "").unwrap();
        t.lines().map(str::to_owned).collect()
    };
    std::fs::write(&log, "").unwrap();
    std::fs::write(&need, "--impersonate").unwrap();
    let probe = |url: &str| json!({"type": "media_probe", "add": {"url": url, "referer": "https://blog.test/", "cookie": "sid=1", "media": {"source": "site"}}});
    let info = c.call(probe("https://video.test/watch?v=4")).await;
    assert_eq!(info["ok"], true, "{info}");
    let l = calls(&log);
    assert_eq!(l.len(), 2, "{l:?}");
    assert!(l
        .iter()
        .all(|a| a.contains("Referer:https://blog.test/") && !a.contains("--cookies")));
    std::fs::write(&need, "--cookies").unwrap();
    let info = c.call(probe("https://video.test/watch?v=5")).await;
    assert_eq!(info["ok"], true, "{info}");
    let l = calls(&log);
    assert_eq!(l.len(), 3, "{l:?}");
    assert!(
        l[2].contains(".video.test") && l[2].contains("sid"),
        "{l:?}"
    );
    let jar = l[2]
        .split("--cookies ")
        .nth(1)
        .unwrap()
        .split(".txt")
        .next()
        .unwrap();
    assert!(!std::path::Path::new(&format!("{jar}.txt")).exists());
    std::fs::remove_file(&need).unwrap();

    // YouTube addresses that refuse the end of the file: the page is read again.
    let youtube = |v: &str| json!({"type": "media_probe", "add": {"url": format!("https://{}/watch?v={v}", "www.youtube.com"), "media": {"source": "site"}}});
    assert_eq!(c.call(youtube("aaaaaaaaaaa")).await["ok"], true);
    assert_eq!(calls(&log).len(), 1, "good addresses: read once");
    std::fs::write(
        &answer,
        ytdlp_json(server.url("/expiring/2500000?seed=77&exp=1")),
    )
    .unwrap();
    assert_eq!(c.call(youtube("bbbbbbbbbbb")).await["ok"], true);
    assert_eq!(calls(&log).len(), 4, "three more tries, then as it is");

    // A page yt-dlp cannot read: its error reaches the user.
    std::fs::remove_file(&answer).unwrap();
    let bad = c
        .call(json!({"type": "media_probe", "add": {"url": "https://video.test/gone", "media": {"source": "site"}}}))
        .await;
    assert_eq!(bad["ok"], false);
    assert!(
        bad["error"].as_str().unwrap().contains("Video unavailable"),
        "{bad}"
    );
}

#[tokio::test]
async fn move_and_rename_finished_download() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let r = c
        .call(json!({"type": "add", "url": server.url("/file/5000?seed=40&name=a.bin"), "dest_dir": out.to_string_lossy(), "start": true}))
        .await;
    let id = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id, "completed")).await;
    std::fs::write(out.join("taken.bin"), b"x").unwrap();

    // Never onto an existing file.
    let r = c
        .call(json!({"type": "move_download", "download_id": id, "file_name": "taken.bin"}))
        .await;
    assert_eq!(r["ok"], false, "{r}");
    assert!(out.join("a.bin").is_file());

    // Into another folder with a new (sanitized) name.
    let sub = out.join("moved");
    let r = c
        .call(json!({"type": "move_download", "download_id": id, "dest_dir": sub.to_string_lossy(), "file_name": "..\\new:name.bin"}))
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let path = r["result"]["final_path"].as_str().unwrap().to_owned();
    assert!(path.starts_with(&*sub.to_string_lossy()), "{path}");
    assert!(!out.join("a.bin").exists());
    assert_eq!(
        std::fs::read(&path).unwrap(),
        vdm_testserver::expected_bytes(40, 0, 0, 5000)
    );
    let list = c.call(json!({"type": "list"})).await;
    assert_eq!(list["result"][0]["final_path"], path);

    // Relative folders are refused.
    let r = c
        .call(json!({"type": "move_download", "download_id": id, "dest_dir": "rel"}))
        .await;
    assert_eq!(r["ok"], false);
}

/// A drive letter made with `subst` for the test; removed when dropped.
struct SubstDrive(String);
impl Drop for SubstDrive {
    fn drop(&mut self) {
        let _ = Command::new("subst").args([&self.0, "/d"]).status();
    }
}

#[tokio::test]
async fn download_waits_for_a_missing_drive_and_continues() {
    let Some(letter) = ('M'..='Y')
        .rev()
        .map(|c| format!("{c}:"))
        .find(|d| !Path::new(&format!("{d}\\")).exists())
    else {
        eprintln!("no free drive letter: skipped");
        return;
    };
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let backing = data.path().join("drive");
    std::fs::create_dir_all(&backing).unwrap();
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;

    // The folder's drive is not there (an unplugged USB disk): the download waits.
    let r = c
        .call(
            json!({"type": "add", "url": server.url("/file/200000?seed=44&name=w.bin"),
            "dest_dir": format!("{letter}\\out"), "start": true}),
        )
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let id = r["result"]["id"].as_i64().unwrap();
    let waiting = c.wait_event(changed_with_status(id, "paused")).await;
    let note = waiting["download"]["note"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    assert!(note.contains(&letter), "{waiting}");

    // The drive comes back: the download continues by itself.
    let ok = Command::new("subst")
        .arg(&letter)
        .arg(&backing)
        .status()
        .unwrap();
    assert!(ok.success(), "subst failed");
    let _drive = SubstDrive(letter.clone());
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    assert!(done["download"]["note"].is_null(), "{done}");
    let got = std::fs::read(backing.join("out").join("w.bin")).unwrap();
    assert!(got == vdm_testserver::expected_bytes(44, 0, 0, 200_000));
}

/// The questions and per-download options behind the classic dialogs: name and
/// size before adding, chosen category, description, completion actions,
/// User-Agent, last try, and a server with its own connection limit.
#[tokio::test]
async fn file_info_description_and_completion_options() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let log = data.path().join("actions.log");
    let core = Core::start_env(
        data.path(),
        format!(r"\\.\pipe\vdm-test-info-{}", std::process::id()),
        &[("VDM_TEST_ACTIONS_LOG", log.to_string_lossy().into_owned())],
    );
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["default_dir"] = json!(data.path().join("dl"));
    for cat in s["categories"].as_array_mut().unwrap() {
        cat["folder"] = json!(data.path().join(cat["name"].as_str().unwrap()));
    }
    s["user_agent"] = json!("TestAgent/1.0\r\nX-Bad: 1");
    s["network"]["host_limits"] = json!([{"host": "HTTP://127.0.0.1/x", "connections": 1}]);
    let s = c.call(json!({"type": "set_settings", "settings": s})).await["result"].clone();
    assert_eq!(s["user_agent"], "TestAgent/1.0X-Bad: 1");
    assert_eq!(s["network"]["host_limits"][0]["host"], "127.0.0.1");

    let url = server.url("/file/3000000?seed=7&rate=1500000&name=report.pdf");
    let r = c
        .call(json!({"type": "probe_url", "add": {"url": url}}))
        .await;
    assert_eq!(r["result"]["file_name"], "report.pdf", "{r}");
    assert_eq!(r["result"]["size"], 3_000_000);
    assert_eq!(r["result"]["category"], "Documents");
    let r = c
        .call(json!({"type": "probe_url", "add": {"url": server.url("/nothing-here")}}))
        .await;
    assert_eq!(r["ok"], false);

    server.reset_peak();
    let r = c
        .call(
            json!({"type": "add", "url": url, "start": true, "connections": 8,
            "category": "Video", "description": " first "}),
        )
        .await;
    let id = r["result"]["id"].as_i64().unwrap();
    assert_eq!(r["result"]["category"], "Video", "{r}");
    assert_eq!(r["result"]["description"], "first");
    let ev = c.wait_event(changed_with_status(id, "downloading")).await;
    assert!(ev["download"]["last_try_at"].as_i64().unwrap() > 1_700_000_000);
    // Both can be changed while it runs, and survive the running checkpoints.
    let r = c
        .call(json!({"type": "set_description", "download_id": id, "description": "second"}))
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let r = c
        .call(json!({"type": "set_after", "download_id": id, "after":
            {"hide_dialog": true, "actions": [{"kind": "hibernate"}, {"kind": "bogus"}]}}))
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let d = &done["download"];
    assert_eq!(d["description"], "second");
    assert_eq!(d["category"], "Video", "the user's choice stays");
    assert!(Path::new(d["final_path"].as_str().unwrap()).starts_with(data.path().join("Video")));
    assert_eq!(d["after"]["actions"].as_array().unwrap().len(), 1);
    assert_eq!(server.peak_concurrency(), 1, "the server's own limit");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(&log).is_ok_and(|t| t.contains("hibernate")) {
        assert!(Instant::now() < deadline, "completion action did not run");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // A dial-up connection that cannot be made holds downloads back.
    let mut s2 = s.clone();
    s2["dialup"] =
        json!({"enabled": true, "entry": "Velocity test: no such connection", "attempts": 1});
    c.call(json!({"type": "set_settings", "settings": s2}))
        .await;
    let url = server.url("/file/1000?seed=8&name=held.bin");
    let r = c
        .call(json!({"type": "add", "url": url, "start": true}))
        .await;
    let id = r["result"]["id"].as_i64().unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let r = c.call(json!({"type": "detail", "download_id": id})).await;
    assert_eq!(r["result"]["info"]["status"], "queued", "{r}");
    c.call(json!({"type": "set_settings", "settings": s})).await;
    c.wait_event(changed_with_status(id, "completed")).await;
}

fn unique_pipe(tag: &str) -> String {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(r"\\.\pipe\vdm-{tag}-{}-{n}", std::process::id())
}

/// "Refresh address": the browser downloads the file again, and the waiting
/// download continues from the new address instead of a second one starting.
#[tokio::test]
async fn expired_address_is_replaced_by_the_browsers_next_download() {
    let server = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let old = server.url("/expiring/300000?seed=61&name=film.zip&exp=1");
    let r = c
        .call(json!({"type": "add", "url": old, "file_name": "film.zip", "dest_dir": out.to_string_lossy(), "start": true}))
        .await;
    let id = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id, "failed")).await;
    let r = c
        .call(json!({"type": "capture_refresh", "download_id": id}))
        .await;
    assert_eq!(r["ok"], true, "{r}");

    // Another file is not taken for it: it waits for confirmation as usual.
    let other = server.url("/file/10?name=other.pdf");
    let r = c
        .call(json!({"type": "browser_add", "add": {"url": other, "file_name": "other.pdf"}}))
        .await;
    assert_eq!(r["result"]["awaiting_confirmation"], true, "{r}");

    let new = server.url("/expiring/300000?seed=61&name=film.zip&exp=99999999999");
    let r = c
        .call(json!({"type": "browser_add", "add": {"url": new, "file_name": "Film.zip", "cookie": "sid=2"}}))
        .await;
    assert_eq!(r["result"]["started"], true, "{r}");
    assert_eq!(r["result"]["download"]["id"], id);
    let done = c.wait_event(changed_with_status(id, "completed")).await;
    let path = done["download"]["final_path"].as_str().unwrap();
    assert_eq!(
        std::fs::read(path).unwrap(),
        expected_bytes(61, 0, 0, 300_000)
    );
    assert!(server
        .requests()
        .iter()
        .any(|q| q.uri.contains("exp=99999999999") && q.cookie.as_deref() == Some("sid=2")));
    let list = c.call(json!({"type": "list"})).await;
    assert_eq!(
        list["result"].as_array().unwrap().len(),
        1,
        "no second download"
    );

    // Only once, and not for finished downloads.
    let r = c
        .call(json!({"type": "browser_add", "add": {"url": new, "file_name": "film.zip"}}))
        .await;
    assert_eq!(r["result"]["awaiting_confirmation"], true, "{r}");
    let r = c
        .call(json!({"type": "capture_refresh", "download_id": id}))
        .await;
    assert_eq!(r["ok"], false);
}

/// The proxy of a browser extension is used only after the user allowed it,
/// and a queue can have its own number of retries.
#[tokio::test]
async fn browser_proxy_is_opt_in_and_queues_have_their_own_retries() {
    let proxy = TestServer::start().unwrap();
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let core = Core::start(data.path());
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let mut s = c.call(json!({"type": "get_settings"})).await["result"].clone();
    s["network"]["proxy_mode"] = json!("none");
    s["queues"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "once", "name": "Once", "max_retries": 0, "start_at_launch": true}));
    s["max_retries"] = json!(3);
    c.call(json!({"type": "set_settings", "settings": s.clone()}))
        .await;
    c.call(json!({"type": "start_queue", "queue_id": "once"}))
        .await;
    // The name does not exist: only the proxy can answer for it.
    let add = |c: &str| {
        json!({"type": "add", "url": format!("http://files.invalid/file/5000?seed=62&n={c}"), "queue_id": "once",
            "dest_dir": out.to_string_lossy(), "start": true, "proxy": format!("http://{}", proxy.addr())})
    };
    let r = c.call(add("a")).await;
    let id = r["result"]["id"].as_i64().unwrap();
    // No retries in this queue: fails at once instead of after 3 more tries.
    c.wait_event(changed_with_status(id, "failed")).await;
    assert!(proxy.requests().is_empty(), "not allowed yet");

    s["browser"]["use_browser_proxy"] = json!(true);
    c.call(json!({"type": "set_settings", "settings": s})).await;
    let r = c.call(add("b")).await;
    let id = r["result"]["id"].as_i64().unwrap();
    // A queue stops once it has finished its downloads: wait for that, start it again.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    c.call(json!({"type": "start_queue", "queue_id": "once"}))
        .await;
    c.wait_event(changed_with_status(id, "completed")).await;
    assert!(proxy
        .requests()
        .iter()
        .any(|q| q.uri.starts_with("http://files.invalid/")));

    // One failure answer from the server, no retries: failed after one request.
    let direct = TestServer::start().unwrap();
    let url = direct.url("/file/5000?seed=63&failfirst=1");
    let mut req = json!({"type": "add", "url": url, "queue_id": "once", "dest_dir": out.to_string_lossy(), "start": true});
    let r = c.call(req.clone()).await;
    let id = r["result"]["id"].as_i64().unwrap();
    // A queue stops once it has finished its downloads: wait for that, start it again.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    c.call(json!({"type": "start_queue", "queue_id": "once"}))
        .await;
    c.wait_event(changed_with_status(id, "failed")).await;
    // The main queue uses the general setting and gets the file.
    req["url"] = json!(direct.url("/file/5000?seed=64&failfirst=1"));
    req["queue_id"] = json!("main");
    let r = c.call(req).await;
    let id = r["result"]["id"].as_i64().unwrap();
    c.wait_event(changed_with_status(id, "completed")).await;
}

/// Signed in, on a schedule, with an action at the end.
#[tokio::test]
async fn site_grabber_sign_in_schedule_and_completion_action() {
    let server = TestServer::start().unwrap();
    let site = tempfile::tempdir().unwrap();
    write_site(site.path(), &server);
    std::fs::write(
        site.path().join("static/page2.html"),
        r#"<a href="/static/logout.html">Log out</a><img src="img/c.jpg">"#,
    )
    .unwrap();
    std::fs::write(site.path().join("static/logout.html"), "bye").unwrap();
    server.serve_dir(site.path().join("static"));
    let data = tempfile::tempdir().unwrap();
    let out = data.path().join("out");
    let actions = data.path().join("actions.log");
    let env = [(
        "VDM_TEST_ACTIONS_LOG",
        actions.to_string_lossy().into_owned(),
    )];
    let core = Core::start_env(data.path(), unique_pipe("grab"), &env);
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let mut project = json!({
        "name": "Members", "start_url": server.url("/static/index.html"), "file_types": ["jpg"],
        "delay_ms": 0, "dest_dir": out.to_string_lossy(),
        "after": [{"kind": "hibernate"}, {"kind": "format"}]});
    let r = c
        .call(json!({"type": "grabber_save", "project": project}))
        .await;
    let pid = r["result"]["id"].as_i64().unwrap();
    assert_eq!(r["result"]["after"].as_array().unwrap().len(), 1, "{r}");
    let r = c
        .call(
            json!({"type": "grabber_sign_in", "project_id": pid, "cookies": [
            {"name": "sid", "value": "s3ss", "domain": "127.0.0.1", "path": "/"},
            {"name": "x", "value": "no", "domain": "elsewhere.test", "path": "/"}]}),
        )
        .await;
    assert_eq!(r["ok"], true, "{r}");
    let list = c.call(json!({"type": "grabber_list"})).await;
    assert_eq!(list["result"][0]["signed_in"], true);

    c.call(json!({"type": "grabber_start", "project_id": pid, "download_all": true}))
        .await;
    let ready = c.wait_event(grabber_ready(pid)).await;
    assert!(ready["run"]["bytes"].as_u64().unwrap() > 100, "{ready}");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !actions.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        std::fs::read_to_string(&actions).unwrap().trim(),
        "hibernate",
        "once, after the last file"
    );
    let img = out
        .join(format!("127.0.0.1_{}", server.addr().port()))
        .join("static/img");
    assert!(img.join("a.jpg").exists() && img.join("c.jpg").exists());
    let log = server.requests();
    assert!(!log.iter().any(|q| q.uri.contains("logout")));
    for q in log.iter().filter(|q| q.uri.contains("/static/")) {
        assert_eq!(q.cookie.as_deref(), Some("sid=s3ss"), "{}", q.uri);
    }

    // A start time: fires when vdmcore runs during that minute. The sign-in is
    // gone after the restart (kept in memory only).
    while vdm_core::schedule::local_now().hhmm() != {
        tokio::time::sleep(Duration::from_secs(5)).await;
        vdm_core::schedule::local_now().hhmm()
    } {}
    project["id"] = json!(pid);
    project["after"] = json!([]);
    project["schedule"] =
        json!({"enabled": true, "start_time": vdm_core::schedule::local_now().hhmm()});
    let before = server.requests().len();
    // Saved while this minute's schedule has already been looked at.
    c.call(json!({"type": "grabber_save", "project": project}))
        .await;
    drop(c);
    drop(core);
    // Written anew by the next vdmcore.
    std::fs::remove_file(data.path().join("ipc.token")).unwrap();
    let core = Core::start_env(data.path(), unique_pipe("grab"), &env);
    let mut c = Client::connect(&core).await;
    c.call(json!({"type": "subscribe"})).await;
    let list = c.call(json!({"type": "grabber_list"})).await;
    assert_eq!(list["result"][0]["signed_in"], false);
    let deadline = Instant::now() + Duration::from_secs(15);
    while server.requests().len() < before + 2 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(server.requests().len() >= before + 2, "started by itself");
}
