//! Minimal privacy-conscious file log: URLs are logged without query strings,
//! fragments or credentials. One 1 MB file plus one rotated file.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

static LOG: Mutex<Option<PathBuf>> = Mutex::new(None);
const MAX_LOG: u64 = 1024 * 1024;

pub fn init(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut g) = LOG.lock() {
        *g = Some(dir.join("core.log"));
    }
}

/// Strip userinfo, query and fragment from a URL for logging.
pub fn redact(url: &str) -> String {
    let no_frag = url.split('#').next().unwrap_or("");
    let no_query = no_frag.split('?').next().unwrap_or("");
    match no_query.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = match rest.find('/') {
                Some(i) => rest.split_at(i),
                None => (rest, ""),
            };
            let host = authority.rsplit('@').next().unwrap_or(authority);
            format!("{scheme}://{host}{path}")
        }
        None => no_query.to_owned(),
    }
}

pub fn write(msg: &str) {
    let Ok(g) = LOG.lock() else { return };
    let Some(path) = g.as_ref() else { return };
    if std::fs::metadata(path)
        .map(|m| m.len() > MAX_LOG)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(path, path.with_extension("old.log"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{} {msg}", vdm_engine::now_unix());
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::write(&format!($($t)*)) };
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn redaction() {
        assert_eq!(
            redact("https://user:pw@example.com/a/b.zip?token=SECRET#x"),
            "https://example.com/a/b.zip"
        );
        assert_eq!(redact("http://example.com?x=1"), "http://example.com");
        assert_eq!(redact("ftp://h/p"), "ftp://h/p");
        assert_eq!(redact("not a url?q"), "not a url");
    }
}
