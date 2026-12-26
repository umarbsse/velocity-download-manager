//! Links in what the user copies in any program: reading the Windows clipboard
//! and finding addresses of files in it. Nothing here uses the network.

use url::Url;
use vdm_engine::headers::url_filename;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

/// Most characters looked at, and most links offered at once.
const MAX_TEXT: usize = 256 * 1024;
const MAX_LINKS: usize = 200;
const CF_UNICODETEXT: u32 = 13;

/// What was copied: plain text, and the web form of it when there is one.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Copied {
    pub text: String,
    pub html: String,
}

/// Name of the file an address stands for: the end of its path, or a name in
/// its query (`?file=setup.exe`, `response-content-disposition=…filename=…`).
fn file_names(u: &Url) -> Vec<String> {
    let mut names: Vec<String> = url_filename(u.as_str()).into_iter().collect();
    for (k, v) in u.query_pairs().take(50) {
        match k.to_ascii_lowercase().as_str() {
            "file" | "filename" | "file_name" | "fname" | "name" | "download" => {
                names.push(v.rsplit(['/', '\\']).next().unwrap_or_default().to_owned())
            }
            "response-content-disposition" | "rscd" => {
                // The keyword is ASCII, so lower-casing keeps every position.
                let low = v.to_ascii_lowercase();
                if let Some(at) = low.find("filename=") {
                    let name = v[at + 9..].split(';').next().unwrap_or_default();
                    names.push(name.trim().trim_matches('"').to_owned());
                }
            }
            _ => {}
        }
    }
    names
}

fn wanted(u: &Url, is_type: &dyn Fn(&str) -> bool) -> bool {
    file_names(u).iter().any(|n| {
        n.rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && is_type(ext))
    })
}

/// The address at the start of `s`, without the punctuation of the sentence around it.
fn address(s: &str) -> &str {
    let end = s
        .find(|c: char| c.is_whitespace() || c.is_control() || "<>\"“”«»".contains(c))
        .unwrap_or(s.len());
    let mut a = &s[..end];
    while let Some(c) = a.chars().last() {
        let unpaired = |open: char| a.matches(c).count() > a.matches(open).count();
        let cut = match c {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '…' | '’' => true,
            ')' => unpaired('('),
            ']' => unpaired('['),
            '}' => unpaired('{'),
            _ => false,
        };
        if !cut {
            break;
        }
        a = &a[..a.len() - c.len_utf8()];
    }
    a
}

/// Positions where a web address starts.
fn starts(text: &str) -> Vec<usize> {
    let low = text.to_ascii_lowercase();
    let mut v: Vec<usize> = ["http://", "https://", "ftp://"]
        .iter()
        .flat_map(|p| low.match_indices(p).map(|(i, _)| i).collect::<Vec<_>>())
        // Not inside another word or address ("…?u=https://…", "vdm:https://…").
        .filter(|i| {
            !low[..*i]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric() || "=/:&%?".contains(c))
        })
        .collect();
    v.sort_unstable();
    v
}

/// Targets of the links in copied web content.
fn hrefs(html: &str) -> Vec<String> {
    let low = html.to_ascii_lowercase();
    let mut out = Vec::new();
    for (i, _) in low.match_indices("href=").take(MAX_LINKS * 5) {
        let rest = &html[i + 5..];
        let v = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or_default(),
            _ => rest
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or_default(),
        };
        out.push(v.replace("&amp;", "&"));
    }
    out
}

/// Addresses of files (`is_type` knows their extensions) in what was copied.
/// Empty for long texts that only mention a link: the user copied the text.
pub fn links(c: &Copied, is_type: &dyn Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let found = starts(&c.text)
        .into_iter()
        .map(|i| address(&c.text[i..]).to_owned())
        .chain(hrefs(&c.html));
    for a in found {
        if out.len() >= MAX_LINKS {
            break;
        }
        let Ok(u) = Url::parse(&a) else { continue };
        if a.len() <= 8192
            && matches!(u.scheme(), "http" | "https" | "ftp")
            && u.host_str().is_some_and(|h| !h.is_empty())
            && wanted(&u, is_type)
            && !out.contains(&a)
        {
            out.push(a);
        }
    }
    let around = c.text.chars().count()
        - out
            .iter()
            .filter(|a| c.text.contains(a.as_str()))
            .map(|a| a.chars().count())
            .sum::<usize>()
            .min(c.text.chars().count());
    if around > 200 * out.len() {
        out.clear();
    }
    out
}

fn format(name: &str) -> u32 {
    let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated string that lives through the call.
    unsafe { RegisterClipboardFormatW(w.as_ptr()) }
}

/// True when the program that copied it is Velocity's own window.
fn copied_by_velocity() -> bool {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: plain queries; the handle is closed, `len` is the buffer's size.
    unsafe {
        let owner = GetClipboardOwner();
        let mut pid = 0;
        if owner.is_null() || GetWindowThreadProcessId(owner, &mut pid) == 0 {
            return false;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return false;
        }
    }
    String::from_utf16_lossy(&buf[..len as usize])
        .to_ascii_lowercase()
        .ends_with("\\velocity.exe")
}

