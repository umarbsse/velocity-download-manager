//! Assembling downloaded tracks with FFmpeg. Streams are copied; the only
//! re-encodes are MP3, and WebM when the source codecs are not WebM codecs.
//! FFmpeg runs as a separate program with an argument vector.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::TrackKind;
use crate::error::DownloadError;

#[derive(Debug, Clone)]
pub struct MuxInput {
    pub path: PathBuf,
    pub kind: TrackKind,
    pub ext: String,
    pub language: Option<String>,
    /// Codec names of the streams in this file (from ffprobe; empty if unknown).
    pub codecs: Vec<String>,
}

/// Can the tracks be used as the final file without FFmpeg?
/// One video/audio track whose own format is the requested container.
pub fn needs_ffmpeg(inputs: &[MuxInput], container: &str) -> bool {
    let media: Vec<&MuxInput> = inputs
        .iter()
        .filter(|i| i.kind != TrackKind::Subtitle)
        .collect();
    let subs = inputs.len() - media.len();
    !(media.len() == 1 && subs == 0 && same_format(&media[0].ext, container))
}

fn same_format(ext: &str, container: &str) -> bool {
    ext == container || (ext == "mp4" && container == "m4a") || (ext == "m4a" && container == "mp4")
}

fn lang3(l: &str) -> String {
    // FFmpeg accepts ISO 639-2; common two-letter codes map directly.
    match l
        .split(['-', '_'])
        .next()
        .unwrap_or(l)
        .to_ascii_lowercase()
        .as_str()
    {
        "en" => "eng",
        "de" => "ger",
        "fr" => "fre",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "ru" => "rus",
        "ja" => "jpn",
        "zh" => "chi",
        "ko" => "kor",
        "ar" => "ara",
        "hi" => "hin",
        "nl" => "dut",
        "pl" => "pol",
        "tr" => "tur",
        "sv" => "swe",
        other => return other.to_owned(),
    }
    .to_owned()
}

/// Join WebVTT segments (each starting with its own `WEBVTT` header block)
/// into one valid file: one header, then every cue in order.
/// `X-TIMESTAMP-MAP` is dropped; cue times are kept as written.
pub fn join_webvtt(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\u{feff}', "");
    let mut out = String::from("WEBVTT\n");
    let mut in_header = false;
    let mut blank = true;
    for line in text.lines() {
        // Segments are appended back to back, so a header can follow a cue line.
        if line == "WEBVTT" || line.starts_with("WEBVTT ") || line.starts_with("WEBVTT\t") {
            in_header = true;
            continue;
        }
        if in_header {
            if line.trim().is_empty() {
                in_header = false;
                blank = true;
            }
            continue;
        }
        let is_blank = line.trim().is_empty();
        if is_blank && blank {
            continue;
        }
        if blank {
            out.push('\n');
        }
        if !is_blank {
            out.push_str(line);
            out.push('\n');
        }
        blank = is_blank;
    }
    out
}

/// FFmpeg arguments that merge `inputs` into `output` (`container`).
pub fn ffmpeg_args(inputs: &[MuxInput], container: &str, output: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y"]
        .iter()
        .map(OsString::from)
        .collect();
    for i in inputs {
        a.push("-i".into());
        a.push(i.path.clone().into_os_string());
    }
    let idx = |k: TrackKind| inputs.iter().position(|i| i.kind == k);
    let audio_only = matches!(container, "m4a" | "mp3");
    let mut map = |s: String| {
        a.push("-map".into());
        a.push(s.into());
    };
    if audio_only {
        match idx(TrackKind::Audio) {
            Some(i) => map(format!("{i}:a:0")),
            None => map("0:a:0".into()),
        }
    } else {
        let v = idx(TrackKind::Video).unwrap_or(0);
        map(format!("{v}:v:0"));
        match idx(TrackKind::Audio) {
            Some(i) => map(format!("{i}:a:0")),
            None => map(format!("{v}:a?")),
        }
        for (n, _) in inputs
            .iter()
            .enumerate()
            .filter(|(_, i)| i.kind == TrackKind::Subtitle)
        {
            map(format!("{n}:0"));
        }
    }
    let push = |a: &mut Vec<OsString>, xs: &[&str]| a.extend(xs.iter().map(OsString::from));
    if audio_only {
        push(&mut a, &["-vn"]);
    }
    if container == "mp3" {
        push(&mut a, &["-c:a", "libmp3lame", "-q:a", "2"]);
    } else if container == "webm" {
        // WebM holds only VP8/VP9/AV1 video and Opus/Vorbis audio.
        let has = |k: TrackKind, ok: &[&str]| {
            let i = match k {
                TrackKind::Audio => idx(TrackKind::Audio).or(idx(TrackKind::Video)),
                _ => idx(TrackKind::Video).or(Some(0)),
            };
            i.and_then(|i| inputs.get(i))
                .is_some_and(|i| i.codecs.iter().any(|c| ok.contains(&c.as_str())))
        };
        if has(TrackKind::Video, &["vp8", "vp9", "av1"]) {
            push(&mut a, &["-c:v", "copy"]);
        } else {
            push(
                &mut a,
                &[
                    "-c:v",
                    "libvpx-vp9",
                    "-crf",
                    "32",
                    "-b:v",
                    "0",
                    "-deadline",
                    "realtime",
                    "-cpu-used",
                    "8",
                    "-row-mt",
                    "1",
                ],
            );
        }
        if has(TrackKind::Audio, &["opus", "vorbis"]) {
            push(&mut a, &["-c:a", "copy"]);
        } else {
            push(&mut a, &["-c:a", "libopus", "-b:a", "128k"]);
        }
    } else {
        push(&mut a, &["-c:v", "copy", "-c:a", "copy"]);
        // ADTS AAC from MPEG-TS must be converted for MP4-family containers.
        if matches!(container, "mp4" | "m4a") && inputs.iter().any(|i| i.ext == "ts") {
            push(&mut a, &["-bsf:a", "aac_adtstoasc"]);
        }
    }
    if !audio_only {
        match container {
            "mp4" => push(&mut a, &["-c:s", "mov_text"]),
            "webm" => push(&mut a, &["-c:s", "webvtt"]),
            _ => push(&mut a, &["-c:s", "copy"]),
        }
        for (s, i) in inputs
            .iter()
            .filter(|i| i.kind == TrackKind::Subtitle)
            .enumerate()
        {
            if let Some(l) = &i.language {
                a.push(format!("-metadata:s:s:{s}").into());
                a.push(format!("language={}", lang3(l)).into());
            }
        }
    }
    if let Some(l) = inputs
        .iter()
        .find(|i| i.kind == TrackKind::Audio)
        .and_then(|i| i.language.clone())
    {
        a.push("-metadata:s:a:0".into());
        a.push(format!("language={}", lang3(&l)).into());
    }
    if container == "ts" {
        push(&mut a, &["-f", "mpegts"]);
    }
    a.push(output.as_os_str().to_owned());
    a
}

