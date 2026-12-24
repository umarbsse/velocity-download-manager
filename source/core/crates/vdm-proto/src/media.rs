//! Streaming-media (HLS/DASH) types shared by core, engine, host and UI.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VariantInfo {
    pub id: String,
    pub label: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bandwidth: u64,
    pub codecs: Option<String>,
    /// Bytes, when known (site videos: video plus the default audio).
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RenditionInfo {
    pub id: String,
    pub label: String,
    pub language: Option<String>,
}

/// What a manifest offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaInfo {
    /// `hls`, `dash`, or `site` (a video page read by yt-dlp).
    pub kind: String,
    /// Title of the video (site videos).
    pub title: Option<String>,
    /// Name of the site's extractor, e.g. `youtube` (site videos).
    pub site: Option<String>,
    /// Protected by DRM: cannot be downloaded.
    pub drm: bool,
    /// Live stream (no end): not supported.
    pub live: bool,
    /// Seconds.
    pub duration: Option<f64>,
    /// Best first.
    pub variants: Vec<VariantInfo>,
    pub audio: Vec<RenditionInfo>,
    pub subtitles: Vec<RenditionInfo>,
    /// FFmpeg was found (needed to merge tracks or convert containers).
    /// Filled in by vdmcore.
    pub ffmpeg_available: bool,
}

/// The user's choice. `None`/empty mean "best" / "default".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSelection {
    pub video: Option<String>,
    pub audio: Option<String>,
    pub subtitles: Vec<String>,
    /// mp4 | mkv | webm | m4a | mp3 | ts (empty = mp4, or m4a when audio only)
    pub container: String,
    pub audio_only: bool,
    /// Where the address points: empty = an HLS/DASH manifest, `site` = a
    /// video page whose streams yt-dlp finds.
    pub source: String,
}

/// Media options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSettings {
    /// ffmpeg.exe; empty = look next to vdmcore.exe, then on PATH.
    pub ffmpeg_path: String,
    /// Default container for video.
    pub container: String,
    /// Show the "Download video" panel on pages with playable media.
    pub show_panel: bool,
    /// yt-dlp.exe; empty = Velocity's own copy, then next to vdmcore.exe, then PATH.
    pub ytdlp_path: String,
    /// Find videos on site pages with yt-dlp (needed for most video sites).
    pub use_ytdlp: bool,
    /// Media files smaller than this (KB) are not offered by the panel.
    pub panel_min_kb: u64,
    /// The panel's menu offers "Audio only" (M4A/MP3) entries.
    pub panel_audio: bool,
    /// File types the panel's menu offers for each quality (`mp4`, `mkv`,
    /// `webm`, `ts`); empty = only the default container.
    pub panel_types: Vec<String>,
    /// Types of media files (by extension) the panel does not offer.
    pub panel_hidden: Vec<String>,
}

impl Default for MediaSettings {
    fn default() -> Self {
        MediaSettings {
            ffmpeg_path: String::new(),
            container: "mp4".into(),
            show_panel: true,
            ytdlp_path: String::new(),
            use_ytdlp: true,
            panel_min_kb: 512,
            panel_audio: true,
            panel_types: Vec::new(),
            panel_hidden: Vec::new(),
        }
    }
}

pub const MEDIA_CONTAINERS: &[&str] = &["mp4", "mkv", "webm", "ts", "m4a", "mp3"];

/// State of the yt-dlp helper (Options → Media).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct YtdlpStatus {
    /// Path in use; `None` = not found.
    pub path: Option<String>,
    pub version: Option<String>,
    /// JavaScript runtime found for yt-dlp (`deno`, `node`, `bun`), if any.
    pub js_runtime: Option<String>,
}
