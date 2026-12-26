//! Native messaging host: the bridge between the browser extension and vdmcore.
//!
//! Browser side: Chrome/Firefox native messaging (4-byte native-endian length +
//! UTF-8 JSON on stdin/stdout). The browser only starts this host for extension
//! IDs listed in the registered manifest; the host checks the caller again.
//!
//! Core side: the same authenticated named pipe the UI uses.

pub mod core_client;
pub mod register;

use std::io::{self, Read, Write};

use serde::Deserialize;
use serde_json::{json, Value};
use vdm_proto::AddRequest;

pub const HOST_NAME: &str = "com.velocity_dm.nmhost";
/// Chromium ID of the development build (derived from the `key` in the extension manifest).
pub const DEV_CHROMIUM_ID: &str = "ffoaehjafnlkjecfaigcfajdmkmhhbgf";
pub const FIREFOX_ID: &str = "velocity-dm@velocity-dm.invalid";

/// Largest message accepted from the browser.
pub const MAX_IN: usize = 4 * 1024 * 1024;
/// Chrome rejects host messages above 1 MB.
pub const MAX_OUT: usize = 1024 * 1024;
/// Most downloads accepted in one `add` message.
pub const MAX_BATCH: usize = 5000;

pub fn read_message<R: Read>(r: &mut R) -> io::Result<Option<Value>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_ne_bytes(len) as usize;
    if n > MAX_IN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("message of {n} bytes is too large"),
        ));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_message<W: Write>(w: &mut W, v: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(v).map_err(io::Error::other)?;
    if bytes.len() > MAX_OUT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "reply exceeds 1 MB",
        ));
    }
    w.write_all(&(bytes.len() as u32).to_ne_bytes())?;
    w.write_all(&bytes)?;
    w.flush()
}

/// Who started us, from the command line the browser passes.
#[derive(Debug, PartialEq, Eq)]
pub enum Caller {
    /// `chrome-extension://<id>/` (Chrome, Edge, Brave, Opera, Vivaldi, Chromium).
    Chromium(String),
    /// Firefox passes the manifest path and the extension ID.
    Firefox(String),
}

pub fn parse_caller(args: &[String]) -> Option<Caller> {
    let first = args.get(1)?;
    if let Some(rest) = first.strip_prefix("chrome-extension://") {
        let id = rest.trim_end_matches('/');
        let valid = id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b));
        return valid.then(|| Caller::Chromium(id.to_owned()));
    }
    // Firefox: <manifest path> <extension id>
    let id = args.get(2)?;
    (!id.is_empty() && !id.starts_with('-')).then(|| Caller::Firefox(id.clone()))
}

/// Allowed Chromium IDs: the built-in development ID plus any listed in the
/// registered manifest (store IDs added at registration).
pub fn caller_allowed(caller: &Caller, extra_chromium_ids: &[String]) -> bool {
    match caller {
        Caller::Chromium(id) => id == DEV_CHROMIUM_ID || extra_chromium_ids.iter().any(|x| x == id),
        Caller::Firefox(id) => id == FIREFOX_ID,
    }
}

#[derive(Debug, Deserialize)]
struct BrowserDownload {
    url: String,
    #[serde(default)]
    referer: Option<String>,
    #[serde(default)]
    cookie: Option<String>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    user_agent: Option<String>,
    #[serde(default)]
    page_title: Option<String>,
    #[serde(default)]
    headers: Vec<(String, String)>,
    /// Proxy the browser uses (its VPN extension); vdmcore checks it.
    #[serde(default)]
    proxy: Option<String>,
    /// Qualities read from the open video page (checked again by vdmcore).
    #[serde(default)]
    page_media: Option<String>,
}

impl BrowserDownload {
    fn to_add(&self) -> AddRequest {
        AddRequest {
            url: self.url.clone(),
            file_name: self.file_name.clone().filter(|n| !n.trim().is_empty()),
            start: true,
            referer: header_safe(&self.referer),
            cookie: header_safe(&self.cookie),
            user_agent: header_safe(&self.user_agent),
            page_title: self.page_title.clone(),
            proxy: header_safe(&self.proxy),
            page_media: self.page_media.clone(),
            headers: self
                .headers
                .iter()
                .filter(|(k, v)| !k.contains(['\r', '\n', ':']) && !v.contains(['\r', '\n']))
                .take(32)
                .cloned()
                .collect(),
            ..Default::default()
        }
    }
}

