//! Windows Media streams (`mms://`): received by FFmpeg, which still speaks the
//! old MMS protocols, and stored as they are (no conversion). Such a stream
//! has no address ranges: it is one connection and starts over after a pause.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::download::Shared;
use crate::error::DownloadError;
use crate::types::{now_unix, DownloadState, Status};

const SCHEMES: [&str; 3] = ["mms", "mmsh", "mmst"];

/// Is this a Windows Media stream address with a host?
pub fn is_mms(url: &str) -> bool {
    url::Url::parse(url.trim())
        .is_ok_and(|u| SCHEMES.contains(&u.scheme()) && u.host_str().is_some_and(|h| !h.is_empty()))
}

/// Addresses to try, in order: over HTTP first (what most servers offer), then MMS over TCP.
fn attempts(url: &str) -> Vec<String> {
    match url.trim().split_once("://") {
        Some((s, rest)) if s.eq_ignore_ascii_case("mms") => {
            vec![format!("mmsh://{rest}"), format!("mmst://{rest}")]
        }
        _ => vec![url.trim().to_owned()],
    }
}

/// `clip.wmv` for `mms://host/dir/clip.wmv`; other endings get `.asf`.
pub fn file_name(url: &str) -> String {
    let name = crate::headers::url_filename(url).unwrap_or_else(|| "stream".into());
    let name = crate::sanitize::sanitize_filename(&name);
    let ext = Path::new(&name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    if matches!(ext.as_deref(), Some("wmv" | "wma" | "asf")) {
        name
    } else {
        format!("{name}.asf")
    }
}

/// Only the MMS protocols and the ASF format: a server cannot make FFmpeg open
/// anything else.
fn args(url: &str, out: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
        "-protocol_whitelist",
        "mmsh,mmst,http,tcp",
        "-f",
        "asf",
        "-i",
        url,
        "-map",
        "0",
        "-c",
        "copy",
        "-f",
        "asf",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    a.push(out.as_os_str().to_owned());
    a
}

pub(crate) fn run(sh: Arc<Shared>) -> DownloadState {
    {
        let mut g = sh.lock();
        g.state.status = Status::Downloading;
        g.state.error = None;
        g.state.completed_at = None;
        g.state.resumable = false;
        g.state.total_size = None;
    }
    let result = run_inner(&sh);
    let mut g = sh.lock();
    match result {
        Ok(true) => {}
        Ok(false) => g.state.status = Status::Paused,
        Err(e) => {
            g.state.status = Status::Failed;
            g.state.error = Some(e);
        }
    }
    let st = g.state.clone();
    drop(g);
    let _ = sh.persist.save(&st);
    st
}

fn run_inner(sh: &Arc<Shared>) -> Result<bool, DownloadError> {
    let ffmpeg = sh
        .cfg
        .ffmpeg
        .clone()
        .filter(|p| p.exists())
        .ok_or(DownloadError::FfmpegMissing)?;
    let (url, name, dest, temp_dir, id) = {
        let mut g = sh.lock();
        let st = &mut g.state;
        if !st.user_file_name || st.file_name.is_none() {
            st.file_name = Some(file_name(&st.request.url));
        }
        (
            st.request.url.clone(),
            st.file_name.clone().unwrap_or_default(),
            st.dest_dir.clone(),
            st.temp_dir.clone().unwrap_or_else(|| st.dest_dir.clone()),
            st.id,
        )
    };
    std::fs::create_dir_all(&temp_dir).map_err(|e| DownloadError::from_io(&e))?;
    let part: PathBuf = temp_dir.join(format!("{name}.{id}.vdmpart"));
    {
        let mut g = sh.lock();
        g.state.temp_path = Some(part.clone());
        let st = g.state.clone();
        drop(g);
        sh.persist.save(&st).map_err(DownloadError::Persist)?;
    }
    let mut last = Err(DownloadError::Protocol("no address".into()));
    for u in attempts(&url) {
        last = receive(sh, &ffmpeg, &u, &part);
        if !matches!(last, Err(DownloadError::Protocol(_))) {
            break;
        }
    }
    if !last? {
        return Ok(false);
    }
    let size = std::fs::metadata(&part)
        .map_err(|e| DownloadError::from_io(&e))?
        .len();
    std::fs::create_dir_all(&dest).map_err(|e| DownloadError::from_io(&e))?;
    let final_path = crate::fsutil::finalize_into(&part, &dest, &name)
        .map_err(|e| DownloadError::from_io(&e))?;
    let mut g = sh.lock();
    g.set_received(size);
    g.state.final_path = Some(final_path);
    g.state.temp_path = None;
    g.state.total_size = Some(size);
    g.state.status = Status::Completed;
    g.state.completed_at = Some(now_unix());
    Ok(true)
}

/// Receive the stream into `part`. `Ok(false)` = stopped by the user.
fn receive(sh: &Shared, ffmpeg: &Path, url: &str, part: &Path) -> Result<bool, DownloadError> {
    let mut child = Command::new(ffmpeg)
        .args(args(url, part))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| DownloadError::Io(format!("cannot start FFmpeg: {e}")))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(e) = stderr {
            use std::io::Read;
            // Enough for the reason; the rest is read and dropped below.
            let mut e = e;
            let _ = e.by_ref().take(64 * 1024).read_to_end(&mut s);
            let _ = std::io::copy(&mut e, &mut std::io::sink());
        }
        String::from_utf8_lossy(&s).into_owned()
    });
    sh.alive.store(1, Ordering::SeqCst);
    let (mut size, mut grown) = (0u64, Instant::now());
    let end = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status.success()),
            Ok(None) => {}
            Err(e) => break Err(DownloadError::from_io(&e)),
        }
        // Opened anew: the folder's own size entry lags behind while FFmpeg writes.
        let now = std::fs::File::open(part)
            .and_then(|f| f.metadata())
            .map(|m| m.len())
            .unwrap_or(0);
        if now > size {
            (size, grown) = (now, Instant::now());
            sh.lock().set_received(size);
        }
        if sh.stopping() || grown.elapsed() > sh.cfg.stall_timeout.max(sh.cfg.connect_timeout) {
            let _ = child.kill();
            let _ = child.wait();
            break if sh.stopping() {
                Ok(false)
            } else {
                Err(DownloadError::Protocol("the server stopped sending".into()))
            };
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    sh.alive.store(0, Ordering::SeqCst);
    let text = reader.join().unwrap_or_default();
    if sh.stopping() {
        return Ok(false);
    }
    let received = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if end? && received > 0 {
        return Ok(true);
    }
    let why: Vec<&str> = text.lines().rev().take(2).collect();
    Err(DownloadError::Protocol(format!(
        "the stream could not be received: {}",
        why.into_iter().rev().collect::<Vec<_>>().join(" ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_names() {
        assert!(is_mms("mms://media.example.test/a.wmv"));
        assert!(is_mms("MMSH://media.example.test/a"));
        assert!(!is_mms("mms:///a.wmv"));
        assert!(!is_mms("http://media.example.test/a.wmv"));
        assert_eq!(
            attempts("MMS://h.test/a.wmv"),
            ["mmsh://h.test/a.wmv", "mmst://h.test/a.wmv"]
        );
        assert_eq!(attempts("mmst://h.test/a"), ["mmst://h.test/a"]);
        assert_eq!(file_name("mms://h.test/x/My%20clip.wmv"), "My clip.wmv");
        assert_eq!(file_name("mms://h.test/live"), "live.asf");
        assert_eq!(file_name("mms://h.test/"), "stream.asf");
    }
}
