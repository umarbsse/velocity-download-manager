//! Video pages (YouTube and other sites) described by yt-dlp's `--dump-json`
//! output: qualities for the user to choose from, and a download plan for the
//! chosen formats that the normal media runner downloads (parallel ranged
//! segments, then FFmpeg merging).
//!
//! The JSON comes from another program reading untrusted pages, so it is
//! parsed defensively: unknown or malformed fields are skipped, sizes and
//! counts are bounded, only http(s) addresses are used, and formats marked as
//! DRM-protected are never offered.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::plan::{self, Fetch, MediaInfo, MediaSelection, RenditionInfo, VariantInfo};
use super::{ByteRange, MediaPlan, SegmentRef, TrackKind, TrackPlan};
use crate::error::DownloadError;

/// Largest JSON accepted from yt-dlp.
pub const MAX_JSON_BYTES: usize = 64 * 1024 * 1024;
const MAX_FORMATS: usize = 2000;
const MAX_URL: usize = 64 * 1024;
const MAX_FRAGMENTS: usize = 200_000;
const MAX_HEADERS: usize = 32;
/// Largest range request, unless yt-dlp suggests another chunk size.
const DEFAULT_CHUNK: u64 = 4 * 1024 * 1024;

/// Pieces small enough that every connection has work, also for short videos.
fn piece_size(size: u64, suggested: Option<u64>) -> u64 {
    let piece = (size / 32).clamp(1024 * 1024, DEFAULT_CHUNK);
    suggested.map_or(piece, |s| piece.min(s))
}
const UNKNOWN_CODEC: &str = "unknown";

/// Extra request headers a site's streams need.
pub type Headers = Vec<(String, String)>;
/// A plan, where it came from, and the headers its requests need.
pub type SitePlan = (MediaPlan, SiteSource, Headers);
/// A refreshed plan, which tracks keep their progress, and the headers.
pub type RefreshedPlan = (MediaPlan, Vec<bool>, Headers);

