//! Robustness of everything the engine parses from servers and pages:
//! response headers, file names, HLS playlists, DASH manifests, WebVTT,
//! checksums and proxy lists. Mutated inputs must never panic, hang or
//! allocate without bound, and the safety guarantees of `sanitize` must hold
//! for every input. See `tools/fuzzkit`.

use std::path::Path;

use vdm_engine::headers::{
    choose_filename, content_disposition_filename, parse_content_range, unsatisfied_range_total,
    url_filename, HeadParser,
};
use vdm_engine::media::{dash, hls, mux, plan};
use vdm_engine::sanitize::{safe_join, sanitize_filename, MAX_NAME_UTF16};
use vdm_engine::{Checksum, DownloadError};
use vdm_fuzzkit::Fuzzer;

const HEAD: &[u8] = b"HTTP/1.1 301 Moved\r\nLocation: /b/c.zip?x=1\r\n\r\nHTTP/1.1 206 Partial Content\r\nContent-Type: application/zip\r\nContent-Length: 100\r\nContent-Range: bytes 0-99/1000\r\nContent-Disposition: attachment; filename=\"a b.zip\"; filename*=UTF-8''%E2%82%AC%20rates.zip\r\nETag: \"abc\"\r\nLast-Modified: Wed, 21 Oct 2015 07:28:00 GMT\r\nAccept-Ranges: bytes\r\n\r\n";

#[test]
fn response_headers() {
    Fuzzer::new(
        &[HEAD, b"HTTP/2 200\r\ncontent-length: 5\r\n\r\n"],
        &[
            "HTTP/1.1 ",
            "\r\n",
            ": ",
            "Content-Range: bytes ",
            "Location: ",
            "filename*=",
            "/*",
        ],
    )
    .run("headers", |b| {
        let mut p = HeadParser::new("https://example.test/a/file.bin");
        for line in b.split_inclusive(|c| *c == b'\n') {
            if !p.line(line) {
                break;
            }
        }
        if let Some(h) = &p.complete {
            let _ = h.content_length();
            let _ = h.content_range();
            let name = choose_filename(h, &p.effective_url, "https://example.test/a/file.bin");
            assert_safe_name(&name);
        }
    });
}

#[test]
fn header_values() {
    Fuzzer::new(
        &[
            b"attachment; filename=\"report.pdf\"",
            b"attachment; filename*=UTF-8''na%C3%AFve%20file.txt; filename=x",
            b"inline; filename=..\\..\\windows\\system32\\evil.dll",
            b"bytes 0-99/1000",
            b"bytes */5000",
        ],
        &[
            "filename=",
            "filename*=",
            "''",
            "%",
            "\"",
            "bytes ",
            "-",
            "/",
        ],
    )
    .run_str("header values", |s| {
        if let Some(n) = content_disposition_filename(s) {
            assert_safe_name(&sanitize_filename(&n));
        }
        if let Some(r) = parse_content_range(s) {
            let _ = format!("{r:?}");
        }
        let _ = unsatisfied_range_total(s);
        let _ = Checksum::parse(s);
        let _ = vdm_engine::proxy::pick_from_list(s, "https");
        let _ = vdm_engine::proxy::bypassed("host.example.test", &[s.to_owned()]);
    });
}

fn assert_safe_name(n: &str) {
    assert!(!n.is_empty());
    assert!(n.encode_utf16().count() <= MAX_NAME_UTF16, "{n:?}");
    assert!(
        !n.chars().any(
            |c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()
        ),
        "{n:?}"
    );
    assert!(n != "." && n != "..", "{n:?}");
    assert!(!n.ends_with(['.', ' ']), "{n:?}");
}

#[test]
fn file_names_and_paths() {
    let base = Path::new(r"C:\Downloads\site");
    Fuzzer::new(
        &[
            b"a/b/c.txt",
            b"../../etc/passwd",
            b"C:\\Windows\\x.exe",
            b"\\\\server\\share\\f",
            b"CON.txt",
            b"invoice\xe2\x80\xaefdp.exe",
            b"x/./y/%2e%2e/z",
        ],
        &[
            "..", "/", "\\", ":", "CON", "NUL.", "\u{202e}", " .", "\u{feff}",
        ],
    )
    .run_str("names", |s| {
        assert_safe_name(&sanitize_filename(s));
        if let Some(n) = url_filename(&format!("https://h.test/{s}")) {
            let _ = sanitize_filename(&n);
        }
        if let Ok(p) = safe_join(base, s) {
            assert!(p.starts_with(base), "{p:?} escaped {base:?}");
            for c in p.strip_prefix(base).unwrap().components() {
                assert!(
                    matches!(c, std::path::Component::Normal(_)),
                    "{p:?} has {c:?}"
                );
            }
        }
    });
}

