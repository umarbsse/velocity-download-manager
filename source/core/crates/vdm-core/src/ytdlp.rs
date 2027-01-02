//! yt-dlp: reads video pages (YouTube and many other sites) and reports the
//! addresses of their video and audio streams. Velocity downloads those
//! streams itself; yt-dlp only reads the page.
//!
//! yt-dlp runs without a window, with a time limit, with the page address
//! after `--` (so it can never be read as an option), and without the user's
//! yt-dlp configuration files. It contacts the network only when the user asks
//! for a page's videos or presses "Update yt-dlp".

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use vdm_engine::media::site::MAX_JSON_BYTES;

const PROBE_TIMEOUT: Duration = Duration::from_secs(120);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(300);
const EXE: &str = "yt-dlp.exe";

/// Velocity's own copy (written by "Update yt-dlp" when the install folder is read-only).
pub fn tools_dir() -> PathBuf {
    crate::paths::data_dir().join("tools")
}

/// yt-dlp.exe: the configured path, else Velocity's own copy in the data
/// folder, else next to vdmcore.exe, else on PATH.
pub fn find(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        let p = if p.is_dir() { p.join(EXE) } else { p };
        return p.is_file().then_some(p);
    }
    let mut dirs = vec![tools_dir()];
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(d);
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.into_iter().map(|d| d.join(EXE)).find(|p| p.is_file())
}

/// A JavaScript runtime yt-dlp can use for YouTube's player code (without
/// one, YouTube offers fewer qualities). Deno, Node.js or Bun on PATH or in
/// their usual install folders, else the Node.js installed with Velocity.
pub fn js_runtime() -> Option<(&'static str, PathBuf)> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        dirs.push(PathBuf::from(pf).join("nodejs"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(&home).join(".deno").join("bin"));
        dirs.push(PathBuf::from(&home).join(".bun").join("bin"));
    }
    if let Some(p) = std::env::current_exe().ok().and_then(|e| bundled_node(&e)) {
        dirs.push(p);
    }
    for (name, exe) in [
        ("deno", "deno.exe"),
        ("node", "node.exe"),
        ("bun", "bun.exe"),
    ] {
        if let Some(p) = dirs.iter().map(|d| d.join(exe)).find(|p| p.is_file()) {
            return Some((name, p));
        }
    }
    None
}

/// Folder of the Node.js shipped with Velocity (`nodejs` next to vdmcore.exe).
fn bundled_node(core_exe: &Path) -> Option<PathBuf> {
    let dir = core_exe.parent()?.join("nodejs");
    dir.join("node.exe").is_file().then_some(dir)
}

fn base_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Run to completion (or until the time limit); returns (exit code, stdout, stderr).
fn run(mut cmd: Command, timeout: Duration) -> Result<(i32, Vec<u8>, String), String> {
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("could not start yt-dlp: {e}"))?;
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    // Read both pipes on their own threads so a full pipe never blocks yt-dlp.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.take(MAX_JSON_BYTES as u64 + 1).read_to_end(&mut buf);
        }
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = e.take(256 * 1024).read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("yt-dlp did not finish in time".into());
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let stdout = reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    Ok((code, stdout, stderr))
}

/// yt-dlp's own error text ("ERROR: [youtube] …: Video unavailable"), shortened.
fn error_text(stderr: &str) -> String {
    let line = stderr
        .lines()
        .rev()
        .find(|l| l.starts_with("ERROR:"))
        .or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("yt-dlp failed")
        .trim_start_matches("ERROR:")
        .trim();
    line.chars().take(400).collect()
}

/// Options shared by every read of a page.
#[derive(Default)]
pub struct ProbeOptions {
    /// `--proxy` value (manual proxy only).
    pub proxy: Option<String>,
    /// Ask YouTube for one player only (about half the time, same qualities).
    pub quick: bool,
    /// Page that shows this one in a frame (some players allow only their own sites).
    pub referer: Option<String>,
    /// The browser's `Cookie` header for the page: only when the user allows it.
    pub cookie: Option<String>,
    /// Connect like a browser does (sites that turn programs away).
    pub impersonate: bool,
}

/// The site turned the program away: worth another try as a browser. Not when
/// it asks for a human or says that it was asked too often: that is respected.
pub fn refused(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| e.contains(w));
    has(&["403", "forbidden", "impersonat"]) && !has(&["captcha", "anti-bot", "not a bot", "429"])
}