/// Where a site download came from, kept with the plan so expired addresses
/// can be read again from the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteSource {
    pub page_url: String,
    /// yt-dlp format ids of the tracks, in plan order (subtitles: `sub:<lang>`).
    pub formats: Vec<String>,
    /// Unix time the addresses were read.
    pub resolved_at: i64,
    /// Refreshes in a row that did not help (stops endless retries).
    #[serde(default)]
    pub refresh_failures: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Protocol {
    Http,
    Hls,
    DashFragments,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fragment {
    pub url: String,
    pub length: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SiteFormat {
    pub id: String,
    pub ext: String,
    pub protocol: Protocol,
    pub url: String,
    pub fragments: Vec<Fragment>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    /// kbit/s.
    pub tbr: Option<f64>,
    pub abr: Option<f64>,
    /// Exact size in bytes (not yt-dlp's estimate).
    pub filesize: Option<u64>,
    pub language: Option<String>,
    pub language_preference: i64,
    pub note: Option<String>,
    pub headers: Vec<(String, String)>,
    pub chunk: Option<u64>,
}

impl SiteFormat {
    /// A plain file, downloaded in ranges.
    pub fn is_file(&self) -> bool {
        self.protocol == Protocol::Http
    }

    pub fn has_video(&self) -> bool {
        self.vcodec.is_some()
    }
    pub fn has_audio(&self) -> bool {
        self.acodec.is_some()
    }
    /// Dynamic-range-compressed audio (YouTube `-drc`): offered, never preferred.
    fn is_drc(&self) -> bool {
        self.id.ends_with("-drc")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SiteSubtitle {
    pub language: String,
    pub name: Option<String>,
    pub url: String,
}

/// A video page as yt-dlp describes it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SiteMedia {
    pub title: Option<String>,
    pub extractor: Option<String>,
    pub duration: Option<f64>,
    pub live: bool,
    /// Every format was DRM-protected (nothing can be offered).
    pub drm: bool,
    pub formats: Vec<SiteFormat>,
    pub subtitles: Vec<SiteSubtitle>,
    /// Only a list of qualities (read from the open page by the browser
    /// extension); the streams' addresses still have to be read.
    pub listing: bool,
}

fn http_url(v: Option<&Value>) -> Option<String> {
    let s = v?.as_str()?.trim();
    let lower = s.get(..8)?.to_ascii_lowercase();
    if s.len() > MAX_URL || !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return None;
    }
    Some(s.to_owned())
}

fn text(v: Option<&Value>, max: usize) -> Option<String> {
    let s = v?.as_str()?.trim();
    (!s.is_empty() && s.len() <= max).then(|| s.to_owned())
}

fn codec(v: Option<&Value>) -> Option<String> {
    text(v, 200).filter(|c| c != "none")
}

fn num_u32(v: Option<&Value>) -> Option<u32> {
    v?.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
}

fn num_f64(v: Option<&Value>) -> Option<f64> {
    v?.as_f64().filter(|n| n.is_finite() && *n > 0.0)
}

fn headers(v: Option<&Value>) -> Vec<(String, String)> {
    let Some(map) = v.and_then(Value::as_object) else {
        return Vec::new();
    };
    map.iter()
        .filter_map(|(k, v)| {
            let v = v.as_str()?;
            // Header names are tokens; values must not break the request.
            let name_ok = !k.is_empty()
                && k.len() <= 100
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            let value_ok =
                v.len() <= 4096 && !v.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0);
            (name_ok && value_ok).then(|| (k.clone(), v.to_owned()))
        })
        .take(MAX_HEADERS)
        .collect()
}

/// `Cookie` header from yt-dlp's `cookies` text (`a=1; Domain=.v.test; Path=/; b="2"; …`):
/// some video servers answer only with the cookies the page set.
fn cookies(v: Option<&Value>) -> Option<(String, String)> {
    let text = v?.as_str().filter(|t| t.len() <= 16_384)?;
    let attribute = |n: &str| {
        [
            "domain", "path", "expires", "max-age", "samesite", "version", "comment",
        ]
        .iter()
        .any(|a| n.eq_ignore_ascii_case(a))
    };
    let list: Vec<String> = text
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .filter(|(n, v)| {
            !n.is_empty() && !attribute(n) && !n.chars().chain(v.chars()).any(|c| c.is_control())
        })
        .map(|(n, v)| format!("{n}={}", v.trim_matches('"')))
        .collect();
    (!list.is_empty()).then(|| ("Cookie".to_owned(), list.join("; ")))
}

fn format_from(f: &Value) -> Option<SiteFormat> {
    if f.get("has_drm").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = text(f.get("format_id"), 100)?;
    let protocol = match f.get("protocol").and_then(Value::as_str).unwrap_or("https") {
        "https" | "http" => Protocol::Http,
        "m3u8_native" | "m3u8" => Protocol::Hls,
        "http_dash_segments" => Protocol::DashFragments,
        _ => return None, // rtmp, f4m, mhtml storyboards, websockets, …
    };
    let mut fragments = Vec::new();
    let url = match protocol {
        Protocol::DashFragments => {
            let base = http_url(f.get("fragment_base_url"));
            let list = f.get("fragments")?.as_array()?;
            if list.is_empty() || list.len() > MAX_FRAGMENTS {
                return None;
            }
            for fr in list {
                let url = match (
                    http_url(fr.get("url")),
                    fr.get("path").and_then(Value::as_str),
                ) {
                    (Some(u), _) => u,
                    (None, Some(p)) => {
                        let u = super::resolve(base.as_deref()?, p);
                        http_url(Some(&Value::String(u)))?
                    }
                    _ => return None,
                };
                fragments.push(Fragment {
                    url,
                    length: fr.get("filesize").and_then(Value::as_u64),
                });
            }
            base.or_else(|| http_url(f.get("url"))).unwrap_or_default()
        }
        _ => http_url(f.get("url"))?,
    };
    let mut vcodec = codec(f.get("vcodec"));
    let mut acodec = codec(f.get("acodec"));
    // Images (storyboards) and formats yt-dlp knows nothing about.
    if vcodec.is_none() && acodec.is_none() {
        let v = f.get("video_ext").and_then(Value::as_str).unwrap_or("none");
        let a = f.get("audio_ext").and_then(Value::as_str).unwrap_or("none");
        if v == "none" && a == "none" {
            return None;
        }
        // Codecs not told (Facebook's SD and HD files): "none" means the track
        // is missing, nothing means unknown. A video file has both.
        let told_none = |k: &str| f.get(k).and_then(Value::as_str) == Some("none");
        if v != "none" && !told_none("vcodec") {
            vcodec = Some(UNKNOWN_CODEC.into());
        }
        if !told_none("acodec") {
            acodec = Some(UNKNOWN_CODEC.into());
        }
    }
    let ext = text(f.get("ext"), 10)
        .filter(|e| e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "mp4".into())
        .to_ascii_lowercase();
    Some(SiteFormat {
        id,
        ext,
        protocol,
        url,
        fragments,
        vcodec,
        acodec,
        width: num_u32(f.get("width")),
        height: num_u32(f.get("height")),
        fps: num_f64(f.get("fps")),
        tbr: num_f64(f.get("tbr")),
        abr: num_f64(f.get("abr")),
        filesize: f.get("filesize").and_then(Value::as_u64).filter(|&n| n > 0),
        language: text(f.get("language"), 50),
        language_preference: f
            .get("language_preference")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(-1000, 1000),
        note: text(f.get("format_note"), 200),
        headers: {
            let mut h = headers(f.get("http_headers"));
            h.extend(cookies(f.get("cookies")));
            h
        },
        chunk: f
            .get("downloader_options")
            .and_then(|o| o.get("http_chunk_size"))
            .and_then(Value::as_u64)
            .filter(|&n| (64 * 1024..=256 * 1024 * 1024).contains(&n)),
    })
}

/// Parse `yt-dlp -J` output for one video.
pub fn parse(json: &str) -> Result<SiteMedia, String> {
    if json.len() > MAX_JSON_BYTES {
        return Err("yt-dlp answer is too large".into());
    }
    let mut v: Value =
        serde_json::from_str(json).map_err(|e| format!("yt-dlp answer is not JSON: {e}"))?;
    if v.get("_type").and_then(Value::as_str) == Some("playlist") {
        // A post or an article with several videos: its first one.
        v = v
            .get_mut("entries")
            .and_then(Value::as_array_mut)
            .and_then(|l| {
                l.iter_mut()
                    .find(|e| e.get("formats").is_some_and(Value::is_array))
            })
            .map(Value::take)
            .ok_or("this address is a playlist: open one of its videos")?;
    }
    let raw = v.get("formats").and_then(Value::as_array);
    let mut formats = Vec::new();
    let mut drm_seen = false;
    match raw {
        Some(list) => {
            for f in list.iter().take(MAX_FORMATS) {
                if f.get("has_drm").and_then(Value::as_bool) == Some(true) {
                    drm_seen = true;
                }
                if let Some(sf) = format_from(f) {
                    formats.push(sf);
                }
            }
        }
        // A page with one file: yt-dlp puts the format at the top level.
        None => formats.extend(format_from(&v)),
    }
    let mut subtitles = Vec::new();
    if let Some(map) = v.get("subtitles").and_then(Value::as_object) {
        for (lang, list) in map.iter().take(200) {
            if lang == "live_chat" || lang.len() > 50 {
                continue;
            }
            let Some(entry) = list.as_array().and_then(|l| {
                l.iter()
                    .find(|e| e.get("ext").and_then(Value::as_str) == Some("vtt"))
            }) else {
                continue;
            };
            if let Some(url) = http_url(entry.get("url")) {
                subtitles.push(SiteSubtitle {
                    language: lang.clone(),
                    name: text(entry.get("name"), 100),
                    url,
                });
            }
        }
    }
    let live = v.get("is_live").and_then(Value::as_bool) == Some(true)
        || v.get("live_status").and_then(Value::as_str) == Some("is_upcoming");
    Ok(SiteMedia {
        title: text(v.get("title"), 1000),
        extractor: text(v.get("extractor_key").or(v.get("extractor")), 100),
        duration: num_f64(v.get("duration")),
        live,
        drm: formats.is_empty() && drm_seen,
        formats,
        subtitles,
        listing: v.get("listing").and_then(Value::as_bool) == Some(true),
    })
}

/// The format of `m` that matches the quality `id` picked from a page's own
/// list: the same id, else the best one of that height (else the next lower).
pub fn matching_quality(
    listing: &SiteMedia,
    m: &SiteMedia,
    id: &str,
    container: &str,
) -> Option<String> {
    if m.formats.iter().any(|f| f.id == id && f.has_video()) {
        return Some(id.to_owned());
    }
    let wanted = listing.formats.iter().find(|f| f.id == id)?;
    let offered = offered_videos(m, container);
    let fps = |f: &SiteFormat| f.fps.map(|r| r.round() as u32);
    offered
        .iter()
        .find(|f| f.height == wanted.height && fps(f) == fps(wanted))
        .or_else(|| offered.iter().find(|f| f.height <= wanted.height))
        .or_else(|| offered.last())
        .map(|f| f.id.clone())
}

/// Container family a codec fits into without conversion.
fn fits(f: &SiteFormat, container: &str) -> bool {
    let c = |x: &Option<String>| x.as_deref().unwrap_or("").to_ascii_lowercase();
    let (v, a) = (c(&f.vcodec), c(&f.acodec));
    if v == UNKNOWN_CODEC || a == UNKNOWN_CODEC {
        return f.ext == container || container == "mkv";
    }
    match container {
        "webm" => {
            (v.is_empty() || v.starts_with("vp") || v.starts_with("av01"))
                && (a.is_empty() || a.starts_with("opus") || a.starts_with("vorbis"))
        }
        "mp4" | "m4a" => {
            (v.is_empty()
                || v.starts_with("avc")
                || v.starts_with("av01")
                || v.starts_with("hev")
                || v.starts_with("hvc"))
                && (a.is_empty()
                    || a.starts_with("mp4a")
                    || a.starts_with("aac")
                    || a.starts_with("mp3"))
        }
        _ => true, // mkv, ts, mp3: anything (converted if needed)
    }
}

/// Height, then a codec the container holds, then frame rate, then a direct
/// file with a known size (exact progress, ranged pieces), then bit rate.
/// In MP4, H.264 comes before AV1: every player shows it.
fn video_rank(f: &SiteFormat, container: &str) -> (u32, u8, u64, bool, u64) {
    let h264 = f.vcodec.as_deref().is_some_and(|c| c.starts_with("avc"));
    let codec = match fits(f, container) {
        true if h264 && container == "mp4" => 2,
        fits => u8::from(fits),
    };
    (
        f.height.unwrap_or(0),
        codec,
        f.fps.unwrap_or(0.0) as u64,
        f.protocol == Protocol::Http && f.filesize.is_some(),
        f.tbr.unwrap_or(0.0) as u64,
    )
}

fn audio_rank(f: &SiteFormat, container: &str) -> (i64, bool, bool, u64) {
    (
        f.language_preference,
        !f.is_drc(),
        fits(f, container),
        f.abr.or(f.tbr).unwrap_or(0.0) as u64,
    )
}

fn best_audio<'a>(m: &'a SiteMedia, container: &str) -> Option<&'a SiteFormat> {
    m.formats
        .iter()
        .filter(|f| f.has_audio() && !f.has_video())
        .max_by_key(|f| audio_rank(f, container))
}

