//! HLS (M3U8) playlist parsing.

use super::{resolve, ByteRange, KeyRef, SegmentRef};

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub uri: String,
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
    pub subtitles_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaType {
    Audio,
    Subtitles,
    Video,
    ClosedCaptions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rendition {
    pub kind: MediaType,
    pub group: String,
    pub name: String,
    pub language: Option<String>,
    pub uri: Option<String>,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub renditions: Vec<Rendition>,
    pub drm: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaPlaylist {
    pub segments: Vec<SegmentRef>,
    pub init: Option<SegmentRef>,
    pub duration: f64,
    pub endlist: bool,
    pub drm: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Playlist {
    Master(Master),
    Media(MediaPlaylist),
}

/// Parse `KEY=value,KEY="quoted, value"` attribute lists.
pub fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_ascii_uppercase();
        rest = &rest[eq + 1..];
        let value;
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            value = r[..end].to_owned();
            rest = r.get(end + 1..).unwrap_or("");
            rest = rest.trim_start_matches(',');
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            value = rest[..end].trim().to_owned();
            rest = rest.get(end + 1..).unwrap_or("");
        }
        out.push((key, value));
        rest = rest.trim_start();
    }
    out
}

fn attr<'a>(a: &'a [(String, String)], key: &str) -> Option<&'a str> {
    a.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn parse_byterange(v: &str, next_offset: u64) -> Option<ByteRange> {
    let (len, off) = match v.split_once('@') {
        Some((l, o)) => (l.trim().parse().ok()?, o.trim().parse().ok()?),
        None => (v.trim().parse().ok()?, next_offset),
    };
    // A zero length or a range past 2^64 cannot be requested.
    if len == 0 || off.checked_add(len).is_none() {
        return None;
    }
    Some(ByteRange {
        offset: off,
        length: len,
    })
}

