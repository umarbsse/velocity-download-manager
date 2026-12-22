//! Mark of the Web: tag downloaded files with the Internet zone so Windows
//! (SmartScreen, Office Protected View, script hosts) treats them as untrusted.

use std::io;
use std::path::Path;

/// Remove credentials, and anything that is not http/https/ftp.
fn clean_url(u: &str) -> Option<String> {
    let lower = u.to_ascii_lowercase();
    if !(lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ftp://"))
    {
        return None;
    }
    let (scheme, rest) = u.split_once("://")?;
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let s = format!("{scheme}://{host}{path}");
    (!s.contains(['\r', '\n'])).then_some(s)
}

/// Write the `Zone.Identifier` alternate data stream (ZoneId=3, Internet).
/// Fails silently on file systems without ADS support (FAT32/exFAT): returns Ok(false).
pub fn mark(file: &Path, host_url: &str, referrer: Option<&str>) -> io::Result<bool> {
    let mut content = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(r) = referrer.and_then(clean_url) {
        content.push_str(&format!("ReferrerUrl={r}\r\n"));
    }
    if let Some(h) = clean_url(host_url) {
        content.push_str(&format!("HostUrl={h}\r\n"));
    }
    let mut ads = file.as_os_str().to_owned();
    ads.push(":Zone.Identifier");
    match std::fs::write(&ads, content) {
        Ok(()) => Ok(true),
        // ERROR_INVALID_NAME (123) / ERROR_NOT_SUPPORTED (50): no ADS on this volume.
        Err(e) if matches!(e.raw_os_error(), Some(123 | 50)) => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_cleaning() {
        assert_eq!(
            clean_url("https://u:p@h.test/a?b=1").as_deref(),
            Some("https://h.test/a?b=1")
        );
        assert_eq!(clean_url("HTTP://h.test").as_deref(), Some("HTTP://h.test"));
        assert_eq!(clean_url("file:///c:/x"), None);
        assert_eq!(clean_url("javascript:alert(1)"), None);
        assert_eq!(clean_url("https://h.test/\r\nZoneId=0"), None);
    }

    #[test]
    fn writes_zone_identifier_stream() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("setup.exe");
        std::fs::write(&f, b"MZ").unwrap();
        assert!(mark(
            &f,
            "https://user:pw@dl.test/setup.exe",
            Some("https://site.test/page")
        )
        .unwrap());
        let mut ads = f.as_os_str().to_owned();
        ads.push(":Zone.Identifier");
        let s = std::fs::read_to_string(ads).unwrap();
        assert_eq!(
            s,
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://site.test/page\r\nHostUrl=https://dl.test/setup.exe\r\n"
        );
        assert_eq!(std::fs::read(&f).unwrap(), b"MZ", "main stream untouched");
    }
}