/// The name sites give a picture size: upright videos by their shorter side,
/// wide films by the 16:9 picture they fit in (1920×804 is "1080p").
fn quality_of(width: Option<u32>, height: u32) -> u32 {
    let Some(w) = width.filter(|w| *w > 0) else {
        return height;
    };
    let (short, long) = (w.min(height), w.max(height));
    let full = short.max((u64::from(long) * 9 / 16) as u32);
    [144, 240, 360, 480, 720, 1080, 1440, 2160, 4320]
        .into_iter()
        .find(|q| full.abs_diff(*q) * 100 <= q * 8)
        .unwrap_or(short)
}

fn quality_label(f: &SiteFormat) -> String {
    let mut s = match f.height {
        Some(h) => format!("{}p", quality_of(f.width, h)),
        None if matches!(f.id.as_str(), "sd" | "hd") => f.id.to_uppercase(),
        None => f.note.clone().unwrap_or_else(|| f.id.clone()),
    };
    if let Some(fps) = f.fps.filter(|&r| r > 30.5) {
        s.push_str(&format!("{}", fps.round() as u32));
    }
    s
}

/// The video formats the user can choose from: per height and frame rate the
/// best one for `container`, highest first.
fn offered_videos<'a>(m: &'a SiteMedia, container: &str) -> Vec<&'a SiteFormat> {
    let mut best: Vec<&SiteFormat> = Vec::new();
    // Formats of unknown height are only the same when their ids are.
    let key = |f: &SiteFormat| {
        (
            f.height,
            f.fps.map(|r| r.round() as u32),
            f.height.is_none().then(|| f.id.clone()),
        )
    };
    // Files without a size ("mobile", "lowest") repeat the qualities that have one.
    let sized = m
        .formats
        .iter()
        .any(|f| f.has_video() && f.height.is_some());
    for f in m
        .formats
        .iter()
        .filter(|f| f.has_video() && (f.height.is_some() || !sized))
    {
        match best.iter_mut().find(|b| key(b) == key(f)) {
            Some(b) => {
                if video_rank(f, container) > video_rank(b, container) {
                    *b = f;
                }
            }
            None => best.push(f),
        }
    }
    // yt-dlp lists the better format last: that decides between equal ranks.
    best.reverse();
    best.sort_by_key(|f| std::cmp::Reverse(video_rank(f, container)));
    best
}