/// Run FFmpeg; on failure return its last error lines.
pub fn run_ffmpeg(
    ffmpeg: &Path,
    args: &[OsString],
    cancel: &dyn Fn() -> bool,
) -> Result<(), DownloadError> {
    let mut child = Command::new(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| DownloadError::MergeFailed(format!("cannot start FFmpeg: {e}")))?;
    let stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = stderr {
            use std::io::Read;
            let _ = e.read_to_string(&mut s);
        }
        s
    });
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| DownloadError::MergeFailed(e.to_string()))?
        {
            let err = reader.join().unwrap_or_default();
            if status.success() {
                return Ok(());
            }
            let tail: Vec<&str> = err.lines().rev().take(3).collect();
            return Err(DownloadError::MergeFailed(
                tail.into_iter().rev().collect::<Vec<_>>().join(" "),
            ));
        }
        if cancel() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DownloadError::MergeFailed("cancelled".into()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Durations of the first video and audio streams (seconds), via ffprobe.
pub fn probe_durations(ffprobe: &Path, file: &Path) -> Option<(Option<f64>, Option<f64>)> {
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,duration",
            "-of",
            "json",
        ])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut video = None;
    let mut audio = None;
    for s in v["streams"].as_array()? {
        let d = s["duration"].as_str().and_then(|d| d.parse::<f64>().ok());
        match s["codec_type"].as_str() {
            Some("video") if video.is_none() => video = d,
            Some("audio") if audio.is_none() => audio = d,
            _ => {}
        }
    }
    Some((video, audio))
}

/// Length of the video stream, else of the file (seconds), via ffprobe.
pub fn probe_length(ffprobe: &Path, file: &Path) -> Option<f64> {
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,duration:format=duration",
            "-of",
            "json",
        ])
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let secs = |x: &serde_json::Value| x["duration"].as_str().and_then(|d| d.parse::<f64>().ok());
    v["streams"]
        .as_array()
        .and_then(|s| s.iter().find(|s| s["codec_type"] == "video").and_then(secs))
        .or_else(|| secs(&v["format"]))
        .filter(|d| d.is_finite() && *d > 0.0)
}

/// Noticeably shorter than the page or manifest said (more than a tenth and
/// more than three seconds).
pub fn too_short(got: f64, want: f64) -> bool {
    want - got > 3.0_f64.max(want * 0.1)
}

