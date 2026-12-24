//! Streaming media (HLS, DASH): manifest parsing, planning, segmented
//! download with AES-128 decryption, and FFmpeg merging.
//!
//! DRM-protected streams (FairPlay, Widevine, PlayReady, CENC) are detected and
//! refused; Velocity never circumvents protection.

pub mod dash;
pub mod hls;
pub mod mms;
pub mod mux;
pub mod plan;
pub(crate) mod run;
pub mod site;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByteRange {
    pub offset: u64,
    pub length: u64,
}

/// AES-128-CBC key (HLS clear-key encryption, not DRM).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRef {
    pub uri: String,
    pub iv: Option<[u8; 16]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentRef {
    pub url: String,
    #[serde(default)]
    pub range: Option<ByteRange>,
    #[serde(default)]
    pub key: Option<KeyRef>,
    #[serde(default)]
    pub seq: u64,
}

impl SegmentRef {
    pub fn plain(url: String) -> Self {
        SegmentRef {
            url,
            range: None,
            key: None,
            seq: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

/// One elementary track to download (video, audio or subtitles).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackPlan {
    pub kind: TrackKind,
    pub label: String,
    pub language: Option<String>,
    pub init: Option<SegmentRef>,
    pub segments: Vec<SegmentRef>,
    /// File extension of the downloaded track (`ts`, `mp4`, `vtt`, …).
    pub ext: String,
}

/// What to download and how to assemble it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaPlan {
    pub tracks: Vec<TrackPlan>,
    /// Output container: `mp4`, `mkv`, `webm`, `m4a`, `mp3`, or `ts` (no conversion).
    pub container: String,
    /// Duration in seconds, when the manifest says.
    pub duration: Option<f64>,
}

/// Progress of one track: segments appended and bytes in the track file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackProgress {
    pub done: usize,
    pub bytes: u64,
}

/// Persistent state of a media download (stored with the download).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaState {
    pub plan: MediaPlan,
    pub progress: Vec<TrackProgress>,
    /// Video page the plan was read from (site videos), to refresh addresses.
    #[serde(default)]
    pub site: Option<site::SiteSource>,
}

impl MediaState {
    pub fn new(plan: MediaPlan) -> Self {
        let progress = vec![TrackProgress::default(); plan.tracks.len()];
        MediaState {
            plan,
            progress,
            site: None,
        }
    }

    pub fn total_segments(&self) -> usize {
        self.plan
            .tracks
            .iter()
            .map(|t| t.segments.len() + t.init.is_some() as usize)
            .sum()
    }

    pub fn done_segments(&self) -> usize {
        self.progress.iter().map(|p| p.done).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.progress.iter().map(|p| p.bytes).sum()
    }
}

/// Resolve `href` against `base` (absolute URLs are returned unchanged).
pub fn resolve(base: &str, href: &str) -> String {
    match url::Url::parse(base).and_then(|b| b.join(href.trim())) {
        Ok(u) => u.to_string(),
        Err(_) => href.trim().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_resolution() {
        assert_eq!(
            resolve("https://a.test/x/y.m3u8", "z/seg1.ts"),
            "https://a.test/x/z/seg1.ts"
        );
        assert_eq!(
            resolve("https://a.test/x/y.m3u8", "/root.ts"),
            "https://a.test/root.ts"
        );
        assert_eq!(
            resolve("https://a.test/x/y.m3u8", "https://b.test/k"),
            "https://b.test/k"
        );
        assert_eq!(
            resolve("https://a.test/x/", "../up.mp4"),
            "https://a.test/up.mp4"
        );
    }

    #[test]
    fn state_counters() {
        let t = |n| TrackPlan {
            kind: TrackKind::Video,
            label: String::new(),
            language: None,
            init: Some(SegmentRef::plain("i".into())),
            segments: vec![SegmentRef::plain("s".into()); n],
            ext: "mp4".into(),
        };
        let mut s = MediaState::new(MediaPlan {
            tracks: vec![t(3), t(2)],
            container: "mp4".into(),
            duration: None,
        });
        assert_eq!(s.total_segments(), 7);
        s.progress[0] = TrackProgress {
            done: 2,
            bytes: 100,
        };
        assert_eq!((s.done_segments(), s.bytes()), (2, 100));
    }
}