/// What the page offers, for the quality menu.
pub fn info(m: &SiteMedia, container: &str) -> MediaInfo {
    let container = if container.is_empty() {
        "mp4"
    } else {
        container
    };
    let audio = best_audio(m, container);
    let variants = offered_videos(m, container)
        .into_iter()
        .map(|f| {
            let with_audio = if f.has_audio() { None } else { audio };
            VariantInfo {
                id: f.id.clone(),
                label: quality_label(f),
                width: f.width,
                height: f.height,
                bandwidth: (f.tbr.unwrap_or(0.0) * 1000.0) as u64,
                codecs: f.vcodec.clone(),
                size: match (f.filesize, with_audio.map(|a| a.filesize)) {
                    (Some(v), None) => Some(v),
                    (Some(v), Some(Some(a))) => Some(v + a),
                    _ => None,
                },
            }
        })
        .collect();
    // One audio track per language (the best of each), the original first.
    let mut langs: Vec<&SiteFormat> = Vec::new();
    for f in m.formats.iter().filter(|f| f.has_audio() && !f.has_video()) {
        match langs.iter_mut().find(|b| b.language == f.language) {
            Some(b) => {
                if audio_rank(f, container) > audio_rank(b, container) {
                    *b = f;
                }
            }
            None => langs.push(f),
        }
    }
    langs.sort_by_key(|f| std::cmp::Reverse(audio_rank(f, container)));
    let audio = langs
        .into_iter()
        .map(|f| RenditionInfo {
            id: f.id.clone(),
            label: {
                let kbps = f
                    .abr
                    .or(f.tbr)
                    .map(|r| format!(" · {} kbit/s", r.round() as u64))
                    .unwrap_or_default();
                match (&f.language, &f.note) {
                    (Some(l), Some(n)) => format!("{l} ({n}){kbps}"),
                    (Some(l), None) => format!("{l}{kbps}"),
                    (None, Some(n)) => format!("{n}{kbps}"),
                    (None, None) => format!("{}{kbps}", f.ext),
                }
            },
            language: f.language.clone(),
        })
        .collect();
    let subtitles = m
        .subtitles
        .iter()
        .map(|s| RenditionInfo {
            id: format!("sub:{}", s.language),
            label: s.name.clone().unwrap_or_else(|| s.language.clone()),
            language: Some(s.language.clone()),
        })
        .collect();
    MediaInfo {
        kind: "site".into(),
        title: m.title.clone(),
        site: m.extractor.clone(),
        drm: m.drm,
        live: m.live,
        duration: m.duration,
        variants,
        audio,
        subtitles,
        ffmpeg_available: false,
    }
}

fn track(f: &dyn Fetch, fmt: &SiteFormat, kind: TrackKind) -> Result<TrackPlan, DownloadError> {
    let label = quality_label(fmt);
    let language = fmt.language.clone();
    match fmt.protocol {
        Protocol::Http => {
            // Pieces need the size: ask the server when the page did not tell it.
            let segments = match fmt.filesize.or_else(|| f.size(&fmt.url)) {
                Some(size) => {
                    let chunk = piece_size(size, fmt.chunk);
                    let mut v = Vec::new();
                    let mut offset = 0;
                    while offset < size {
                        let length = chunk.min(size - offset);
                        v.push(SegmentRef {
                            url: fmt.url.clone(),
                            range: Some(ByteRange { offset, length }),
                            key: None,
                            seq: v.len() as u64,
                        });
                        offset += length;
                    }
                    v
                }
                // Size unknown: one request for the whole file.
                None => vec![SegmentRef::plain(fmt.url.clone())],
            };
            Ok(TrackPlan {
                kind,
                label,
                language,
                init: None,
                segments,
                ext: fmt.ext.clone(),
            })
        }
        Protocol::DashFragments => Ok(TrackPlan {
            kind,
            label,
            language,
            init: None,
            segments: fmt
                .fragments
                .iter()
                .enumerate()
                .map(|(i, fr)| SegmentRef {
                    url: fr.url.clone(),
                    range: None,
                    key: None,
                    seq: i as u64,
                })
                .collect(),
            ext: fmt.ext.clone(),
        }),
        Protocol::Hls => {
            let mut t = plan::hls_track(f, &fmt.url, kind, label, language)?;
            if kind == TrackKind::Audio && t.ext == "mp4" {
                t.ext = "m4a".into();
            }
            Ok(t)
        }
    }
}