/// Another try cannot help: yt-dlp does not know the site, or the site cannot
/// be reached at all.
pub fn hopeless(error: &str) -> bool {
    error.contains("Unsupported URL") || unreachable(error)
}

fn unreachable(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    [
        "connection timed out",
        "connect timeout",
        "getaddrinfo failed",
        "failed to resolve",
        "could not resolve",
        "connection refused",
        "did not finish in time",
    ]
    .iter()
    .any(|w| e.contains(w))
}

/// The site shows this video only to people who are signed in.
pub fn wants_sign_in(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    [
        "sign in",
        "log in",
        "login required",
        "logged-in",
        "logged in",
        "--cookies",
        "private video",
        "registered users",
        "members-only",
    ]
    .iter()
    .any(|w| e.contains(w))
}

/// yt-dlp's error in words for the user; its own text speaks of command-line
/// options. `cookies`: the browser's sign-in was sent along.
pub fn explain(error: &str, cookies: bool) -> String {
    let e = error.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| e.contains(w));
    if unreachable(error) {
        "The site does not answer. Check that it opens in the browser, and try again.".into()
    } else if has(&[
        "in your country",
        "geo restrict",
        "geo-restrict",
        "from your location",
    ]) {
        "The site does not offer this video in your country.".into()
    } else if has(&["429", "too many requests"]) {
        "The site was asked too often. Wait a few minutes and try again.".into()
    } else if wants_sign_in(error) && cookies {
        "The site wants you to sign in, and did not accept the browser's sign-in. Sign in to the site again in the browser, open the video and try again.".into()
    } else if wants_sign_in(error) {
        "The site wants you to sign in. Sign in to it in the browser, turn on \"Send the browser's cookies\" in Velocity (Options → Browser), and try again.".into()
    } else if error.contains("Unsupported URL")
        || has(&["no video formats found", "no video could be found"])
    {
        "No video was found on this page. Start the video first, then open this menu again.".into()
    } else {
        error.to_owned()
    }
}

/// A `Cookie` header as the cookie file yt-dlp reads, for the page's site and its subdomains.
fn cookie_file(page_url: &str, cookie: &str) -> Option<String> {
    let host = page_url.split_once("://")?.1;
    let host = host.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    let site = ["www.", "m."]
        .iter()
        .find_map(|p| host.strip_prefix(p))
        .filter(|h| h.contains('.'))
        .unwrap_or(&host);
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for (name, value) in cookie.split(';').filter_map(|c| c.split_once('=')) {
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() || format!("{name}{value}").contains(|c: char| c.is_control()) {
            continue;
        }
        out.push_str(&format!(".{site}\tTRUE\t/\tTRUE\t0\t{name}\t{value}\n"));
    }
    Some(out)
}

/// Deleted again when the page has been read.
struct TempFile(PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Written into the user's own data folder, never on the command line (which other programs can read).
fn write_cookies(text: &str) -> Result<TempFile, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = tools_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let file = TempFile(dir.join(format!("page-{}-{n}.txt", std::process::id())));
    std::fs::write(&file.0, text).map_err(|e| e.to_string())?;
    Ok(file)
}

/// The YouTube player with all qualities that needs no JavaScript.
/// Its stream lists repeat the same qualities and take a second longer.
const QUICK_YOUTUBE: &str = "youtube:player_client=visionos;skip=hls,dash";

/// Pages for which [`ProbeOptions::quick`] makes a difference.
pub fn is_youtube(page_url: &str) -> bool {
    let rest = page_url.split_once("://").map_or("", |(_, r)| r);
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
    let host = host.to_ascii_lowercase();
    ["youtube.com", "youtu.be", "youtube-nocookie.com"]
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
}

/// Addresses of a site's translated pages, which yt-dlp knows only without the language.
pub fn known_address(page_url: &str) -> std::borrow::Cow<'_, str> {
    let parts = page_url
        .split_once("://")
        .and_then(|(scheme, rest)| Some((scheme, rest.split_once('/')?)));
    if let Some((scheme, (host, path))) = parts {
        if host == "bilibili.com" || host.ends_with(".bilibili.com") {
            if let Some((_, video)) = path
                .split_once("/video/")
                .filter(|(lang, _)| lang.len() == 2)
            {
                return format!("{scheme}://{host}/video/{video}").into();
            }
        }
    }
    page_url.into()
}