fn media_url_ok(u: &str) -> bool {
    url::Url::parse(u)
        .map(|p| matches!(p.scheme(), "http" | "https") && p.host_str().is_some())
        .unwrap_or(false)
}

fn header_safe(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains(['\r', '\n']))
        .map(str::to_owned)
}

fn url_ok(u: &str) -> bool {
    url::Url::parse(u)
        .map(|p| {
            matches!(
                p.scheme(),
                "http" | "https" | "ftp" | "mms" | "mmsh" | "mmst"
            ) && p.host_str().is_some()
        })
        .unwrap_or(false)
}

/// Something that can answer core requests (the real pipe, or a fake in tests).
pub trait CoreApi {
    fn call(&mut self, body: Value) -> Result<Value, String>;
    fn version(&self) -> Option<String>;
}

/// Handle one message from the extension and build the reply.
pub fn handle(msg: &Value, core: &mut dyn CoreApi) -> Value {
    let id = msg.get("id").cloned().unwrap_or(Value::Null);
    let reply = |r: Result<Value, String>| match r {
        Ok(v) => json!({ "id": id, "ok": true, "result": v }),
        Err(e) => json!({ "id": id, "ok": false, "error": e }),
    };
    match msg.get("type").and_then(Value::as_str) {
        Some("ping") => reply(core.call(json!({"type": "get_browser_config"})).map(|cfg| {
            json!({
                "host_version": env!("CARGO_PKG_VERSION"),
                "core_version": core.version(),
                "config": cfg,
            })
        })),
        Some("get_config") => reply(core.call(json!({"type": "get_browser_config"}))),
        Some("open_ui") => reply(core.call(json!({"type": "show_ui"}))),
        Some("add") => {
            let list: Vec<BrowserDownload> =
                match msg.get("downloads").cloned().map(serde_json::from_value) {
                    Some(Ok(l)) => l,
                    _ => return reply(Err("`downloads` must be a list of {url, …}".into())),
                };
            if list.is_empty() || list.len() > MAX_BATCH {
                return reply(Err(format!(
                    "between 1 and {MAX_BATCH} downloads per message"
                )));
            }
            let mut results = Vec::with_capacity(list.len());
            for d in list {
                if !url_ok(&d.url) {
                    results
                        .push(json!({"url": d.url, "ok": false, "error": "unsupported address"}));
                    continue;
                }
                let add = d.to_add();
                let body = json!({"type": "browser_add", "add": add});
                results.push(match core.call(body) {
                    Ok(v) => json!({"url": d.url, "ok": true, "started": v["started"], "awaiting_confirmation": v["awaiting_confirmation"]}),
                    Err(e) => json!({"url": d.url, "ok": false, "error": e}),
                });
            }
            reply(Ok(Value::Array(results)))
        }
        // A stream the page plays: list its qualities and tracks.
        Some("media_info") => {
            let d: BrowserDownload = match msg.get("media").cloned().map(serde_json::from_value) {
                Some(Ok(d)) => d,
                _ => return reply(Err("`media` must be {url, …}".into())),
            };
            if !media_url_ok(&d.url) {
                return reply(Err("unsupported address".into()));
            }
            let mut add = d.to_add();
            // A video page (not a manifest): vdmcore reads it with yt-dlp.
            if msg.get("site").and_then(Value::as_bool) == Some(true) {
                add.media = Some(vdm_proto::MediaSelection {
                    source: "site".into(),
                    ..Default::default()
                });
            }
            reply(core.call(json!({"type": "media_probe", "add": add})))
        }
        // The user picked a quality in the page's download panel.
        Some("add_media") => {
            let d: BrowserDownload = match msg.get("media").cloned().map(serde_json::from_value) {
                Some(Ok(d)) => d,
                _ => return reply(Err("`media` must be {url, …}".into())),
            };
            let sel: vdm_proto::MediaSelection =
                match serde_json::from_value(msg.get("selection").cloned().unwrap_or(json!({}))) {
                    Ok(s) => s,
                    Err(_) => return reply(Err("invalid `selection`".into())),
                };
            if !media_url_ok(&d.url) {
                return reply(Err("unsupported address".into()));
            }
            let mut add = d.to_add();
            add.media = Some(sel);
            add.allow_duplicate = true;
            // "Download all" starts at once: a window for each quality would bury the screen.
            if msg.get("direct").and_then(Value::as_bool) == Some(true) {
                let mut body = serde_json::to_value(&add).unwrap_or_else(|_| json!({}));
                body["type"] = json!("add");
                return reply(core.call(body));
            }
            // Like every other download: vdmcore shows the download window first.
            reply(
                core.call(json!({"type": "browser_add", "add": add}))
                    .map(|v| match v["started"].as_bool() {
                        Some(true) => v["download"].clone(),
                        _ => json!({"started": false, "awaiting_confirmation": true}),
                    }),
            )
        }
        Some(other) => reply(Err(format!("unknown message type `{other}`"))),
        None => reply(Err("missing `type`".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_round_trip_and_limits() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"id": 1, "type": "ping"})).unwrap();
        assert_eq!(&buf[..4], &(buf.len() as u32 - 4).to_ne_bytes());
        let v = read_message(&mut &buf[..]).unwrap().unwrap();
        assert_eq!(v["type"], "ping");
        assert!(read_message(&mut &[][..]).unwrap().is_none());
        let huge = ((MAX_IN + 1) as u32).to_ne_bytes();
        assert!(read_message(&mut &huge[..]).is_err());
        let big = json!({"x": "a".repeat(MAX_OUT)});
        assert!(write_message(&mut Vec::new(), &big).is_err());
    }

    #[test]
    fn caller_parsing() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let id = DEV_CHROMIUM_ID;
        assert_eq!(
            parse_caller(&a(&[
                "h",
                &format!("chrome-extension://{id}/"),
                "--parent-window=0"
            ])),
            Some(Caller::Chromium(id.into()))
        );
        assert_eq!(parse_caller(&a(&["h", "chrome-extension://short/"])), None);
        assert_eq!(
            parse_caller(&a(&[
                "h",
                "chrome-extension://ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP/"
            ])),
            None
        );
        assert_eq!(
            parse_caller(&a(&["h", "C:\\m.json", FIREFOX_ID])),
            Some(Caller::Firefox(FIREFOX_ID.into()))
        );
        assert_eq!(parse_caller(&a(&["h"])), None);
        assert!(caller_allowed(&Caller::Chromium(id.into()), &[]));
        assert!(!caller_allowed(&Caller::Chromium("a".repeat(32)), &[]));
        assert!(caller_allowed(
            &Caller::Chromium("a".repeat(32)),
            &["a".repeat(32)]
        ));
        assert!(!caller_allowed(&Caller::Firefox("evil@x".into()), &[]));
    }

    struct Fake(Vec<Value>);
    impl CoreApi for Fake {
        fn call(&mut self, body: Value) -> Result<Value, String> {
            self.0.push(body.clone());
            match body["type"].as_str() {
                Some("get_browser_config") => Ok(json!({"enabled": true})),
                Some("browser_add") if body["add"]["url"].as_str().unwrap().contains("dup") => {
                    Err("duplicate:1".into())
                }
                Some("browser_add") => Ok(json!({"started": false, "awaiting_confirmation": true})),
                _ => Ok(Value::Null),
            }
        }
        fn version(&self) -> Option<String> {
            Some("9.9".into())
        }
    }

    #[test]
    fn media_messages() {
        let mut core = Fake(Vec::new());
        let r = handle(
            &json!({"id": 1, "type": "media_info", "media": {"url": "https://v.test/a.m3u8", "referer": "https://v.test/\r\nX: y", "cookie": "c=1"}}),
            &mut core,
        );
        assert_eq!(r["ok"], true, "{r}");
        let sent = &core.0[0];
        assert_eq!(sent["type"], "media_probe");
        assert_eq!(sent["add"]["url"], "https://v.test/a.m3u8");
        assert_eq!(
            sent["add"]["referer"],
            Value::Null,
            "header injection dropped"
        );
        assert_eq!(sent["add"]["cookie"], "c=1");

        let r = handle(
            &json!({"id": 2, "type": "add_media", "media": {"url": "https://v.test/a.mpd", "page_title": "Talk"}, "selection": {"video": "hi", "container": "mkv"}}),
            &mut core,
        );
        assert_eq!(r["ok"], true, "{r}");
        let sent = &core.0[1];
        assert_eq!(r["result"]["awaiting_confirmation"], true);
        assert_eq!(sent["type"], "browser_add");
        assert_eq!(sent["add"]["start"], true);
        assert_eq!(sent["add"]["media"]["video"], "hi");
        assert_eq!(sent["add"]["media"]["container"], "mkv");
        assert_eq!(sent["add"]["page_title"], "Talk");

        // A video page: probed through yt-dlp, and downloaded as a site video.
        let r = handle(
            &json!({"id": 6, "type": "media_info", "site": true, "media": {"url": "https://www.youtube.test/watch?v=x", "page_media": "{}"}}),
            &mut core,
        );
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(core.0[2]["add"]["media"]["source"], "site");
        assert_eq!(core.0[2]["add"]["page_media"], "{}");
        let r = handle(
            &json!({"id": 7, "type": "add_media", "direct": true, "media": {"url": "https://www.youtube.test/watch?v=x"}, "selection": {"video": "137", "source": "site"}}),
            &mut core,
        );
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(core.0[3]["media"]["source"], "site");
        let r = handle(
            &json!({"id": 8, "type": "media_info", "site": true, "media": {"url": "file:///C:/x"}}),
            &mut core,
        );
        assert_eq!(r["ok"], false);

        for bad in [
            json!({"id": 3, "type": "media_info", "media": {"url": "ftp://x/a.m3u8"}}),
            json!({"id": 4, "type": "add_media", "media": {"url": "https://x/a"}, "selection": {"subtitles": 5}}),
            json!({"id": 5, "type": "media_info"}),
        ] {
            assert_eq!(handle(&bad, &mut core)["ok"], false, "{bad}");
        }
        assert_eq!(core.0.len(), 4);
    }

    #[test]
    fn handles_messages_and_sanitizes_input() {
        let mut core = Fake(Vec::new());
        let r = handle(&json!({"id": 3, "type": "ping"}), &mut core);
        assert_eq!(r["ok"], true);
        assert_eq!(r["result"]["core_version"], "9.9");
        assert_eq!(r["id"], 3);

        let r = handle(
            &json!({"id": 4, "type": "add", "downloads": [
                {"url": "https://a.test/x.zip", "cookie": "a=1\r\nX-Evil: 1", "referer": " https://p.test/ ", "headers": [["X-Ok", "1"], ["Bad\nName", "2"]]},
                {"url": "file:///c:/x"},
                {"url": "https://a.test/dup.zip"}
            ]}),
            &mut core,
        );
        let res = r["result"].as_array().unwrap();
        assert_eq!(res[0]["ok"], true);
        assert_eq!(res[0]["awaiting_confirmation"], true);
        assert_eq!(res[1]["ok"], false);
        assert_eq!(res[2]["error"], "duplicate:1");
        let sent = core.0.iter().find(|b| b["type"] == "browser_add").unwrap();
        assert!(
            sent["add"]["cookie"].is_null(),
            "cookie with CR/LF must be dropped"
        );
        assert_eq!(sent["add"]["referer"], "https://p.test/");
        assert_eq!(sent["add"]["headers"], json!([["X-Ok", "1"]]));
        assert_eq!(sent["add"]["start"], true);

        assert_eq!(
            handle(&json!({"id": 5, "type": "add", "downloads": []}), &mut core)["ok"],
            false
        );
        assert_eq!(
            handle(&json!({"id": 6, "type": "nope"}), &mut core)["ok"],
            false
        );
        assert_eq!(handle(&json!({"id": 7}), &mut core)["ok"], false);
    }
}