/// The formats a selection resolves to: (video, audio). Errors in words for the user.
pub fn choose<'a>(
    m: &'a SiteMedia,
    sel: &MediaSelection,
    container: &str,
) -> Result<(Option<&'a SiteFormat>, Option<&'a SiteFormat>), DownloadError> {
    if m.drm {
        return Err(DownloadError::DrmProtected);
    }
    if m.live {
        return Err(DownloadError::LiveStream);
    }
    let by_id = |id: &str| m.formats.iter().find(|f| f.id == id);
    let audio = match sel.audio.as_deref().filter(|a| !a.is_empty()) {
        Some(id) => Some(by_id(id).filter(|f| f.has_audio()).ok_or_else(|| {
            DownloadError::Invalid(format!("audio track {id} is no longer offered"))
        })?),
        None => None,
    };
    if sel.audio_only {
        let a = audio
            .or_else(|| best_audio(m, container))
            // A page with only combined formats: take the smallest one's sound.
            .or_else(|| {
                m.formats
                    .iter()
                    .filter(|f| f.has_audio())
                    .min_by_key(|f| f.height)
            })
            .ok_or_else(|| DownloadError::Invalid("this video has no sound track".into()))?;
        return Ok((None, Some(a)));
    }
    let video = match sel.video.as_deref().filter(|v| !v.is_empty()) {
        Some(id) => by_id(id)
            .filter(|f| f.has_video())
            .ok_or_else(|| DownloadError::Invalid(format!("quality {id} is no longer offered")))?,
        None => match offered_videos(m, container).first() {
            Some(f) => f,
            // Audio-only pages (podcasts, music): download the sound.
            None => {
                return best_audio(m, container)
                    .map(|a| (None, Some(a)))
                    .ok_or_else(|| {
                        DownloadError::Invalid("no downloadable video found on this page".into())
                    })
            }
        },
    };
    let audio = match audio {
        Some(a) => Some(a),
        None if video.has_audio() => None,
        None => best_audio(m, container),
    };
    Ok((Some(video), audio))
}

/// The download plan for a selection, and the source to refresh it from.
pub fn site_plan(
    f: &dyn Fetch,
    m: &SiteMedia,
    page_url: &str,
    sel: &MediaSelection,
    now: i64,
) -> Result<SitePlan, DownloadError> {
    let container = if sel.container.is_empty() {
        if sel.audio_only {
            "m4a"
        } else {
            "mp4"
        }
    } else {
        sel.container.as_str()
    }
    .to_owned();
    let (video, audio) = choose(m, sel, &container)?;
    let mut tracks = Vec::new();
    let mut ids = Vec::new();
    let mut headers = Vec::new();
    if let Some(v) = video {
        tracks.push(track(f, v, TrackKind::Video)?);
        ids.push(v.id.clone());
        headers = v.headers.clone();
    }
    if let Some(a) = audio {
        tracks.push(track(f, a, TrackKind::Audio)?);
        ids.push(a.id.clone());
        if headers.is_empty() {
            headers = a.headers.clone();
        }
    }
    if !sel.audio_only {
        for lang in sel.subtitles.iter().filter_map(|s| s.strip_prefix("sub:")) {
            if let Some(s) = m.subtitles.iter().find(|s| s.language == lang) {
                tracks.push(TrackPlan {
                    kind: TrackKind::Subtitle,
                    label: s.name.clone().unwrap_or_else(|| s.language.clone()),
                    language: Some(s.language.clone()),
                    init: None,
                    segments: vec![SegmentRef::plain(s.url.clone())],
                    ext: "vtt".into(),
                });
                ids.push(format!("sub:{}", s.language));
            }
        }
    }
    let plan = MediaPlan {
        tracks,
        container,
        duration: m.duration,
    };
    let source = SiteSource {
        page_url: page_url.to_owned(),
        formats: ids,
        resolved_at: now,
        refresh_failures: 0,
    };
    Ok((plan, source, headers))
}