/// Describe one video page (`yt-dlp -J`). Returns the JSON text.
pub fn probe(exe: &Path, page_url: &str, opt: &ProbeOptions) -> Result<String, String> {
    let lower = page_url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("only http and https pages can be read".into());
    }
    let mut cmd = base_command(exe);
    cmd.args([
        "--dump-single-json",
        "--no-playlist",
        // A page with several videos: only the first is offered.
        "--playlist-items",
        "1",
        "--ignore-config",
        "--no-warnings",
        "--no-progress",
        "--no-color",
        "--socket-timeout",
        "15",
    ]);
    cmd.arg("--cache-dir").arg(tools_dir().join("yt-dlp-cache"));
    if let Some((name, path)) = js_runtime() {
        cmd.arg("--js-runtimes")
            .arg(format!("{name}:{}", path.display()));
    }
    if opt.quick {
        cmd.arg("--extractor-args").arg(QUICK_YOUTUBE);
    }
    if let Some(p) = &opt.proxy {
        cmd.arg("--proxy").arg(p);
    }
    if opt.impersonate {
        cmd.args(["--impersonate", "chrome"]);
    }
    if let Some(r) = opt.referer.as_deref().filter(|r| r.starts_with("http")) {
        cmd.arg("--add-headers").arg(format!("Referer:{r}"));
    }
    let cookies = match opt.cookie.as_deref().and_then(|c| cookie_file(page_url, c)) {
        Some(text) => Some(write_cookies(&text)?),
        None => None,
    };
    if let Some(f) = &cookies {
        cmd.arg("--cookies").arg(&f.0);
    }
    cmd.arg("--").arg(page_url);
    let (code, out, err) = run(cmd, PROBE_TIMEOUT)?;
    if code != 0 || out.is_empty() {
        return Err(error_text(&err));
    }
    if out.len() > MAX_JSON_BYTES {
        return Err("yt-dlp answer is too large".into());
    }
    String::from_utf8(out).map_err(|_| "yt-dlp answer is not text".into())
}

pub fn version(exe: &Path) -> Option<String> {
    let mut cmd = base_command(exe);
    cmd.arg("--version");
    match run(cmd, Duration::from_secs(30)) {
        Ok((0, out, _)) => {
            let v = String::from_utf8_lossy(&out).trim().to_owned();
            (!v.is_empty() && v.len() < 100).then_some(v)
        }
        _ => None,
    }
}

/// Update yt-dlp with its own updater. A copy in a read-only folder (an
/// all-users install) is first copied to Velocity's data folder, which is
/// found before it from then on. Returns the updated program.
pub fn update(exe: &Path) -> Result<PathBuf, String> {
    let writable = exe
        .parent()
        .map(|d| {
            let probe = d.join(".vdm-write-test");
            let ok = std::fs::write(&probe, b"").is_ok();
            let _ = std::fs::remove_file(&probe);
            ok
        })
        .unwrap_or(false);
    let target = if writable {
        exe.to_path_buf()
    } else {
        let dir = tools_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let t = dir.join(EXE);
        std::fs::copy(exe, &t).map_err(|e| format!("could not copy yt-dlp: {e}"))?;
        t
    };
    let mut cmd = base_command(&target);
    cmd.args(["--update", "--ignore-config", "--no-color"]);
    let (code, out, err) = run(cmd, UPDATE_TIMEOUT)?;
    if code != 0 {
        let msg = if err.trim().is_empty() {
            String::from_utf8_lossy(&out).into_owned()
        } else {
            err
        };
        return Err(error_text(&msg));
    }
    Ok(target)
}