/// Bytes of one clipboard format, at most `max`. The clipboard must be open.
unsafe fn data(format: u32, max: usize) -> Option<Vec<u8>> {
    let h = GetClipboardData(format);
    if h.is_null() {
        return None;
    }
    let p = GlobalLock(h as _) as *const u8;
    if p.is_null() {
        return None;
    }
    let n = GlobalSize(h as _).min(max);
    let v = std::slice::from_raw_parts(p, n).to_vec();
    GlobalUnlock(h as _);
    Some(v)
}

/// What is on the clipboard; `None` when it holds no text, when Velocity itself
/// put it there, or when the program that did asks others not to look
/// (password managers do).
pub fn read() -> Option<Copied> {
    let private = [
        "ExcludeClipboardContentFromMonitorProcessing",
        "Clipboard Viewer Ignore",
    ];
    let html = format("HTML Format");
    // SAFETY: clipboard opened/closed in pairs; `data` copies what it returns.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0
            || private
                .iter()
                .any(|n| IsClipboardFormatAvailable(format(n)) != 0)
            || copied_by_velocity()
        {
            return None;
        }
        // The program that copied may still hold it for a moment.
        let mut tries = 0;
        while OpenClipboard(std::ptr::null_mut()) == 0 {
            tries += 1;
            if tries > 5 {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let text = data(CF_UNICODETEXT, MAX_TEXT * 2);
        let html = data(html, MAX_TEXT * 2);
        CloseClipboard();
        let wide: Vec<u16> = text?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .take_while(|c| *c != 0)
            .collect();
        let html: Vec<u8> = html
            .unwrap_or_default()
            .into_iter()
            .take_while(|b| *b != 0)
            .collect();
        let html = String::from_utf8_lossy(&html);
        // Only what was selected, not what the page has around it.
        let html = html
            .split_once("<!--StartFragment-->")
            .map_or(&*html, |(_, f)| f)
            .split("<!--EndFragment-->")
            .next()
            .unwrap_or_default();
        Some(Copied {
            text: String::from_utf16_lossy(&wide),
            html: html.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str, html: &str) -> Vec<String> {
        links(
            &Copied {
                text: text.into(),
                html: html.into(),
            },
            &|e| matches!(e.to_ascii_lowercase().as_str(), "zip" | "exe" | "pdf"),
        )
    }

    #[test]
    fn links_in_text() {
        assert_eq!(
            of(" https://a.test/x.zip\r\n", ""),
            ["https://a.test/x.zip"]
        );
        assert_eq!(
            of("Get it (https://a.test/x(1).zip), or HTTPS://b.test/Y.EXE. Both: https://a.test/x(1).zip", ""),
            ["https://a.test/x(1).zip", "HTTPS://b.test/Y.EXE"]
        );
        assert_eq!(of("<ftp://a.test/x.pdf>", ""), ["ftp://a.test/x.pdf"]);
        for none in [
            "",
            "https://a.test/page.html",
            "https://a.test/.zip",
            "https://a.test/",
            "file:///C:/a.zip",
            "x.zip",
            "https:///x.zip",
            "vdm:https://a.test/x.zip",
        ] {
            assert!(of(none, "").is_empty(), "{none}");
        }
    }

    #[test]
    fn names_in_the_query() {
        for u in [
            "https://a.test/get?id=1&file=setup.exe",
            "https://a.test/get?filename=dir%2Fsetup.exe",
            "https://s3.test/abc?response-content-disposition=attachment%3B%20filename%3D%22setup.exe%22&sig=1",
        ] {
            assert_eq!(of(u, ""), [u]);
        }
        assert!(of("https://a.test/view?u=https://b.test/x.zip", "").is_empty());
    }

    #[test]
    fn links_behind_a_label() {
        assert_eq!(
            of(
                "Download here",
                r#"<p><a class=x href="https://a.test/x.zip?a=1&amp;b=2">Download here</a> <A HREF='https://a.test/p.html'>p</A>"#
            ),
            ["https://a.test/x.zip?a=1&b=2"]
        );
        assert!(of("a", "<a href=").is_empty());
        assert!(of("a", "<a href=\"/x.zip\">").is_empty(), "relative");
    }

    #[test]
    fn a_long_text_is_not_a_link() {
        let long = "word ".repeat(100);
        assert!(of(&format!("{long} https://a.test/x.zip"), "").is_empty());
        assert_eq!(of(&"https://a.test/x.zip ".repeat(500), "").len(), 0);
        let many: Vec<String> = (0..500)
            .map(|i| format!("https://a.test/{i}.zip"))
            .collect();
        assert_eq!(of(&many[..150].join("\n"), "").len(), 150);
    }
}
