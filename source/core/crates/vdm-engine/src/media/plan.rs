//! From a manifest URL to choices (`MediaInfo`) and to a download plan.

use super::dash::{self, ContentKind};
use super::hls::{self, MediaType, Playlist};
use super::{MediaPlan, TrackKind, TrackPlan};
use crate::error::DownloadError;

pub use vdm_proto::media::{MediaInfo, MediaSelection, RenditionInfo, VariantInfo};

/// Fetches manifests (provided by the engine, faked in tests).
pub trait Fetch {
    /// Body and final URL after redirects.
    fn fetch(&self, url: &str) -> Result<(String, String), DownloadError>;
    /// Size of a file, if the server tells it and answers byte ranges.
    fn size(&self, _url: &str) -> Option<u64> {
        None
    }
}

fn quality_label(w: Option<u32>, h: Option<u32>, bw: u64) -> String {
    let mbps = bw as f64 / 1_000_000.0;
    match (w, h) {
        (_, Some(h)) => format!("{h}p · {mbps:.1} Mbit/s"),
        (Some(w), None) => format!("{w}w · {mbps:.1} Mbit/s"),
        _ if bw > 0 => format!("{mbps:.2} Mbit/s"),
        _ => "Default".into(),
    }
}

fn ext_for_mime(mime: Option<&str>, fallback: &str) -> String {
    match mime.unwrap_or("") {
        m if m.contains("webm") => "webm".into(),
        m if m.contains("vtt") => "vtt".into(),
        m if m.contains("ttml") => "ttml".into(),
        m if m.starts_with("audio/mp4") => "m4a".into(),
        m if m.contains("mp4") => "mp4".into(),
        _ => fallback.into(),
    }
}

enum Manifest {
    Hls(hls::Master),
    HlsMedia(hls::MediaPlaylist),
    Dash(dash::Mpd),
}

fn load(f: &dyn Fetch, url: &str) -> Result<Manifest, DownloadError> {
    let (body, final_url) = f.fetch(url)?;
    let head = body.trim_start_matches('\u{feff}').trim_start();
    if head.starts_with("#EXTM3U") {
        return match hls::parse(&body, &final_url).map_err(DownloadError::Protocol)? {
            Playlist::Master(m) => Ok(Manifest::Hls(m)),
            Playlist::Media(m) => Ok(Manifest::HlsMedia(m)),
        };
    }
    if head.starts_with('<') && body.contains("<MPD") {
        return Ok(Manifest::Dash(
            dash::parse(&body, &final_url).map_err(DownloadError::Protocol)?,
        ));
    }
    Err(DownloadError::Protocol(
        "not an HLS or DASH manifest".into(),
    ))
}