pub fn status(configured: &str) -> vdm_proto::YtdlpStatus {
    let path = find(configured);
    vdm_proto::YtdlpStatus {
        version: path.as_deref().and_then(version),
        path: path.map(|p| p.display().to_string()),
        js_runtime: js_runtime().map(|(n, _)| n.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundled_node() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("vdmcore.exe");
        assert_eq!(bundled_node(&exe), None);
        std::fs::create_dir(d.path().join("nodejs")).unwrap();
        std::fs::write(d.path().join("nodejs").join("node.exe"), b"x").unwrap();
        assert_eq!(bundled_node(&exe), Some(d.path().join("nodejs")));
    }

    #[test]
    fn error_lines() {
        assert_eq!(
            error_text("WARNING: x\nERROR: [youtube] abc: Video unavailable\n"),
            "[youtube] abc: Video unavailable"
        );
        assert_eq!(error_text("something odd\n\n"), "something odd");
        assert_eq!(error_text(""), "yt-dlp failed");
    }

    #[test]
    fn only_web_pages_are_read() {
        let exe = Path::new(r"C:\nonexistent\yt-dlp.exe");
        let o = ProbeOptions::default();
        assert!(probe(exe, "file:///C:/x", &o).unwrap_err().contains("http"));
        assert!(probe(exe, "--exec=calc", &o).unwrap_err().contains("http"));
        assert!(probe(exe, "https://v.test/watch", &o)
            .unwrap_err()
            .contains("could not start"));
    }

    #[test]
    fn cookies_for_the_page_only() {
        let f = cookie_file("https://www.v.test/watch?v=1", "a=1; b=x=y; bad; =z").unwrap();
        assert_eq!(
            f,
            "# Netscape HTTP Cookie File\n.v.test\tTRUE\t/\tTRUE\t0\ta\t1\n.v.test\tTRUE\t/\tTRUE\t0\tb\tx=y\n"
        );
        // Nothing can add a line of its own.
        let f = cookie_file("https://v.test/", "a=1\tq\n.evil.test; c=2").unwrap();
        assert_eq!(f.lines().count(), 2, "{f}");
        assert_eq!(cookie_file("https://localhost/", "a=1"), None);
        assert_eq!(cookie_file("nonsense", "a=1"), None);
    }

    #[test]
    fn which_errors_are_worth_another_try() {
        assert!(refused("[x] 1: HTTP Error 403: Forbidden"));
        assert!(!refused(
            "Got HTTP Error 403 caused by Cloudflare anti-bot challenge"
        ));
        assert!(!refused("HTTP Error 429: Too Many Requests"));
        assert!(!refused("[youtube] abc: Video unavailable"));
        assert!(hopeless("Unsupported URL: https://a.test/"));
        assert!(hopeless(
            "[facebook] 1: Connection to www.v.test timed out. (connect timeout=15.0)"
        ));
        assert!(!hopeless("[x] 1: HTTP Error 403: Forbidden"));
    }

    #[test]
    fn errors_are_explained() {
        let bot = "[youtube] abc: Sign in to confirm you're not a bot. Use --cookies-from-browser";
        assert!(wants_sign_in(bot) && !refused(bot));
        assert!(explain(bot, false).contains("Options"));
        assert!(explain(bot, true).contains("did not accept"));
        assert!(!wants_sign_in("[youtube] abc: Video unavailable"));
        for (e, says) in [
            (
                "[x] 1: Connection timed out after 20003 milliseconds",
                "does not answer",
            ),
            (
                "The uploader has not made this video available in your country",
                "country",
            ),
            ("HTTP Error 429: Too Many Requests", "too often"),
            ("Unsupported URL: https://a.test/", "No video was found"),
            ("[youtube] abc: Video unavailable", "Video unavailable"),
        ] {
            assert!(explain(e, false).contains(says), "{e}");
        }
    }

    #[test]
    fn translated_pages() {
        let known = |u: &str| known_address(&format!("https://{u}")).into_owned();
        assert_eq!(
            known("www.bilibili.com/en/video/BV1/?p=2"),
            format!("https://{}", "www.bilibili.com/video/BV1/?p=2")
        );
        for same in [
            "www.bilibili.com/video/BV1/",
            "v.test/en/video/1",
            "notbilibili.com/en/video/1",
        ] {
            assert_eq!(known(same), format!("https://{same}"));
        }
    }

    #[test]
    fn youtube_addresses() {
        for u in [
            "www.youtube.com/watch?v=1",
            "youtu.be/1",
            "M.YouTube.com:80/x",
            "www.youtube-nocookie.com/embed/1",
        ] {
            assert!(is_youtube(&format!("https://{u}")), "{u}");
        }
        for u in ["notyoutube.com/", "a.test/youtube.com"] {
            assert!(!is_youtube(&format!("https://{u}")), "{u}");
        }
        assert!(!is_youtube("youtube.com"));
    }

    #[test]
    fn configured_path_must_exist() {
        assert_eq!(find(r"C:\nonexistent\yt-dlp.exe"), None);
    }
}