const M3U8_MASTER: &[u8] = b"#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"a/en.m3u8\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Fr\",URI=\"s/fr.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=1280000,AVERAGE-BANDWIDTH=1000000,RESOLUTION=1280x720,CODECS=\"avc1.4d401f,mp4a.40.2\",AUDIO=\"aud\",SUBTITLES=\"subs\"\nv/720.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=640000,RESOLUTION=640x360\nhttps://cdn.test/v/360.m3u8\n";
const M3U8_MEDIA: &[u8] = b"#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:18446744073709551614\n#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x00000000000000000000000000000001\n#EXTINF:4.0,\n#EXT-X-BYTERANGE:1000@800\nseg.mp4\n#EXTINF:4.0,\n#EXT-X-BYTERANGE:1000\nseg.mp4\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:3.5,title\nhttps://cdn.test/s3.ts\n#EXT-X-ENDLIST\n";

#[test]
fn hls_playlists() {
    Fuzzer::new(
        &[M3U8_MASTER, M3U8_MEDIA],
        &[
            "#EXT-X-STREAM-INF:",
            "#EXT-X-MEDIA:",
            "#EXT-X-BYTERANGE:",
            "#EXT-X-KEY:",
            "#EXT-X-MAP:",
            "#EXTINF:",
            "#EXT-X-MEDIA-SEQUENCE:",
            "URI=\"",
            "IV=0x",
            "\n",
            "18446744073709551615@18446744073709551615",
            "0@0",
            "RESOLUTION=",
            "x",
        ],
    )
    .run_str("hls", |s| {
        let _ = hls::attributes(s);
        if let Ok(hls::Playlist::Media(m)) = hls::parse(s, "https://cdn.test/v/720.m3u8") {
            assert!(m.segments.len() <= dash::MAX_SEGMENTS);
            for seg in &m.segments {
                if let Some(r) = seg.range {
                    assert!(r.length > 0 && r.offset.checked_add(r.length).is_some());
                }
            }
        }
    });
}

const MPD: &[u8] = br#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT20S">
 <BaseURL>https://cdn.test/movie/</BaseURL>
 <Period duration="PT20S">
  <AdaptationSet mimeType="video/mp4" codecs="avc1.640028">
   <SegmentTemplate timescale="1000" duration="4000" startNumber="1" media="$RepresentationID$/$Number%05d$.m4s" initialization="$RepresentationID$/init.mp4"/>
   <Representation id="1080p" bandwidth="5000000" width="1920" height="1080"/>
  </AdaptationSet>
  <AdaptationSet contentType="audio" mimeType="audio/mp4" lang="en">
   <SegmentTemplate timescale="48000" media="a/t$Time$.m4s" initialization="a/init.mp4">
    <SegmentTimeline><S t="0" d="96000" r="3"/><S d="48000" r="-1"/></SegmentTimeline>
   </SegmentTemplate>
   <Representation id="a" bandwidth="128000"/>
  </AdaptationSet>
  <AdaptationSet mimeType="video/mp4">
   <Representation id="list" bandwidth="1">
    <SegmentList><Initialization sourceURL="i.mp4" range="0-99"/><SegmentURL media="1.mp4" mediaRange="100-199"/></SegmentList>
   </Representation>
  </AdaptationSet>
  <AdaptationSet mimeType="text/vtt" lang="fr"><Representation id="s"><BaseURL>subs/fr.vtt</BaseURL></Representation></AdaptationSet>
 </Period>
</MPD>"#;

