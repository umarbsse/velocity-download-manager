//! Filename sanitizing and path-traversal protection.
//!
//! Remote servers, web pages, and browser extensions control filenames and
//! directory structures (Content-Disposition, URL paths, grabber site layouts).
//! Nothing from those sources may be used as a path without passing through
//! [`sanitize_filename`] or [`safe_join`].

use std::path::{Component, Path, PathBuf};

/// Name used when sanitizing leaves nothing usable.
pub const FALLBACK_NAME: &str = "download";

/// Maximum filename length in UTF-16 code units. NTFS allows 255; we keep
/// headroom for ` (123)` duplicate suffixes and the `.vdmpart` temp suffix.
pub const MAX_NAME_UTF16: usize = 200;

const RESERVED_DEVICES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM0", "COM1", "COM2", "COM3", "COM4",
    "COM5", "COM6", "COM7", "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3",
    "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// Characters that change how text is displayed and can be used to spoof file
/// extensions (e.g. `invoice\u{202E}fdp.exe` shows as `invoiceexe.pdf`).
fn is_bidi_or_invisible(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}')
}

fn is_forbidden(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
}

/// Turn untrusted text into a single safe Windows filename component.
///
/// Guarantees: the result is non-empty, contains no path separators, no
/// characters invalid on NTFS, no control or bidi-override characters, is not
/// `.`/`..`, is not a reserved device name, does not end in a dot or space, and
/// is at most [`MAX_NAME_UTF16`] UTF-16 units (the extension is kept when
/// truncating).
pub fn sanitize_filename(input: &str) -> String {
    // Only the last path component is a filename; servers sometimes send paths.
    let last = input.rsplit(['/', '\\']).next().unwrap_or("");

    let mut s: String = last
        .chars()
        .filter(|c| !is_bidi_or_invisible(*c))
        .map(|c| if is_forbidden(c) { '_' } else { c })
        .collect();

    // Collapse whitespace runs (tabs/newlines were already turned into '_').
    s = s
        .split(' ')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    // Windows strips trailing dots/spaces, which can change the meaning of a name.
    let trimmed = s.trim_end_matches(['.', ' ']).trim_start_matches(' ');
    s = trimmed.to_owned();

    if s.is_empty() || s.chars().all(|c| c == '.') {
        return FALLBACK_NAME.to_owned();
    }

    // Reserved device names, with or without an extension (e.g. `nul.txt`).
    let stem = s.split('.').next().unwrap_or("").trim_end();
    if RESERVED_DEVICES
        .iter()
        .any(|d| d.eq_ignore_ascii_case(stem))
    {
        s.insert(0, '_');
    }

    truncate_keep_extension(&s, MAX_NAME_UTF16)
}

fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

fn truncate_utf16(s: &str, max: usize) -> &str {
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.len_utf16();
        if used > max {
            return &s[..i];
        }
    }
    s
}

fn truncate_keep_extension(name: &str, max: usize) -> String {
    if utf16_len(name) <= max {
        return name.to_owned();
    }
    // Keep a short extension (up to 16 units) intact.
    if let Some(dot) = name.rfind('.') {
        let ext = &name[dot..];
        let ext_len = utf16_len(ext);
        if dot > 0 && ext_len <= 16 && ext_len < max {
            let stem = truncate_utf16(&name[..dot], max - ext_len).trim_end_matches(['.', ' ']);
            if !stem.is_empty() {
                return format!("{stem}{ext}");
            }
        }
    }
    let t = truncate_utf16(name, max).trim_end_matches(['.', ' ']);
    if t.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        t.to_owned()
    }
}

/// Errors from [`safe_join`].
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PathError {
    #[error("relative path is empty after sanitizing")]
    Empty,
    #[error("relative path tries to leave the destination folder")]
    Traversal,
    #[error("base folder must be an absolute path")]
    BaseNotAbsolute,
}