/// Rebuild `old` with fresh addresses for the same formats. Track progress is
/// kept only where the new track has exactly the same pieces (same count and
/// byte ranges); a track whose file changed starts again, so data of two
/// different files is never combined.
pub fn refreshed_plan(
    f: &dyn Fetch,
    m: &SiteMedia,
    old: &MediaPlan,
    source: &SiteSource,
    now: i64,
) -> Result<RefreshedPlan, DownloadError> {
    let mut tracks = Vec::new();
    let mut keep = Vec::new();
    let mut headers = Vec::new();
    for (old_track, id) in old.tracks.iter().zip(&source.formats) {
        let new_track = if let Some(lang) = id.strip_prefix("sub:") {
            let s = m
                .subtitles
                .iter()
                .find(|s| s.language == lang)
                .ok_or_else(|| {
                    DownloadError::Invalid(format!("subtitles {lang} are no longer offered"))
                })?;
            TrackPlan {
                segments: vec![SegmentRef::plain(s.url.clone())],
                ..old_track.clone()
            }
        } else {
            let fmt = m.formats.iter().find(|x| &x.id == id).ok_or_else(|| {
                DownloadError::Invalid(format!("format {id} is no longer offered by the site"))
            })?;
            if headers.is_empty() {
                headers = fmt.headers.clone();
            }
            let mut t = track(f, fmt, old_track.kind)?;
            t.ext = old_track.ext.clone();
            t
        };
        let same = new_track.segments.len() == old_track.segments.len()
            && new_track.init.is_some() == old_track.init.is_some()
            && new_track
                .segments
                .iter()
                .zip(&old_track.segments)
                .all(|(a, b)| a.range == b.range);
        keep.push(same);
        tracks.push(new_track);
    }
    let _ = now;
    Ok((
        MediaPlan {
            tracks,
            container: old.container.clone(),
            duration: old.duration,
        },
        keep,
        headers,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoFetch;
    impl Fetch for NoFetch {
        fn fetch(&self, url: &str) -> Result<(String, String), DownloadError> {
            Err(DownloadError::Invalid(format!("unexpected fetch {url}")))
        }
    }

    fn sample() -> String {
        serde_json::json!({
            "title": "Me at the zoo",
            "extractor_key": "Youtube",
            "duration": 19,
            "subtitles": {"en": [{"ext": "json3", "url": "https://v.test/s.json"}, {"ext": "vtt", "url": "https://v.test/s.vtt", "name": "English"}]},
            "formats": [
                {"format_id": "sb0", "protocol": "mhtml", "url": "https://v.test/sb", "vcodec": "none", "acodec": "none"},
                {"format_id": "140", "ext": "m4a", "protocol": "https", "url": "https://v.test/140", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129.8, "filesize": 309288, "language": "en", "language_preference": 10, "downloader_options": {"http_chunk_size": 100000}},
                {"format_id": "140-drc", "ext": "m4a", "protocol": "https", "url": "https://v.test/140d", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 130.0, "filesize": 309197, "language": "en", "language_preference": 10},
                {"format_id": "251", "ext": "webm", "protocol": "https", "url": "https://v.test/251", "vcodec": "none", "acodec": "opus", "abr": 106.0, "filesize": 252182, "language": "en", "language_preference": 10},
                {"format_id": "134", "ext": "mp4", "protocol": "https", "url": "https://v.test/134", "vcodec": "avc1.4D400C", "acodec": "none", "height": 240, "width": 320, "fps": 15, "tbr": 136.2, "filesize": 322379,
                 "http_headers": {"User-Agent": "UA/1", "Bad\r\nName": "x", "Accept": "a\r\nInjected: 1"}},
                {"format_id": "242", "ext": "webm", "protocol": "https", "url": "https://v.test/242", "vcodec": "vp9", "acodec": "none", "height": 240, "fps": 15, "tbr": 123.8, "filesize": 293080},
                {"format_id": "160", "ext": "mp4", "protocol": "https", "url": "https://v.test/160", "vcodec": "avc1.4D400B", "acodec": "none", "height": 144, "fps": 15, "tbr": 82.5},
                {"format_id": "230", "ext": "mp4", "protocol": "m3u8_native", "url": "https://v.test/230.m3u8", "vcodec": "avc1.4D400C", "acodec": "none", "height": 240, "fps": 15, "tbr": 295.0},
                {"format_id": "999", "ext": "mp4", "protocol": "https", "url": "https://v.test/999", "vcodec": "avc1", "acodec": "none", "height": 2160, "has_drm": true},
                {"format_id": "bad", "protocol": "https", "url": "file:///C:/Windows/win.ini", "vcodec": "avc1", "height": 1080}
            ]
        })
        .to_string()
    }

    #[test]
    fn several_videos_and_cookies() {
        let m = parse(
            r#"{"_type":"playlist","entries":[{"title":"none"},{"title":"first","formats":[
              {"format_id":"1","url":"https://v.test/a.mp4","ext":"mp4","vcodec":"h264","acodec":"aac",
               "cookies":"tt=\"abc\"; Domain=.v.test; Path=/; Secure; Expires=99; id=5; Domain=.v.test"}]}]}"#,
        )
        .unwrap();
        assert_eq!(m.title.as_deref(), Some("first"));
        assert!(m.formats[0]
            .headers
            .contains(&("Cookie".into(), "tt=abc; id=5".into())));
        assert!(parse(r#"{"_type":"playlist","entries":[]}"#).is_err());
        assert_eq!(cookies(Some(&serde_json::json!("a=1\nX: 2"))), None);
    }

    #[test]
    fn parses_and_filters_formats() {
        let m = parse(&sample()).unwrap();
        let ids: Vec<&str> = m.formats.iter().map(|f| f.id.as_str()).collect();
        // Storyboards, DRM formats and non-http addresses are dropped.
        assert_eq!(ids, ["140", "140-drc", "251", "134", "242", "160", "230"]);
        assert!(!m.drm && !m.live);
        assert_eq!(m.subtitles.len(), 1);
        let h = &m.formats.iter().find(|f| f.id == "134").unwrap().headers;
        assert_eq!(h, &vec![("User-Agent".to_string(), "UA/1".to_string())]);
    }

    #[test]
    fn menu_offers_one_quality_per_height_with_audio_size() {
        let m = parse(&sample()).unwrap();
        let i = info(&m, "mp4");
        assert_eq!(i.kind, "site");
        assert_eq!(i.title.as_deref(), Some("Me at the zoo"));
        let v: Vec<(&str, &str)> = i
            .variants
            .iter()
            .map(|v| (v.id.as_str(), v.label.as_str()))
            .collect();
        assert_eq!(v, [("134", "240p"), ("160", "144p")]);
        assert_eq!(i.variants[0].size, Some(322379 + 309288));
        assert_eq!(i.variants[1].size, None);
        // WebM prefers VP9 and Opus.
        assert_eq!(info(&m, "webm").variants[0].id, "242");
        assert_eq!(i.audio[0].id, "140");
        assert_eq!(i.subtitles[0].id, "sub:en");
    }

    #[test]
    fn plan_uses_ranged_pieces_and_keeps_headers() {
        let m = parse(&sample()).unwrap();
        let sel = MediaSelection {
            subtitles: vec!["sub:en".into()],
            ..Default::default()
        };
        let (plan, src, headers) =
            site_plan(&NoFetch, &m, "https://page.test/v", &sel, 100).unwrap();
        assert_eq!(src.formats, ["134", "140", "sub:en"]);
        assert_eq!(plan.tracks.len(), 3);
        let v = &plan.tracks[0];
        assert_eq!(v.segments.len(), 1); // 322379 bytes < 10 MiB
        assert_eq!(
            v.segments[0].range,
            Some(ByteRange {
                offset: 0,
                length: 322379
            })
        );
        // The audio format asks for 100000-byte pieces.
        let a = &plan.tracks[1];
        assert_eq!(a.segments.len(), 4);
        assert_eq!(
            a.segments[3].range,
            Some(ByteRange {
                offset: 300000,
                length: 9288
            })
        );
        assert_eq!(headers[0].0, "User-Agent");

        let audio = MediaSelection {
            audio_only: true,
            ..Default::default()
        };
        let (plan, src, _) = site_plan(&NoFetch, &m, "https://page.test/v", &audio, 100).unwrap();
        assert_eq!(
            (plan.container.as_str(), src.formats.as_slice()),
            ("m4a", &["140".to_string()][..])
        );

        let gone = MediaSelection {
            video: Some("nope".into()),
            ..Default::default()
        };
        assert!(site_plan(&NoFetch, &m, "https://page.test/v", &gone, 100).is_err());
    }

    #[test]
    fn refresh_keeps_progress_only_for_identical_tracks() {
        let m = parse(&sample()).unwrap();
        let (plan, src, _) = site_plan(
            &NoFetch,
            &m,
            "https://p.test/",
            &MediaSelection::default(),
            1,
        )
        .unwrap();
        let fresh = sample()
            .replace("v.test/134", "w.test/134")
            .replace("309288", "309300");
        let m2 = parse(&fresh).unwrap();
        let (p2, keep, _) = refreshed_plan(&NoFetch, &m2, &plan, &src, 2).unwrap();
        assert_eq!(p2.tracks[0].segments[0].url, "https://w.test/134");
        // Video unchanged in size: kept. Audio changed size: started again.
        assert_eq!(keep, [true, false]);
        let gone = sample().replace("\"format_id\":\"134\"", "\"format_id\":\"135\"");
        assert!(refreshed_plan(&NoFetch, &parse(&gone).unwrap(), &plan, &src, 2).is_err());
    }

    #[test]
    fn combined_files_without_codec_details_are_offered() {
        // Facebook: SD and HD files without codecs or height, next to DASH tracks.
        let fb = r#"{"formats":[
            {"format_id":"sd","ext":"mp4","url":"https://a.test/sd","video_ext":"mp4","audio_ext":"none"},
            {"format_id":"hd","ext":"mp4","url":"https://a.test/hd","video_ext":"mp4","audio_ext":"none"}]}"#;
        let m = parse(fb).unwrap();
        let labels: Vec<String> = info(&m, "mp4")
            .variants
            .iter()
            .map(|v| v.label.clone())
            .collect();
        assert_eq!(labels, ["HD", "SD"]);
        let (v, a) = choose(&m, &MediaSelection::default(), "mp4").unwrap();
        assert_eq!((v.unwrap().id.as_str(), a.is_none()), ("hd", true));
        // A track marked "none" is really missing.
        let silent = r#"{"formats":[{"format_id":"1","url":"https://a.test/1","acodec":"none","video_ext":"mp4"}]}"#;
        assert!(!parse(silent).unwrap().formats[0].has_audio());
    }

    #[test]
    fn qualities_are_named_like_on_the_sites() {
        for (w, h, name) in [
            (1920, 1080, 1080),
            (1920, 804, 1080),
            (2048, 858, 1080),
            (1280, 536, 720),
            (1080, 1920, 1080),
            (1080, 1080, 1080),
            (640, 480, 480),
            (640, 368, 360),
            (480, 270, 270),
        ] {
            assert_eq!(quality_of(Some(w), h), name, "{w}x{h}");
        }
        assert_eq!(quality_of(None, 804), 804);
    }

    #[test]
    fn nameless_qualities_only_when_there_are_no_others() {
        let some = r#"{"formats":[
            {"format_id":"mobile","url":"https://a.test/m","vcodec":"avc1","acodec":"mp4a"},
            {"format_id":"v720","url":"https://a.test/7","vcodec":"avc1","acodec":"mp4a","height":720}]}"#;
        let labels = |j: &str| -> Vec<String> {
            info(&parse(j).unwrap(), "mp4")
                .variants
                .into_iter()
                .map(|v| v.label)
                .collect()
        };
        assert_eq!(labels(some), ["720p"]);
        assert_eq!(labels(&some.replace("\"height\":720", "\"x\":1")).len(), 2);
    }

    struct Sized;
    impl Fetch for Sized {
        fn fetch(&self, _: &str) -> Result<(String, String), DownloadError> {
            Err(DownloadError::HttpStatus(404))
        }
        fn size(&self, _: &str) -> Option<u64> {
            Some(2 * 1024 * 1024 + 5)
        }
    }

    #[test]
    fn unknown_sizes_are_asked_so_the_file_comes_in_pieces() {
        let m = parse(r#"{"formats":[{"format_id":"1","url":"https://a.test/1","vcodec":"vp9","acodec":"none","height":720}]}"#).unwrap();
        let sel = MediaSelection::default();
        let (p, _, _) = site_plan(&Sized, &m, "https://a.test/", &sel, 0).unwrap();
        let last = p.tracks[0].segments.last().unwrap().range.unwrap();
        assert_eq!((p.tracks[0].segments.len(), last.length), (3, 5));
    }

    #[test]
    fn page_list_is_matched_to_the_read_formats() {
        let list = parse(
            r#"{"listing":true,"formats":[
            {"format_id":"299","url":"https://p.test/","vcodec":"avc1","height":1080,"fps":60},
            {"format_id":"134","url":"https://p.test/","vcodec":"avc1","height":240,"fps":15},
            {"format_id":"x","url":"https://p.test/","vcodec":"avc1","height":240,"fps":15}]}"#,
        )
        .unwrap();
        assert!(list.listing);
        let m = parse(&sample()).unwrap();
        let q = |id| matching_quality(&list, &m, id, "mp4");
        assert_eq!(q("134").as_deref(), Some("134"));
        assert_eq!(q("x").as_deref(), Some("134"), "same height");
        assert_eq!(q("299").as_deref(), Some("134"), "next lower");
        assert_eq!(q("unknown"), None);
    }

    #[test]
    fn h264_is_preferred_for_mp4() {
        let m = parse(
            r#"{"formats":[
            {"format_id":"a","url":"https://a.test/1","vcodec":"avc1.64","height":720,"tbr":100},
            {"format_id":"b","url":"https://a.test/2","vcodec":"av01.0","height":720,"tbr":900}]}"#,
        )
        .unwrap();
        assert_eq!(info(&m, "mp4").variants[0].id, "a");
        assert_eq!(info(&m, "mkv").variants[0].id, "b");
    }

    #[test]
    fn upright_videos_are_named_by_width() {
        let m = parse(r#"{"formats":[{"format_id":"1","url":"https://a.test/1","vcodec":"vp9","width":1080,"height":1920}]}"#).unwrap();
        assert_eq!(info(&m, "mp4").variants[0].label, "1080p");
    }

    #[test]
    fn drm_live_and_playlists_are_refused() {
        let drm = r#"{"formats":[{"format_id":"1","url":"https://a.test/","vcodec":"avc1","has_drm":true}]}"#;
        let m = parse(drm).unwrap();
        assert!(m.drm);
        assert!(matches!(
            choose(&m, &MediaSelection::default(), "mp4"),
            Err(DownloadError::DrmProtected)
        ));
        let live = r#"{"is_live":true,"formats":[{"format_id":"1","url":"https://a.test/","vcodec":"avc1"}]}"#;
        assert!(matches!(
            choose(&parse(live).unwrap(), &MediaSelection::default(), "mp4"),
            Err(DownloadError::LiveStream)
        ));
        assert!(parse(r#"{"_type":"playlist","entries":[]}"#).is_err());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn single_file_pages_and_dash_fragments() {
        let one = r#"{"title":"Clip","format_id":"0","url":"https://a.test/clip.mp4","ext":"mp4","vcodec":"h264","acodec":"aac"}"#;
        let m = parse(one).unwrap();
        let (plan, _, _) = site_plan(
            &NoFetch,
            &m,
            "https://a.test/",
            &MediaSelection::default(),
            0,
        )
        .unwrap();
        assert_eq!(plan.tracks.len(), 1); // combined format: no separate audio
        let dash = r#"{"formats":[{"format_id":"d","protocol":"http_dash_segments","vcodec":"avc1","height":720,
            "fragment_base_url":"https://a.test/base/","fragments":[{"path":"init.mp4"},{"path":"s1.m4s"},{"url":"https://b.test/s2.m4s"},{"path":"../x"}]}]}"#;
        let m = parse(dash).unwrap();
        let urls: Vec<&str> = m.formats[0]
            .fragments
            .iter()
            .map(|f| f.url.as_str())
            .collect();
        assert_eq!(
            urls,
            [
                "https://a.test/base/init.mp4",
                "https://a.test/base/s1.m4s",
                "https://b.test/s2.m4s",
                "https://a.test/x"
            ]
        );
    }
}
