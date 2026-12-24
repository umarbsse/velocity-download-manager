//! Robustness of the native messaging host, which reads whatever a browser
//! extension (or a page that compromised it) sends. Besides never panicking,
//! every message must map to one of the few core requests the browser is
//! allowed to make, with the fields it may set. See `tools/fuzzkit`.

use serde_json::{json, Value};
use vdm_fuzzkit::Fuzzer;
use vdm_nmhost::{handle, parse_caller, read_message, CoreApi};

struct Recorder(Vec<Value>);

impl CoreApi for Recorder {
    fn call(&mut self, body: Value) -> Result<Value, String> {
        self.0.push(body);
        Ok(json!({"started": true, "enabled": true}))
    }
    fn version(&self) -> Option<String> {
        Some("1.0".into())
    }
}

const ALLOWED: &[&str] = &[
    "get_browser_config",
    "show_ui",
    "browser_add",
    "media_probe",
    "add",
];

fn check_calls(calls: &[Value]) {
    for c in calls {
        let t = c["type"].as_str().unwrap_or("");
        assert!(
            ALLOWED.contains(&t),
            "extension reached core request {t:?}: {c}"
        );
        let add = if t == "add" { c } else { &c["add"] };
        if t == "add" || t == "browser_add" || t == "media_probe" {
            let url = add["url"].as_str().unwrap_or("");
            let u = url::Url::parse(url).unwrap_or_else(|e| panic!("{url:?}: {e}"));
            assert!(
                matches!(
                    u.scheme(),
                    "http" | "https" | "ftp" | "mms" | "mmsh" | "mmst"
                ),
                "{url}"
            );
            for field in ["dest_dir", "username", "password", "queue_id", "checksum"] {
                assert!(add[field].is_null(), "extension set {field}: {c}");
            }
            for h in ["referer", "cookie", "user_agent"] {
                if let Some(v) = add[h].as_str() {
                    assert!(!v.contains(['\r', '\n']), "{h} with a line break: {c}");
                }
            }
            for pair in add["headers"].as_array().into_iter().flatten() {
                let (k, v) = (pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
                assert!(
                    !k.contains(['\r', '\n', ':']) && !v.contains(['\r', '\n']),
                    "{c}"
                );
            }
        }
        if t == "add" {
            assert!(!add["media"].is_null(), "plain add from the browser: {c}");
        }
    }
}

#[test]
fn extension_messages() {
    Fuzzer::new(
        &[
            br#"{"id":1,"type":"ping"}"#,
            br#"{"id":2,"type":"add","downloads":[{"url":"https://h.test/a.zip","referer":"https://h.test/","cookie":"a=b","headers":[["X-A","1"],["Bad\r\nX","y"]],"file_name":"../../x.exe"}]}"#,
            br#"{"id":3,"type":"media_info","media":{"url":"https://h.test/m.m3u8","page_title":"T"}}"#,
            br#"{"id":4,"type":"add_media","media":{"url":"https://h.test/m.mpd"},"selection":{"variant":"v","audio":["a"],"subtitles":["s"],"container":"mkv"}}"#,
            br#"{"id":5,"type":"open_ui"}"#,
        ],
        &[
            "\"type\":\"", "add", "add_media", "shutdown", "set_settings", "remove", "\"url\":\"",
            "file:///C:/Windows/", "javascript:", "\\r\\n", "\"dest_dir\":\"C:\\\\\"", "\"start\":true",
            "\"password\":\"x\"", "[", "]", "{", "}", ",",
        ],
    )
    .run("nmhost", |b| {
        if let Ok(msg) = serde_json::from_slice::<Value>(b) {
            let mut core = Recorder(Vec::new());
            let reply = handle(&msg, &mut core);
            assert!(reply.get("ok").is_some());
            check_calls(&core.0);
        }
        // Framed: 4-byte native-endian length + JSON.
        let mut framed = (b.len() as u32).to_ne_bytes().to_vec();
        framed.extend_from_slice(b);
        let mut r: &[u8] = &framed;
        let _ = read_message(&mut r);
        let mut raw: &[u8] = b;
        while let Ok(Some(_)) = read_message(&mut raw) {}
    });
}

#[test]
fn caller_arguments() {
    Fuzzer::new(
        &[
            b"chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
            b"velocity@example.org",
        ],
        &["chrome-extension://", "/", "@", "--parent-window=1"],
    )
    .run_str("caller", |s| {
        let _ = parse_caller(&[s.to_owned()]);
        let _ = parse_caller(&[s.to_owned(), "--parent-window=0".into()]);
    });
}