/// Codec names of all streams in `file`, via ffprobe (empty on failure).
pub fn probe_codecs(ffprobe: &Path, file: &Path) -> Vec<String> {
    let Ok(out) = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .stdin(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().trim_end_matches(',').to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}

/// A note if audio and video lengths differ noticeably (sync problem).
pub fn sync_note(video: Option<f64>, audio: Option<f64>) -> Option<String> {
    let (v, a) = (video?, audio?);
    let diff = (v - a).abs();
    (diff > 1.0_f64.max(v * 0.02)).then(|| format!("audio and video lengths differ by {diff:.1} s"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_off_videos_are_noticed() {
        assert!(too_short(4.0, 268.0));
        assert!(too_short(230.0, 268.0));
        assert!(!too_short(267.0, 268.0) && !too_short(300.0, 268.0));
        assert!(!too_short(2.0, 4.5)); // rounding on very short clips
    }

    #[test]
    fn webm_copies_webm_codecs_and_converts_others() {
        let mut v = input(TrackKind::Video, "mp4", None);
        let mut au = input(TrackKind::Audio, "m4a", None);
        v.codecs = vec!["vp9".into()];
        au.codecs = vec!["aac".into()];
        let a = s(&ffmpeg_args(
            &[v.clone(), au.clone()],
            "webm",
            Path::new("o.webm"),
        ));
        assert!(a.contains("-c:v copy"), "{a}");
        assert!(a.contains("-c:a libopus"), "{a}");
        v.codecs = vec!["h264".into()];
        au.codecs = vec!["opus".into()];
        let a = s(&ffmpeg_args(&[v, au], "webm", Path::new("o.webm")));
        assert!(a.contains("-c:v libvpx-vp9"), "{a}");
        assert!(a.contains("-c:a copy"), "{a}");
        // Unknown codecs: convert both rather than produce an invalid file.
        let a = s(&ffmpeg_args(
            &[input(TrackKind::Video, "ts", None)],
            "webm",
            Path::new("o.webm"),
        ));
        assert!(a.contains("libvpx-vp9") && a.contains("libopus"), "{a}");
    }

    #[test]
    fn webvtt_segments_are_joined_into_one_file() {
        let joined = join_webvtt(
            "\u{feff}WEBVTT\r\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\r\n\r\n00:00:00.200 --> 00:00:00.900\r\nLine 0\r\n\
             WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n00:00:02.200 --> 00:00:02.900\nLine 1\nsecond line\n\n\n\
             WEBVTT\n\nNOTE kept\n\n00:00:04.200 --> 00:00:04.900\nLine 2\n",
        );
        assert_eq!(
            joined,
            "WEBVTT\n\n00:00:00.200 --> 00:00:00.900\nLine 0\n\n00:00:02.200 --> 00:00:02.900\nLine 1\nsecond line\n\nNOTE kept\n\n00:00:04.200 --> 00:00:04.900\nLine 2\n"
        );
    }

    fn input(kind: TrackKind, ext: &str, lang: Option<&str>) -> MuxInput {
        MuxInput {
            path: PathBuf::from(format!("t.{ext}")),
            kind,
            ext: ext.into(),
            language: lang.map(str::to_owned),
            codecs: Vec::new(),
        }
    }

    fn s(a: &[OsString]) -> String {
        a.iter()
            .map(|x| x.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn needs_ffmpeg_only_when_converting_or_merging() {
        assert!(!needs_ffmpeg(
            &[input(TrackKind::Video, "mp4", None)],
            "mp4"
        ));
        assert!(!needs_ffmpeg(
            &[input(TrackKind::Audio, "mp4", None)],
            "m4a"
        ));
        assert!(!needs_ffmpeg(
            &[input(TrackKind::Video, "webm", None)],
            "webm"
        ));
        assert!(
            needs_ffmpeg(&[input(TrackKind::Video, "ts", None)], "mp4"),
            "TS to MP4"
        );
        assert!(needs_ffmpeg(
            &[
                input(TrackKind::Video, "mp4", None),
                input(TrackKind::Audio, "m4a", None)
            ],
            "mp4"
        ));
        assert!(needs_ffmpeg(&[input(TrackKind::Audio, "m4a", None)], "mp3"));
    }

    #[test]
    fn merge_args() {
        let a = s(&ffmpeg_args(
            &[
                input(TrackKind::Video, "ts", None),
                input(TrackKind::Audio, "ts", Some("en")),
                input(TrackKind::Subtitle, "vtt", Some("fr")),
            ],
            "mp4",
            Path::new("out.mp4"),
        ));
        assert!(a.contains("-i t.ts -i t.ts -i t.vtt"));
        assert!(a.contains("-map 0:v:0 -map 1:a:0 -map 2:0"));
        assert!(a.contains("-c:v copy -c:a copy -bsf:a aac_adtstoasc -c:s mov_text"));
        assert!(a.contains("-metadata:s:s:0 language=fre"));
        assert!(a.contains("-metadata:s:a:0 language=eng"));
        assert!(a.ends_with("out.mp4"));
    }

    #[test]
    fn audio_only_and_mp3() {
        let a = s(&ffmpeg_args(
            &[input(TrackKind::Video, "ts", None)],
            "m4a",
            Path::new("o.m4a"),
        ));
        assert!(a.contains("-map 0:a:0 -vn -c:v copy -c:a copy -bsf:a aac_adtstoasc"));
        let a = s(&ffmpeg_args(
            &[input(TrackKind::Audio, "m4a", None)],
            "mp3",
            Path::new("o.mp3"),
        ));
        assert!(a.contains("-c:a libmp3lame"));
        assert!(!a.contains("copy"));
    }

    #[test]
    fn sync_notes() {
        assert_eq!(sync_note(Some(100.0), Some(100.4)), None);
        assert!(sync_note(Some(100.0), Some(97.0)).is_some());
        assert_eq!(sync_note(Some(10.0), None), None);
    }
}
