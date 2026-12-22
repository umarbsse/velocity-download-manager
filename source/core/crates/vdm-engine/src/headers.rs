//! Parsing of HTTP response heads delivered line by line by libcurl, plus
//! filename detection.

use percent_encoding::percent_decode_str;

use crate::sanitize::sanitize_filename;

/// Limits against hostile servers.
const MAX_HEADER_LINES: usize = 256;
const MAX_HEADER_BYTES: usize = 64 * 1024;

/// One final (non-1xx) response head.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    pub status: u32,
    pub headers: Vec<(String, String)>,
}

impl Head {
    /// Last value of header `name` (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .rev()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn content_length(&self) -> Option<u64> {
        self.get("content-length")?.trim().parse().ok()
    }

    pub fn content_range(&self) -> Option<ContentRange> {
        parse_content_range(self.get("content-range")?)
    }
}

/// Collects header lines across redirects; tracks the effective URL.
#[derive(Debug)]
pub struct HeadParser {
    current: Head,
    bytes: usize,
    /// Completed final head (status >= 200, not a followed redirect).
    pub complete: Option<Head>,
    /// URL of the response currently being parsed (follows `Location`).
    pub effective_url: String,
    pub overflow: bool,
}

impl HeadParser {
    pub fn new(request_url: &str) -> Self {
        HeadParser {
            current: Head::default(),
            bytes: 0,
            complete: None,
            effective_url: request_url.to_owned(),
            overflow: false,
        }
    }

