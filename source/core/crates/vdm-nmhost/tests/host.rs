//! Runs the real vdm-nmhost.exe the way a browser does (stdin/stdout framing,
//! caller ID on the command line) against an isolated vdmcore that the host
//! itself starts.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{json, Value};
use vdm_nmhost::{read_message, write_message, DEV_CHROMIUM_ID, FIREFOX_ID};
use vdm_testserver::TestServer;

const HOST: &str = env!("CARGO_BIN_EXE_vdm-nmhost");

fn core_exe() -> PathBuf {
    // vdmcore.exe is built into the same target directory.
    Path::new(HOST).with_file_name("vdmcore.exe")
}

struct Env {
    data: tempfile::TempDir,
    pipe: String,
}

impl Env {
    fn new() -> Env {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Env {
            data: tempfile::tempdir().unwrap(),
            pipe: format!("vdm-nmtest-{}-{n}", std::process::id()),
        }
    }
    fn cmd(&self) -> Command {
        let mut c = Command::new(HOST);
        c.env("VDM_DATA_DIR", self.data.path())
            .env("VDM_PIPE_NAME", &self.pipe)
            .env("VDM_NO_TRAY", "1")
            .env("VDM_CORE_PATH", core_exe());
        c
    }
    fn host(&self, args: &[&str]) -> Child {
        self.cmd()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }
}

impl Drop for Env {
    /// Stop the vdmcore the host started (if any) through its own pipe.
    fn drop(&mut self) {
        let Ok(token) = std::fs::read_to_string(self.data.path().join("ipc.token")) else {
            return;
        };
        let Ok(mut pipe) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\.\pipe\{}", self.pipe))
        else {
            return;
        };
        let mut send = |v: Value| {
            let _ = vdm_proto::write_frame(&mut pipe, &serde_json::to_vec(&v).unwrap());
            let _ = vdm_proto::read_frame(&mut pipe);
        };
        send(
            json!({"id": 1, "type": "hello", "token": token.trim(), "client": "test", "protocol": 1}),
        );
        send(json!({"id": 2, "type": "shutdown"}));
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

fn exchange(host: &mut Child, msgs: &[Value]) -> Vec<Value> {
    let mut stdin = host.stdin.take().unwrap();
    for m in msgs {
        write_message(&mut stdin, m).unwrap();
    }
    stdin.flush().unwrap();
    let mut out = host.stdout.take().unwrap();
    let replies = msgs
        .iter()
        .map(|_| read_message(&mut out).unwrap().expect("reply"))
        .collect();
    drop(stdin); // the browser closes the port
    assert!(host.wait().unwrap().success());
    replies
}

#[test]
fn extension_messages_reach_the_core() {
    let server = TestServer::start().unwrap();
    let env = Env::new();
    let origin = format!("chrome-extension://{DEV_CHROMIUM_ID}/");
    let mut host = env.host(&[&origin, "--parent-window=0"]);
    let url = server.url("/file/2048?seed=61&name=from-browser.zip");
    let replies = exchange(
        &mut host,
        &[
            json!({"id": 1, "type": "ping"}),
            json!({"id": 2, "type": "get_config"}),
            json!({"id": 3, "type": "add", "downloads": [{"url": url, "referer": "https://page.test/", "cookie": "sid=xyz"}]}),
        ],
    );
    assert_eq!(replies[0]["ok"], true, "{}", replies[0]);
    assert!(replies[0]["result"]["core_version"].is_string());
    assert_eq!(replies[1]["result"]["confirm_dialog"], true);
    assert_eq!(replies[2]["result"][0]["ok"], true, "{}", replies[2]);
    assert_eq!(replies[2]["result"][0]["awaiting_confirmation"], true);

    // A second host process (the browser starts one per message) reuses the running core.
    let mut host = env.host(&[&origin]);
    let r = exchange(&mut host, &[json!({"id": 9, "type": "ping"})]);
    assert_eq!(r[0]["ok"], true);
}

#[test]
fn unknown_callers_are_refused() {
    let env = Env::new();
    let refused = |args: &[&str]| !env.host(args).wait().unwrap().success();
    assert!(refused(&[
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"
    ]));
    assert!(refused(&["C:\\manifest.json", "someone-else@example.com"]));
    assert!(refused(&[]));
    // The Firefox ID is accepted; with no message the host just exits cleanly.
    let mut h = env.host(&["C:\\manifest.json", FIREFOX_ID]);
    drop(h.stdin.take());
    assert!(h.wait().unwrap().success());
}

#[test]
fn registration_round_trip_in_test_registry_key() {
    let env = Env::new();
    let base = format!(r"Software\VelocityTest-{}", std::process::id());
    let extra = "b".repeat(32);
    let run = |args: &[&str]| env.cmd().args(args).output().unwrap();

    let o = run(&[
        "--register",
        "--registry-base",
        &base,
        "--extra-chromium-id",
        &extra,
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let read = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(env.data.path().join("nmhost").join(name)).unwrap())
            .unwrap()
    };
    let m = read("chromium.json");
    assert_eq!(m["name"], "com.velocity_dm.nmhost");
    assert_eq!(m["type"], "stdio");
    assert_eq!(
        m["allowed_origins"][0],
        format!("chrome-extension://{DEV_CHROMIUM_ID}/")
    );
    assert_eq!(
        m["allowed_origins"][1],
        format!("chrome-extension://{extra}/")
    );
    assert!(Path::new(m["path"].as_str().unwrap()).is_absolute());
    assert_eq!(read("firefox.json")["allowed_extensions"][0], FIREFOX_ID);

    let status = |env_run: &dyn Fn(&[&str]) -> std::process::Output| -> Value {
        serde_json::from_slice(&env_run(&["--status", "--registry-base", &base]).stdout).unwrap()
    };
    let s = status(&run);
    assert_eq!(s.as_object().unwrap().len(), 5);
    assert!(s.as_object().unwrap().values().all(|v| v == true), "{s}");

    // A store ID added at registration is accepted as a caller.
    let mut h = env.host(&[&format!("chrome-extension://{extra}/")]);
    drop(h.stdin.take());
    assert!(h.wait().unwrap().success());

    assert!(!run(&[
        "--register",
        "--registry-base",
        &base,
        "--extra-chromium-id",
        "NOT-AN-ID"
    ])
    .status
    .success());
    // One browser off, the others stay; then on again.
    let one = |cmd: &str, name: &str| {
        run(&[cmd, "--registry-base", &base, "--only", name])
            .status
            .success()
    };
    assert!(one("--unregister", r"Microsoft\Edge"));
    let s = status(&run);
    assert_eq!(s[r"Microsoft\Edge"], false, "{s}");
    assert_eq!(s[r"Google\Chrome"], true, "{s}");
    assert!(one("--register", r"Microsoft\Edge"));
    assert_eq!(status(&run)[r"Microsoft\Edge"], true);
    assert!(!one("--unregister", "Netscape"));

    assert!(run(&["--unregister", "--registry-base", &base])
        .status
        .success());
    let s = status(&run);
    assert!(s.as_object().unwrap().values().all(|v| v == false), "{s}");
    // Unregistering leaves no empty keys behind under the test base.
    let left = Command::new("reg")
        .args(["query", &format!(r"HKCU\{base}"), "/s"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&left.stdout);
    assert!(
        !text.contains("NativeMessagingHosts"),
        "empty keys left behind:\n{text}"
    );
    let _ = Command::new("reg")
        .args(["delete", &format!(r"HKCU\{base}"), "/f"])
        .output();
}