/// Join an untrusted relative path (e.g. a URL path from the site grabber) onto a
/// trusted absolute `base`, guaranteeing the result stays inside `base`.
///
/// Each component is sanitized with [`sanitize_filename`]. `.` components are
/// dropped. `..` components, drive prefixes and UNC/rooted paths are rejected
/// rather than silently rewritten, so callers notice hostile input.
pub fn safe_join(base: &Path, untrusted_relative: &str) -> Result<PathBuf, PathError> {
    if !base.is_absolute() {
        return Err(PathError::BaseNotAbsolute);
    }
    let rel = untrusted_relative.trim();
    if rel.starts_with(['/', '\\']) && rel.trim_start_matches(['/', '\\']).is_empty() {
        return Err(PathError::Empty);
    }
    // A drive letter (`C:`), UNC (`\\server`) or device (`\\?\`) prefix is hostile.
    if rel.starts_with("\\\\") || rel.starts_with("//") {
        return Err(PathError::Traversal);
    }
    let bytes = rel.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(PathError::Traversal);
    }

    let mut out = base.to_path_buf();
    let mut pushed = 0;
    for raw in rel.split(['/', '\\']) {
        let raw = raw.trim();
        if raw.is_empty() || raw == "." {
            continue;
        }
        // `..` and Windows' equivalent spellings like `.. ` or `...`.
        if raw.chars().all(|c| c == '.') {
            return Err(PathError::Traversal);
        }
        out.push(sanitize_filename(raw));
        pushed += 1;
    }
    if pushed == 0 {
        return Err(PathError::Empty);
    }
    // Defence in depth: the joined path must contain only normal components
    // beyond `base`.
    let tail = out.strip_prefix(base).map_err(|_| PathError::Traversal)?;
    if tail
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(PathError::Traversal);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_are_unchanged() {
        assert_eq!(sanitize_filename("report.pdf"), "report.pdf");
        assert_eq!(sanitize_filename("résumé v2.pdf"), "résumé v2.pdf");
        assert_eq!(sanitize_filename("日本語.zip"), "日本語.zip");
        assert_eq!(sanitize_filename(".bashrc"), ".bashrc");
    }

    #[test]
    fn path_components_are_stripped() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(
            sanitize_filename("..\\..\\Windows\\System32\\evil.dll"),
            "evil.dll"
        );
        assert_eq!(sanitize_filename("C:\\Users\\x\\a.txt"), "a.txt");
    }

    #[test]
    fn forbidden_characters_are_replaced() {
        assert_eq!(
            sanitize_filename("a<b>c:d\"e|f?g*h.txt"),
            "a_b_c_d_e_f_g_h.txt"
        );
        assert_eq!(sanitize_filename("tab\there\nnew.txt"), "tab_here_new.txt");
        assert_eq!(
            sanitize_filename("file.txt:Zone.Identifier"),
            "file.txt_Zone.Identifier"
        );
    }

    #[test]
    fn trailing_dots_and_spaces_removed() {
        assert_eq!(sanitize_filename("name.exe. . "), "name.exe");
        assert_eq!(
            sanitize_filename("   spaced    out   .txt"),
            "spaced out .txt"
        );
    }

    #[test]
    fn empty_and_dot_names_fall_back() {
        for n in ["", " ", ".", "..", "...", "/", "\\", "a/", "\u{202E}"] {
            assert_eq!(sanitize_filename(n), FALLBACK_NAME, "input {n:?}");
        }
    }

    #[test]
    fn reserved_device_names_are_prefixed() {
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_filename("com1.tar.gz"), "_com1.tar.gz");
        assert_eq!(sanitize_filename("LPT¹"), "_LPT¹");
        assert_eq!(sanitize_filename("console.txt"), "console.txt");
        assert_eq!(sanitize_filename("con .txt"), "_con .txt");
    }

    #[test]
    fn bidi_spoofing_characters_removed() {
        assert_eq!(
            sanitize_filename("invoice\u{202E}fdp.exe"),
            "invoicefdp.exe"
        );
        assert_eq!(sanitize_filename("a\u{200B}b.txt"), "ab.txt");
    }

    #[test]
    fn long_names_truncated_keeping_extension() {
        let long = format!("{}.mp4", "x".repeat(500));
        let s = sanitize_filename(&long);
        assert_eq!(utf16_len(&s), MAX_NAME_UTF16);
        assert!(s.ends_with(".mp4"));
        // Surrogate pairs are never split.
        let emoji = format!("{}.txt", "😀".repeat(300));
        let s = sanitize_filename(&emoji);
        assert!(utf16_len(&s) <= MAX_NAME_UTF16);
        assert!(s.ends_with(".txt"));
    }

    fn base() -> PathBuf {
        PathBuf::from(r"C:\Downloads\site")
    }

    #[test]
    fn safe_join_normal_paths() {
        assert_eq!(
            safe_join(&base(), "img/a.png").unwrap(),
            base().join("img").join("a.png")
        );
        assert_eq!(
            safe_join(&base(), "/img//./b.png").unwrap(),
            base().join("img").join("b.png")
        );
        assert_eq!(
            safe_join(&base(), "d\\e.txt").unwrap(),
            base().join("d").join("e.txt")
        );
    }

    #[test]
    fn safe_join_rejects_traversal() {
        for bad in [
            "../x",
            "a/../../x",
            "a\\..\\x",
            "..",
            "a/.../b",
            "C:\\x",
            "c:x",
            "\\\\srv\\share\\x",
            "//srv/x",
        ] {
            assert_eq!(
                safe_join(&base(), bad),
                Err(PathError::Traversal),
                "input {bad:?}"
            );
        }
    }

    #[test]
    fn safe_join_sanitizes_components() {
        assert_eq!(
            safe_join(&base(), "con/a:b.txt").unwrap(),
            base().join("_con").join("a_b.txt")
        );
    }

    #[test]
    fn safe_join_rejects_empty_and_relative_base() {
        assert_eq!(safe_join(&base(), ""), Err(PathError::Empty));
        assert_eq!(safe_join(&base(), "/"), Err(PathError::Empty));
        assert_eq!(safe_join(&base(), "./."), Err(PathError::Empty));
        assert_eq!(
            safe_join(Path::new("rel"), "a"),
            Err(PathError::BaseNotAbsolute)
        );
    }
}