pub fn media_info(f: &dyn Fetch, url: &str) -> Result<MediaInfo, DownloadError> {
    match load(f, url)? {
        Manifest::Hls(m) => {
            let mut variants: Vec<(usize, &hls::Variant)> = m.variants.iter().enumerate().collect();
            variants.sort_by_key(|a| std::cmp::Reverse(a.1.bandwidth));
            let rendition = |kind: MediaType| {
                m.renditions
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.kind == kind && r.uri.is_some())
                    .map(|(i, r)| RenditionInfo {
                        id: format!("r{i}"),
                        label: if r.name.is_empty() {
                            r.language.clone().unwrap_or_else(|| "Track".into())
                        } else {
                            r.name.clone()
                        },
                        language: r.language.clone(),
                    })
                    .collect()
            };
            // Peek into one media playlist for duration, live and DRM status.
            let first = variants.first().map(|(_, v)| v.uri.clone());
            let (duration, live, drm_media) = match first {
                Some(u) => match load(f, &u)? {
                    Manifest::HlsMedia(pl) => (Some(pl.duration), !pl.endlist, pl.drm),
                    _ => (None, false, false),
                },
                None => (None, false, false),
            };
            Ok(MediaInfo {
                ffmpeg_available: false,
                title: None,
                site: None,
                kind: "hls".into(),
                drm: m.drm || drm_media,
                live,
                duration,
                variants: variants
                    .iter()
                    .map(|(i, v)| VariantInfo {
                        id: format!("v{i}"),
                        label: quality_label(
                            v.resolution.map(|r| r.0),
                            v.resolution.map(|r| r.1),
                            v.bandwidth,
                        ),
                        width: v.resolution.map(|r| r.0),
                        height: v.resolution.map(|r| r.1),
                        bandwidth: v.bandwidth,
                        codecs: v.codecs.clone(),
                        size: None,
                    })
                    .collect(),
                audio: rendition(MediaType::Audio),
                subtitles: rendition(MediaType::Subtitles),
            })
        }
        Manifest::HlsMedia(pl) => Ok(MediaInfo {
            ffmpeg_available: false,
            title: None,
            site: None,
            kind: "hls".into(),
            drm: pl.drm,
            live: !pl.endlist,
            duration: Some(pl.duration),
            variants: vec![VariantInfo {
                id: "v0".into(),
                label: "Default".into(),
                width: None,
                height: None,
                bandwidth: 0,
                codecs: None,
                size: None,
            }],
            audio: Vec::new(),
            subtitles: Vec::new(),
        }),
        Manifest::Dash(mpd) => {
            let mut videos: Vec<&dash::Representation> = mpd
                .representations
                .iter()
                .filter(|r| r.kind == ContentKind::Video)
                .collect();
            videos.sort_by_key(|a| std::cmp::Reverse(a.bandwidth));
            let by_kind = |k: ContentKind| {
                mpd.representations
                    .iter()
                    .filter(|r| r.kind == k)
                    .map(|r| RenditionInfo {
                        id: r.id.clone(),
                        label: match (&r.language, k) {
                            (Some(l), _) => format!("{l} · {} kbit/s", r.bandwidth / 1000),
                            (None, ContentKind::Text) => r.id.clone(),
                            (None, _) => format!("{} kbit/s", r.bandwidth / 1000),
                        },
                        language: r.language.clone(),
                    })
                    .collect()
            };
            Ok(MediaInfo {
                ffmpeg_available: false,
                title: None,
                site: None,
                kind: "dash".into(),
                drm: mpd.drm,
                live: mpd.live,
                duration: mpd.duration,
                variants: videos
                    .iter()
                    .map(|r| VariantInfo {
                        id: r.id.clone(),
                        label: quality_label(r.width, r.height, r.bandwidth),
                        width: r.width,
                        height: r.height,
                        bandwidth: r.bandwidth,
                        codecs: r.codecs.clone(),
                        size: None,
                    })
                    .collect(),
                audio: by_kind(ContentKind::Audio),
                subtitles: by_kind(ContentKind::Text),
            })
        }
    }
}

/// One track from an HLS media playlist (used for site formats served as HLS).
pub fn hls_track(
    f: &dyn Fetch,
    url: &str,
    kind: TrackKind,
    label: String,
    language: Option<String>,
) -> Result<TrackPlan, DownloadError> {
    track_from_hls(f, url, kind, label, language)
}

fn track_from_hls(
    f: &dyn Fetch,
    url: &str,
    kind: TrackKind,
    label: String,
    language: Option<String>,
) -> Result<TrackPlan, DownloadError> {
    let pl = match load(f, url)? {
        Manifest::HlsMedia(pl) => pl,
        _ => return Err(DownloadError::Protocol("expected a media playlist".into())),
    };
    if pl.drm {
        return Err(DownloadError::DrmProtected);
    }
    if !pl.endlist {
        return Err(DownloadError::LiveStream);
    }
    let ext = match kind {
        TrackKind::Subtitle => "vtt".to_owned(),
        _ if pl.init.is_some() => "mp4".to_owned(),
        _ => "ts".to_owned(),
    };
    Ok(TrackPlan {
        kind,
        label,
        language,
        init: pl.init,
        segments: pl.segments,
        ext,
    })
}