#[test]
fn dash_manifests() {
    Fuzzer::new(
        &[MPD, br#"<MPD><Period><AdaptationSet><ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/></AdaptationSet></Period></MPD>"#],
        &[
            "r=\"", "d=\"", "t=\"", "duration=\"", "timescale=\"0\"", "%0999999999d",
            "$Number$", "$Time$", "<S ", "/>", "PT", "H", "M", "S", "P1Y2M3DT4H5M6.7S",
            "18446744073709551615", "-1", "<SegmentTemplate ", "</", "\"",
        ],
    )
    .run_str("dash", |s| {
        let _ = dash::parse_duration(s);
        let _ = dash::fill_template(s, "id", 1, u64::MAX, u64::MAX);
        if let Ok(m) = dash::parse(s, "https://cdn.test/movie/manifest.mpd") {
            let total: usize = m.representations.iter().map(|r| r.segments.len()).sum();
            assert!(total <= dash::MAX_TOTAL_SEGMENTS);
        }
    });
}

struct OneDoc(String);

impl plan::Fetch for OneDoc {
    fn fetch(&self, url: &str) -> Result<(String, String), DownloadError> {
        Ok((self.0.clone(), url.to_owned()))
    }
}

#[test]
fn media_probe_of_hostile_manifests() {
    Fuzzer::new(&[M3U8_MASTER, M3U8_MEDIA, MPD], &["#EXT", "<", "\n"]).run_str("probe", |s| {
        let _ = plan::media_info(&OneDoc(s.to_owned()), "https://cdn.test/x.m3u8");
        let _ = plan::media_info(&OneDoc(s.to_owned()), "https://cdn.test/x.mpd");
    });
}

#[test]
fn webvtt_joining() {
    Fuzzer::new(
        &[b"\xef\xbb\xbfWEBVTT\r\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\r\n\r\n00:00:00.200 --> 00:00:01.000\r\nHello\r\n\r\nWEBVTT\n\n00:00:02.200 --> 00:00:03.000\nWorld\n"],
        &["WEBVTT", "\n", "\r\n", "-->", "NOTE"],
    )
    .run_str("webvtt", |s| {
        let out = mux::join_webvtt(s);
        assert!(out.starts_with("WEBVTT"));
        assert_eq!(out.matches("\nWEBVTT\n").count(), 0, "{out:?}");
    });
}

const YTDLP: &[u8] = br#"{"title":"T","extractor_key":"Youtube","duration":19,"is_live":false,
"subtitles":{"en":[{"ext":"vtt","url":"https://s.test/en.vtt","name":"English"}]},
"formats":[
{"format_id":"140","ext":"m4a","protocol":"https","url":"https://v.test/a","vcodec":"none","acodec":"mp4a.40.2","abr":129.8,"filesize":309288,"language":"en","language_preference":10,"downloader_options":{"http_chunk_size":100000}},
{"format_id":"134","ext":"mp4","protocol":"https","url":"https://v.test/v","vcodec":"avc1","acodec":"none","height":240,"fps":15,"tbr":136.2,"filesize":322379,"http_headers":{"User-Agent":"UA"}},
{"format_id":"d","protocol":"http_dash_segments","vcodec":"avc1","height":720,"fragment_base_url":"https://a.test/b/","fragments":[{"path":"i.mp4"},{"url":"https://b.test/s.m4s","filesize":5}]},
{"format_id":"h","protocol":"m3u8_native","url":"https://h.test/p.m3u8","vcodec":"avc1","height":1080}]}"#;

#[test]
fn ytdlp_answers() {
    use vdm_engine::media::site;
    Fuzzer::new(
        &[
            YTDLP,
            br#"{"format_id":"0","url":"https://a.test/x.mp4","vcodec":"h264"}"#,
        ],
        &[
            "\"has_drm\":true",
            "\"filesize\":18446744073709551615",
            "\"filesize\":0",
            "\"height\":4294967296",
            "\"fps\":1e308",
            "\"http_chunk_size\":1",
            "file:///",
            "javascript:",
            "\\r\\n",
            "null",
            "[]",
            "{}",
            "\"_type\":\"playlist\"",
            "\"protocol\":\"m3u8_native\"",
            "\"language_preference\":-9223372036854775808",
        ],
    )
    .run_str("ytdlp", |s| {
        if let Ok(m) = site::parse(s) {
            for f in &m.formats {
                assert!(
                    f.url.is_empty() || f.url.to_ascii_lowercase().starts_with("http"),
                    "{}",
                    f.url
                );
                assert!(f
                    .headers
                    .iter()
                    .all(|(k, v)| !k.contains('\n') && !v.contains('\n')));
            }
            for c in ["mp4", "webm", "mkv", ""] {
                let _ = site::info(&m, c);
            }
            let fetch = OneDoc("#EXTM3U\n#EXTINF:1,\nseg.ts\n#EXT-X-ENDLIST\n".into());
            for sel in [
                plan::MediaSelection::default(),
                plan::MediaSelection {
                    audio_only: true,
                    ..Default::default()
                },
                plan::MediaSelection {
                    video: Some("d".into()),
                    subtitles: vec!["sub:en".into()],
                    ..Default::default()
                },
            ] {
                if let Ok((p, src, _)) = site::site_plan(&fetch, &m, "https://p.test/", &sel, 0) {
                    assert_eq!(p.tracks.len(), src.formats.len());
                    let _ = site::refreshed_plan(&fetch, &m, &p, &src, 1);
                }
            }
        }
    });
}