    /// Feed one raw header line (including CRLF). Returns false to abort.
    pub fn line(&mut self, raw: &[u8]) -> bool {
        self.bytes += raw.len();
        if self.bytes > MAX_HEADER_BYTES || self.current.headers.len() > MAX_HEADER_LINES {
            self.overflow = true;
            return false;
        }
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches(['\r', '\n']);
        if line.starts_with("HTTP/") {
            // New response (first, after 1xx, or after a redirect).
            let status = line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            self.current = Head {
                status,
                headers: Vec::new(),
            };
            self.complete = None;
            return true;
        }
        if line.is_empty() {
            let head = std::mem::take(&mut self.current);
            if (300..400).contains(&head.status) {
                if let Some(loc) = head.get("location") {
                    if let Ok(base) = url::Url::parse(&self.effective_url) {
                        if let Ok(next) = base.join(loc.trim()) {
                            self.effective_url = next.to_string();
                        }
                    }
                }
            } else if head.status >= 200 {
                self.complete = Some(head);
            }
            self.bytes = 0;
            return true;
        }
        if let Some((k, v)) = line.split_once(':') {
            self.current
                .headers
                .push((k.trim().to_owned(), v.trim().to_owned()));
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentRange {
    pub start: u64,
    /// Inclusive.
    pub end: u64,
    pub total: Option<u64>,
}

pub fn parse_content_range(v: &str) -> Option<ContentRange> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (a, b) = range.trim().split_once('-')?;
    let start: u64 = a.trim().parse().ok()?;
    let end: u64 = b.trim().parse().ok()?;
    if end < start {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse::<u64>().ok()?),
    };
    if total.is_some_and(|t| end >= t) {
        return None;
    }
    Some(ContentRange { start, end, total })
}

/// Total from an unsatisfied-range `Content-Range: bytes */N` (sent with 416).
pub fn unsatisfied_range_total(v: &str) -> Option<u64> {
    v.trim()
        .strip_prefix("bytes")?
        .trim_start()
        .strip_prefix("*/")?
        .trim()
        .parse()
        .ok()
}

/// Filename from a `Content-Disposition` value. Prefers RFC 5987 `filename*`.
pub fn content_disposition_filename(v: &str) -> Option<String> {
    let mut plain: Option<String> = None;
    let mut extended: Option<String> = None;
    for param in split_params(v).into_iter().skip(1) {
        let Some((k, val)) = param.split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let val = val.trim();
        if k == "filename*" {
            // charset'lang'pct-encoded
            let mut parts = val.splitn(3, '\'');
            let (Some(charset), Some(_lang), Some(enc)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let bytes: Vec<u8> = percent_decode_str(enc.trim_matches('"')).collect();
            let s = if charset.eq_ignore_ascii_case("utf-8") {
                String::from_utf8(bytes).ok()
            } else {
                // ISO-8859-1: bytes map 1:1 to code points.
                Some(bytes.iter().map(|&b| b as char).collect())
            };
            if let Some(s) = s.filter(|s| !s.trim().is_empty()) {
                extended = Some(s);
            }
        } else if k == "filename" {
            let s = unquote(val);
            if !s.trim().is_empty() {
                plain = Some(s);
            }
        }
    }
    extended.or(plain)
}

/// Split on `;` outside quoted strings.
fn split_params(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut esc = false;
    for c in v.chars() {
        if in_q {
            cur.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_q = false;
            }
        } else if c == '"' {
            in_q = true;
            cur.push(c);
        } else if c == ';' {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let inner = &v[1..v.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut esc = false;
        for c in inner.chars() {
            if esc {
                out.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else {
                out.push(c);
            }
        }
        out
    } else {
        // Some servers send percent-encoded UTF-8 in plain `filename`.
        let decoded: Vec<u8> = percent_decode_str(v).collect();
        String::from_utf8(decoded).unwrap_or_else(|_| v.to_owned())
    }
}

/// Last non-empty path segment of a URL, percent-decoded.
pub fn url_filename(u: &str) -> Option<String> {
    let parsed = url::Url::parse(u).ok()?;
    let seg = parsed.path_segments()?.rev().find(|s| !s.is_empty())?;
    let bytes: Vec<u8> = percent_decode_str(seg).collect();
    let s = String::from_utf8(bytes).ok()?;
    (!s.trim().is_empty()).then_some(s)
}

/// Extension for common MIME types, used when the name has none.
pub fn mime_extension(mime: &str) -> Option<&'static str> {
    let m = mime.split(';').next()?.trim().to_ascii_lowercase();
    Some(match m.as_str() {
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/x-7z-compressed" => "7z",
        "application/vnd.rar" | "application/x-rar-compressed" => "rar",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-tar" => "tar",
        "application/pdf" => "pdf",
        "application/x-msdownload" | "application/vnd.microsoft.portable-executable" => "exe",
        "application/x-msi" | "application/x-ms-installer" => "msi",
        "application/x-iso9660-image" => "iso",
        "application/json" => "json",
        "text/plain" => "txt",
        "text/html" => "html",
        "text/csv" => "csv",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/aac" => "aac",
        "audio/ogg" => "ogg",
        "audio/flac" => "flac",
        "audio/wav" | "audio/x-wav" => "wav",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/mp2t" => "ts",
        "video/quicktime" => "mov",
        _ => return None,
    })
}

/// Choose a sanitized filename: Content-Disposition, else final URL, else request
/// URL, else a fallback; add an extension from the MIME type when missing.
pub fn choose_filename(head: &Head, final_url: &str, request_url: &str) -> String {
    let raw = head
        .get("content-disposition")
        .and_then(content_disposition_filename)
        .or_else(|| url_filename(final_url))
        .or_else(|| url_filename(request_url));
    let mut name = sanitize_filename(raw.as_deref().unwrap_or(""));
    let has_ext = name.rfind('.').is_some_and(|i| i > 0 && i < name.len() - 1);
    if !has_ext {
        if let Some(ext) = head.get("content-type").and_then(mime_extension) {
            name = sanitize_filename(&format!("{name}.{ext}"));
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(p: &mut HeadParser, lines: &[&str]) {
        for l in lines {
            assert!(p.line(format!("{l}\r\n").as_bytes()));
        }
    }

    #[test]
    fn parser_tracks_redirects_and_final_head() {
        let mut p = HeadParser::new("http://a.test/start?x=1");
        feed(&mut p, &["HTTP/1.1 302 Found", "Location: /next", ""]);
        assert!(p.complete.is_none());
        assert_eq!(p.effective_url, "http://a.test/next");
        feed(
            &mut p,
            &[
                "HTTP/1.1 301 Moved",
                "Location: https://cdn.test/f/file.zip",
                "",
            ],
        );
        feed(&mut p, &["HTTP/2 100", ""]);
        feed(
            &mut p,
            &[
                "HTTP/2 206",
                "content-range: bytes 0-9/100",
                "ETag: \"x\"",
                "",
            ],
        );
        let h = p.complete.as_ref().unwrap();
        assert_eq!(h.status, 206);
        assert_eq!(h.get("Etag"), Some("\"x\""));
        assert_eq!(
            h.content_range(),
            Some(ContentRange {
                start: 0,
                end: 9,
                total: Some(100)
            })
        );
        assert_eq!(p.effective_url, "https://cdn.test/f/file.zip");
    }

    #[test]
    fn parser_rejects_header_floods() {
        let mut p = HeadParser::new("http://a.test/");
        p.line(b"HTTP/1.1 200 OK\r\n");
        let long = format!("X: {}\r\n", "a".repeat(70_000));
        assert!(!p.line(long.as_bytes()));
        assert!(p.overflow);
    }

    #[test]
    fn content_range_parsing() {
        assert_eq!(
            parse_content_range("bytes 0-0/1"),
            Some(ContentRange {
                start: 0,
                end: 0,
                total: Some(1)
            })
        );
        assert_eq!(
            parse_content_range("bytes 5-9/*"),
            Some(ContentRange {
                start: 5,
                end: 9,
                total: None
            })
        );
        assert_eq!(parse_content_range("bytes 9-5/10"), None);
        assert_eq!(parse_content_range("bytes 0-10/10"), None);
        assert_eq!(parse_content_range("bytes */10"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
        assert_eq!(unsatisfied_range_total("bytes */0"), Some(0));
        assert_eq!(unsatisfied_range_total("bytes */1234"), Some(1234));
        assert_eq!(unsatisfied_range_total("bytes 0-1/2"), None);
    }

    #[test]
    fn content_disposition_variants() {
        let cd = content_disposition_filename;
        assert_eq!(
            cd("attachment; filename=\"a b.zip\"").as_deref(),
            Some("a b.zip")
        );
        assert_eq!(
            cd("attachment; filename=plain.txt").as_deref(),
            Some("plain.txt")
        );
        assert_eq!(
            cd("attachment; filename=\"r_sum_.pdf\"; filename*=UTF-8''r%C3%A9sum%C3%A9.pdf")
                .as_deref(),
            Some("résumé.pdf")
        );
        assert_eq!(
            cd("attachment; filename*=iso-8859-1'en'caf%E9.txt").as_deref(),
            Some("café.txt")
        );
        assert_eq!(
            cd("attachment; filename=\"semi;colon \\\"q\\\".txt\"").as_deref(),
            Some("semi;colon \"q\".txt")
        );
        assert_eq!(
            cd("attachment; filename=%E6%97%A5.zip").as_deref(),
            Some("日.zip")
        );
        assert_eq!(cd("inline").as_deref(), None);
        assert_eq!(cd("attachment; filename=\"\"").as_deref(), None);
    }

    #[test]
    fn filename_choice_order_and_sanitizing() {
        let head = |h: &[(&str, &str)]| Head {
            status: 200,
            headers: h
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
        };
        let h = head(&[(
            "Content-Disposition",
            "attachment; filename=\"../../evil.exe\"",
        )]);
        assert_eq!(
            choose_filename(&h, "http://a.test/x.zip", "http://a.test/"),
            "evil.exe"
        );
        let h = head(&[]);
        assert_eq!(
            choose_filename(&h, "http://a.test/dir/My%20File.iso?x=1", ""),
            "My File.iso"
        );
        let h = head(&[("Content-Type", "application/zip")]);
        assert_eq!(
            choose_filename(&h, "http://a.test/download", ""),
            "download.zip"
        );
        assert_eq!(
            choose_filename(&h, "http://a.test/", "http://a.test/"),
            "download.zip"
        );
        let h = head(&[]);
        assert_eq!(
            choose_filename(&h, "http://a.test/", "http://a.test/"),
            "download"
        );
    }
}