pub fn media_plan(
    f: &dyn Fetch,
    url: &str,
    sel: &MediaSelection,
) -> Result<MediaPlan, DownloadError> {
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
    let info = media_info(f, url)?;
    if info.drm {
        return Err(DownloadError::DrmProtected);
    }
    if info.live {
        return Err(DownloadError::LiveStream);
    }
    let mut tracks = Vec::new();
    match load(f, url)? {
        Manifest::HlsMedia(pl) => {
            let ext = if pl.init.is_some() { "mp4" } else { "ts" };
            tracks.push(TrackPlan {
                kind: TrackKind::Video,
                label: "Default".into(),
                language: None,
                init: pl.init,
                segments: pl.segments,
                ext: ext.into(),
            });
        }
        Manifest::Hls(m) => {
            let pick_variant = |id: Option<&str>| -> Option<&hls::Variant> {
                let by_id = id
                    .and_then(|id| id.strip_prefix('v')?.parse::<usize>().ok())
                    .and_then(|i| m.variants.get(i));
                by_id.or_else(|| {
                    if sel.audio_only {
                        m.variants.iter().min_by_key(|v| v.bandwidth)
                    } else {
                        m.variants.iter().max_by_key(|v| v.bandwidth)
                    }
                })
            };
            let variant = pick_variant(sel.video.as_deref())
                .ok_or_else(|| DownloadError::Protocol("no video variants".into()))?;
            let rendition_by_id = |id: &str| {
                id.strip_prefix('r')?
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| m.renditions.get(i))
            };
            let audio = sel
                .audio
                .as_deref()
                .and_then(rendition_by_id)
                .filter(|r| r.kind == MediaType::Audio)
                .or_else(|| {
                    let group = variant.audio_group.as_deref()?;
                    let in_group: Vec<_> = m
                        .renditions
                        .iter()
                        .filter(|r| {
                            r.kind == MediaType::Audio && r.group == group && r.uri.is_some()
                        })
                        .collect();
                    in_group
                        .iter()
                        .find(|r| r.default)
                        .or(in_group.first())
                        .copied()
                })
                .filter(|r| r.uri.is_some());
            if !sel.audio_only || audio.is_none() {
                // Without a separate audio rendition, audio is inside the variant.
                tracks.push(track_from_hls(
                    f,
                    &variant.uri,
                    TrackKind::Video,
                    quality_label(
                        variant.resolution.map(|r| r.0),
                        variant.resolution.map(|r| r.1),
                        variant.bandwidth,
                    ),
                    None,
                )?);
            }
            if let Some(a) = audio {
                let uri = a.uri.clone().unwrap_or_default();
                tracks.push(track_from_hls(
                    f,
                    &uri,
                    TrackKind::Audio,
                    a.name.clone(),
                    a.language.clone(),
                )?);
            }
            if !sel.audio_only {
                for sid in &sel.subtitles {
                    if let Some(r) = rendition_by_id(sid).filter(|r| r.kind == MediaType::Subtitles)
                    {
                        let uri = r.uri.clone().unwrap_or_default();
                        tracks.push(track_from_hls(
                            f,
                            &uri,
                            TrackKind::Subtitle,
                            r.name.clone(),
                            r.language.clone(),
                        )?);
                    }
                }
            }
        }
        Manifest::Dash(mpd) => {
            let find = |id: Option<&str>, k: ContentKind| -> Option<&dash::Representation> {
                id.and_then(|id| {
                    mpd.representations
                        .iter()
                        .find(|r| r.id == id && r.kind == k)
                })
                .or_else(|| {
                    mpd.representations
                        .iter()
                        .filter(|r| r.kind == k)
                        .max_by_key(|r| r.bandwidth)
                })
            };
            if !sel.audio_only {
                let v = find(sel.video.as_deref(), ContentKind::Video)
                    .ok_or_else(|| DownloadError::Protocol("no video representations".into()))?;
                tracks.push(TrackPlan {
                    kind: TrackKind::Video,
                    label: quality_label(v.width, v.height, v.bandwidth),
                    language: None,
                    init: v.init.clone(),
                    segments: v.segments.clone(),
                    ext: ext_for_mime(v.mime.as_deref(), "mp4"),
                });
            }
            if let Some(a) = find(sel.audio.as_deref(), ContentKind::Audio) {
                tracks.push(TrackPlan {
                    kind: TrackKind::Audio,
                    label: a.id.clone(),
                    language: a.language.clone(),
                    init: a.init.clone(),
                    segments: a.segments.clone(),
                    ext: ext_for_mime(a.mime.as_deref(), "m4a"),
                });
            }
            if !sel.audio_only {
                for sid in &sel.subtitles {
                    if let Some(t) = mpd
                        .representations
                        .iter()
                        .find(|r| &r.id == sid && r.kind == ContentKind::Text)
                    {
                        tracks.push(TrackPlan {
                            kind: TrackKind::Subtitle,
                            label: t.id.clone(),
                            language: t.language.clone(),
                            init: None,
                            segments: t.segments.clone(),
                            ext: ext_for_mime(t.mime.as_deref(), "vtt"),
                        });
                    }
                }
            }
        }
    }
    if tracks.iter().all(|t| t.kind == TrackKind::Subtitle) {
        return Err(DownloadError::Protocol("nothing to download".into()));
    }
    Ok(MediaPlan {
        tracks,
        container,
        duration: info.duration,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake(HashMap<&'static str, &'static str>);
    impl Fetch for Fake {
        fn fetch(&self, url: &str) -> Result<(String, String), DownloadError> {
            self.0
                .get(url)
                .map(|b| (b.to_string(), url.to_owned()))
                .ok_or(DownloadError::HttpStatus(404))
        }
    }

    fn hls_site() -> Fake {
        let mut m = HashMap::new();
        m.insert("https://s.test/master.m3u8", "#EXTM3U\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"en.m3u8\"\n\
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Français\",LANGUAGE=\"fr\",URI=\"fr.m3u8\"\n\
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",NAME=\"English CC\",LANGUAGE=\"en\",URI=\"subs.m3u8\"\n\
#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360,AUDIO=\"a\",SUBTITLES=\"s\"\nlow.m3u8\n\
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,AUDIO=\"a\",SUBTITLES=\"s\"\nhigh.m3u8\n");
        let vod = "#EXTM3U\n#EXTINF:4,\n1.ts\n#EXTINF:4,\n2.ts\n#EXT-X-ENDLIST\n";
        for u in [
            "https://s.test/low.m3u8",
            "https://s.test/high.m3u8",
            "https://s.test/en.m3u8",
            "https://s.test/fr.m3u8",
        ] {
            m.insert(u, vod);
        }
        m.insert(
            "https://s.test/subs.m3u8",
            "#EXTM3U\n#EXTINF:8,\nsubs.vtt\n#EXT-X-ENDLIST\n",
        );
        Fake(m)
    }

    #[test]
    fn hls_info_lists_qualities_best_first() {
        let info = media_info(&hls_site(), "https://s.test/master.m3u8").unwrap();
        assert_eq!(info.kind, "hls");
        assert!(!info.drm && !info.live);
        assert_eq!(info.duration, Some(8.0));
        assert_eq!(info.variants[0].label, "1080p · 5.0 Mbit/s");
        assert_eq!(info.variants[0].id, "v1");
        assert_eq!(info.audio.len(), 2);
        assert_eq!(info.subtitles[0].label, "English CC");
    }

    #[test]
    fn hls_plans() {
        let f = hls_site();
        let best =
            media_plan(&f, "https://s.test/master.m3u8", &MediaSelection::default()).unwrap();
        assert_eq!(best.container, "mp4");
        assert_eq!(best.tracks.len(), 2);
        assert_eq!(best.tracks[0].segments[0].url, "https://s.test/1.ts");
        assert_eq!(
            best.tracks[1].language.as_deref(),
            Some("en"),
            "default audio"
        );
        let fr = media_plan(
            &f,
            "https://s.test/master.m3u8",
            &MediaSelection {
                video: Some("v0".into()),
                audio: Some("r1".into()),
                subtitles: vec!["r2".into()],
                container: "mkv".into(),
                audio_only: false,
                source: String::new(),
            },
        )
        .unwrap();
        assert_eq!(fr.tracks.len(), 3);
        assert_eq!(fr.tracks[1].language.as_deref(), Some("fr"));
        assert_eq!(fr.tracks[2].kind, TrackKind::Subtitle);
        assert_eq!(fr.tracks[2].ext, "vtt");
        let audio = media_plan(
            &f,
            "https://s.test/master.m3u8",
            &MediaSelection {
                audio_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(audio.container, "m4a");
        assert_eq!(audio.tracks.len(), 1);
        assert_eq!(audio.tracks[0].kind, TrackKind::Audio);
    }

    #[test]
    fn drm_and_live_are_refused() {
        let mut m = HashMap::new();
        m.insert("https://d.test/drm.m3u8", "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://k\"\n#EXTINF:4,\n1.ts\n#EXT-X-ENDLIST\n");
        m.insert("https://d.test/live.m3u8", "#EXTM3U\n#EXTINF:4,\n1.ts\n");
        m.insert("https://d.test/x.mpd", "<MPD><Period><AdaptationSet mimeType=\"video/mp4\"><ContentProtection schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\"/><Representation id=\"v\" bandwidth=\"1\"/></AdaptationSet></Period></MPD>");
        m.insert("https://d.test/page", "<html>hi</html>");
        let f = Fake(m);
        let sel = MediaSelection::default();
        assert!(media_info(&f, "https://d.test/drm.m3u8").unwrap().drm);
        assert_eq!(
            media_plan(&f, "https://d.test/drm.m3u8", &sel),
            Err(DownloadError::DrmProtected)
        );
        assert_eq!(
            media_plan(&f, "https://d.test/live.m3u8", &sel),
            Err(DownloadError::LiveStream)
        );
        assert_eq!(
            media_plan(&f, "https://d.test/x.mpd", &sel),
            Err(DownloadError::DrmProtected)
        );
        assert!(matches!(
            media_info(&f, "https://d.test/page"),
            Err(DownloadError::Protocol(_))
        ));
    }

    #[test]
    fn dash_plan() {
        let mut m = HashMap::new();
        m.insert("https://m.test/a.mpd", r#"<MPD mediaPresentationDuration="PT8S"><Period>
<AdaptationSet mimeType="video/webm"><SegmentTemplate duration="4" media="$RepresentationID$-$Number$.webm" initialization="$RepresentationID$-init.webm"/>
<Representation id="lo" bandwidth="100" height="360"/><Representation id="hi" bandwidth="900" height="1080"/></AdaptationSet>
<AdaptationSet mimeType="audio/webm" lang="en"><Representation id="opus" bandwidth="64"><BaseURL>audio.webm</BaseURL></Representation></AdaptationSet>
</Period></MPD>"#);
        let f = Fake(m);
        let info = media_info(&f, "https://m.test/a.mpd").unwrap();
        assert_eq!(info.variants[0].id, "hi");
        let p = media_plan(
            &f,
            "https://m.test/a.mpd",
            &MediaSelection {
                container: "webm".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p.tracks[0].ext, "webm");
        assert_eq!(p.tracks[0].segments.len(), 2);
        assert_eq!(
            p.tracks[0].init.as_ref().unwrap().url,
            "https://m.test/hi-init.webm"
        );
        assert_eq!(p.tracks[1].segments[0].url, "https://m.test/audio.webm");
    }
}