fn parse_iv(v: &str) -> Option<[u8; 16]> {
    let hex = v
        .trim()
        .strip_prefix("0x")
        .or_else(|| v.trim().strip_prefix("0X"))?;
    if hex.len() > 32 || hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let padded = format!("{hex:0>32}");
    let mut iv = [0u8; 16];
    for (i, b) in iv.iter_mut().enumerate() {
        *b = u8::from_str_radix(&padded[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(iv)
}

/// Parse a playlist; relative URIs are resolved against `base_url`.
pub fn parse(text: &str, base_url: &str) -> Result<Playlist, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    match lines.next() {
        Some(l) if l.starts_with("#EXTM3U") => {}
        _ => return Err("not an HLS playlist (missing #EXTM3U)".into()),
    }
    let is_master = text.contains("#EXT-X-STREAM-INF");
    let mut master = Master::default();
    let mut media = MediaPlaylist::default();
    let mut pending_variant: Option<Vec<(String, String)>> = None;
    let mut seq: u64 = 0;
    let mut seg_duration = 0.0f64;
    let mut seg_range: Option<ByteRange> = None;
    let mut next_offset: u64 = 0;
    let mut key: Option<KeyRef> = None;

    for line in lines {
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_variant = Some(attributes(rest));
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let a = attributes(rest);
            let kind = match attr(&a, "TYPE") {
                Some("AUDIO") => MediaType::Audio,
                Some("SUBTITLES") => MediaType::Subtitles,
                Some("VIDEO") => MediaType::Video,
                _ => MediaType::ClosedCaptions,
            };
            master.renditions.push(Rendition {
                kind,
                group: attr(&a, "GROUP-ID").unwrap_or("").to_owned(),
                name: attr(&a, "NAME").unwrap_or("").to_owned(),
                language: attr(&a, "LANGUAGE").map(str::to_owned),
                uri: attr(&a, "URI").map(|u| resolve(base_url, u)),
                default: attr(&a, "DEFAULT") == Some("YES"),
            });
        } else if let Some(rest) = line.strip_prefix("#EXT-X-SESSION-KEY:") {
            let a = attributes(rest);
            if key_is_drm(&a) {
                master.drm = true;
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = rest.trim().parse().unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            seg_duration = rest
                .split(',')
                .next()
                .and_then(|d| d.trim().parse().ok())
                .unwrap_or(0.0);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            seg_range = parse_byterange(rest, next_offset);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let a = attributes(rest);
            if key_is_drm(&a) {
                media.drm = true;
            }
            key = match attr(&a, "METHOD") {
                Some("AES-128") => attr(&a, "URI").map(|u| KeyRef {
                    uri: resolve(base_url, u),
                    iv: attr(&a, "IV").and_then(parse_iv),
                }),
                _ => None,
            };
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let a = attributes(rest);
            if let Some(u) = attr(&a, "URI") {
                media.init = Some(SegmentRef {
                    url: resolve(base_url, u),
                    range: attr(&a, "BYTERANGE").and_then(|r| parse_byterange(r, 0)),
                    key: None,
                    seq: 0,
                });
            }
        } else if line == "#EXT-X-ENDLIST" {
            media.endlist = true;
        } else if line.starts_with('#') {
            // Other tags are not needed for downloading.
        } else if is_master {
            let a = pending_variant.take().unwrap_or_default();
            let resolution = attr(&a, "RESOLUTION").and_then(|r| {
                let (w, h) = r.split_once(['x', 'X'])?;
                Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
            });
            master.variants.push(Variant {
                uri: resolve(base_url, line),
                bandwidth: attr(&a, "AVERAGE-BANDWIDTH")
                    .or(attr(&a, "BANDWIDTH"))
                    .and_then(|b| b.parse().ok())
                    .unwrap_or(0),
                resolution,
                codecs: attr(&a, "CODECS").map(str::to_owned),
                audio_group: attr(&a, "AUDIO").map(str::to_owned),
                subtitles_group: attr(&a, "SUBTITLES").map(str::to_owned),
            });
        } else {
            if media.segments.len() >= super::dash::MAX_SEGMENTS {
                return Err("too many segments".into());
            }
            if let Some(r) = seg_range {
                next_offset = r.offset.saturating_add(r.length);
            }
            let mut k = key.clone();
            if let Some(k) = k.as_mut() {
                if k.iv.is_none() {
                    // Default IV: the media sequence number, big-endian.
                    let mut iv = [0u8; 16];
                    iv[8..].copy_from_slice(&seq.to_be_bytes());
                    k.iv = Some(iv);
                }
            }
            media.segments.push(SegmentRef {
                url: resolve(base_url, line),
                range: seg_range.take(),
                key: k,
                seq,
            });
            if seg_duration.is_finite() && seg_duration > 0.0 {
                media.duration += seg_duration;
            }
            seq = seq.wrapping_add(1);
        }
    }
    Ok(if is_master {
        Playlist::Master(master)
    } else {
        Playlist::Media(media)
    })
}

/// DRM: SAMPLE-AES (FairPlay, Widevine HLS) or any key format other than plain AES.
fn key_is_drm(a: &[(String, String)]) -> bool {
    let method = attr(a, "METHOD").unwrap_or("NONE");
    let format = attr(a, "KEYFORMAT").unwrap_or("identity");
    method.starts_with("SAMPLE-AES") || (method != "NONE" && format != "identity")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_values_are_rejected_not_panicking() {
        assert_eq!(parse_iv("0x000000000000000\u{e9}"), None);
        assert_eq!(parse_byterange("0", 5), None);
        assert_eq!(parse_byterange("18446744073709551615@2", 0), None);
    }

    const BASE: &str = "https://cdn.test/show/master.m3u8";

    #[test]
    fn attribute_lists_with_quotes() {
        let a = attributes(
            r#"BANDWIDTH=5000000,CODECS="avc1.640028,mp4a.40.2",RESOLUTION=1920x1080,AUDIO="aud""#,
        );
        assert_eq!(attr(&a, "CODECS"), Some("avc1.640028,mp4a.40.2"));
        assert_eq!(attr(&a, "RESOLUTION"), Some("1920x1080"));
        assert_eq!(attr(&a, "AUDIO"), Some("aud"));
    }

    #[test]
    fn master_playlist() {
        let text = "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"audio/en.m3u8\"\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Deutsch\",LANGUAGE=\"de\",URI=\"subs/de.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\",AUDIO=\"aud\",SUBTITLES=\"subs\"\n\
low/index.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=6000000,AVERAGE-BANDWIDTH=5000000,RESOLUTION=1920x1080,AUDIO=\"aud\"\n\
https://other.test/hi/index.m3u8\n";
        let Playlist::Master(m) = parse(text, BASE).unwrap() else {
            panic!()
        };
        assert_eq!(m.variants.len(), 2);
        assert_eq!(m.variants[0].uri, "https://cdn.test/show/low/index.m3u8");
        assert_eq!(m.variants[0].resolution, Some((640, 360)));
        assert_eq!(
            m.variants[1].bandwidth, 5_000_000,
            "AVERAGE-BANDWIDTH preferred"
        );
        assert_eq!(m.variants[1].uri, "https://other.test/hi/index.m3u8");
        assert_eq!(m.renditions.len(), 2);
        assert_eq!(
            m.renditions[0].uri.as_deref(),
            Some("https://cdn.test/show/audio/en.m3u8")
        );
        assert!(m.renditions[0].default);
        assert_eq!(m.renditions[1].kind, MediaType::Subtitles);
        assert!(!m.drm);
    }

    #[test]
    fn media_playlist_with_aes_byterange_and_map() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:7\n\
#EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.test/k1\"\n\
#EXTINF:6.0,\nseg7.m4s\n\
#EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0x0102\n\
#EXTINF:5.5,\n#EXT-X-BYTERANGE:1000@2000\nall.m4s\n\
#EXT-X-KEY:METHOD=NONE\n\
#EXTINF:4.0,\n#EXT-X-BYTERANGE:500\nall.m4s\n\
#EXT-X-ENDLIST\n";
        let Playlist::Media(m) = parse(text, "https://cdn.test/v/index.m3u8").unwrap() else {
            panic!()
        };
        assert!(m.endlist && !m.drm);
        assert_eq!(m.segments.len(), 3);
        assert_eq!(
            m.init.as_ref().unwrap().range,
            Some(ByteRange {
                offset: 0,
                length: 720
            })
        );
        let k1 = m.segments[0].key.as_ref().unwrap();
        assert_eq!(k1.uri, "https://keys.test/k1");
        assert_eq!(k1.iv.unwrap()[15], 7, "default IV = media sequence");
        assert_eq!(m.segments[0].seq, 7);
        let k2 = m.segments[1].key.as_ref().unwrap();
        assert_eq!(k2.uri, "https://cdn.test/v/k2");
        assert_eq!(&k2.iv.unwrap()[14..], &[1, 2]);
        assert_eq!(
            m.segments[1].range,
            Some(ByteRange {
                offset: 2000,
                length: 1000
            })
        );
        assert_eq!(
            m.segments[2].range,
            Some(ByteRange {
                offset: 3000,
                length: 500
            }),
            "offset continues"
        );
        assert!(m.segments[2].key.is_none());
        assert!((m.duration - 15.5).abs() < 1e-9);
    }

    #[test]
    fn drm_and_live_detection() {
        let fairplay = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\",KEYFORMAT=\"com.apple.streamingkeydelivery\"\n#EXTINF:6,\na.ts\n#EXT-X-ENDLIST\n";
        let Playlist::Media(m) = parse(fairplay, BASE).unwrap() else {
            panic!()
        };
        assert!(m.drm);
        let widevine = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:x\",KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"\n#EXTINF:6,\na.ts\n";
        let Playlist::Media(m) = parse(widevine, BASE).unwrap() else {
            panic!()
        };
        assert!(m.drm && !m.endlist, "DRM and live");
        let session = "#EXTM3U\n#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://k\"\n#EXT-X-STREAM-INF:BANDWIDTH=1\nv.m3u8\n";
        let Playlist::Master(m) = parse(session, BASE).unwrap() else {
            panic!()
        };
        assert!(m.drm);
        assert!(parse("<html>", BASE).is_err());
    }
}
