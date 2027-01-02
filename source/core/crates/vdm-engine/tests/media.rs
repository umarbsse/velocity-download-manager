//! Streaming-media downloads against synthetic HLS streams; the merge test also
//! builds real HLS and DASH streams with FFmpeg (skipped when FFmpeg is missing).

use std::sync::Arc;
use std::time::Duration;

use vdm_engine::media::plan::MediaSelection;
use vdm_engine::media::{MediaState, TrackKind};
use vdm_engine::{DownloadError, DownloadState, Engine, EngineConfig, MemPersist, Request, Status};
use vdm_testserver::{hls_init_bytes, hls_segment_bytes, TestServer};

fn cfg() -> EngineConfig {
    EngineConfig {
        retry_base: Duration::from_millis(50),
        retry_max: Duration::from_millis(300),
        checkpoint_interval: Duration::from_millis(150),
        ..EngineConfig::default()
    }
}

fn req(url: String) -> Request {
    Request {
        url,
        ..Default::default()
    }
}

fn media_state(
    engine: &Engine,
    url: String,
    dir: &std::path::Path,
    sel: MediaSelection,
    name: &str,
) -> DownloadState {
    let plan = engine.media_plan(&req(url.clone()), &sel).unwrap();
    let mut st = DownloadState::new(url, dir);
    st.id = 1;
    st.file_name = Some(name.into());
    st.max_connections = 4;
    st.media = Some(MediaState::new(plan));
    st
}

fn expected(seed: u64, segs: u64, size: usize) -> Vec<u8> {
    (0..segs)
        .flat_map(|i| hls_segment_bytes(seed, i, size))
        .collect()
}

fn ts() -> MediaSelection {
    MediaSelection {
        container: "ts".into(),
        ..Default::default()
    }
}

#[test]
fn info_lists_variants_and_audio() {
    let s = TestServer::start().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let info = engine
        .media_info(&req(s.url("/hls/master.m3u8?segs=3&size=5000&seed=10")))
        .unwrap();
    assert_eq!(info.kind, "hls");
    assert_eq!(info.variants.len(), 2);
    assert_eq!(info.variants[0].height, Some(1080));
    assert_eq!(info.audio[0].language.as_deref(), Some("en"));
    assert_eq!(info.duration, Some(12.0));
    assert!(!info.drm && !info.live);
}

#[test]
fn clear_ts_stream_is_byte_exact() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let st = media_state(
        &engine,
        s.url("/hls/media.m3u8?segs=12&size=30000&seed=21"),
        d.path(),
        ts(),
        "Episode 1.ts",
    );
    let r = engine.start(st).wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    let path = r.final_path.unwrap();
    assert_eq!(path.file_name().unwrap(), "Episode 1.ts");
    assert!(
        std::fs::read(&path).unwrap() == expected(21, 12, 30000),
        "segments assembled in order"
    );
    assert_eq!(
        std::fs::read_dir(d.path()).unwrap().count(),
        1,
        "temporary parts removed"
    );
}

#[test]
fn aes_128_segments_are_decrypted() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let st = media_state(
        &engine,
        s.url("/hls/media.m3u8?segs=6&size=20001&seed=22&enc=1"),
        d.path(),
        ts(),
        "secret.ts",
    );
    let r = engine.start(st).wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    assert!(std::fs::read(r.final_path.unwrap()).unwrap() == expected(22, 6, 20001));
    let key_requests = s
        .requests()
        .iter()
        .filter(|q| q.uri.starts_with("/hls/key"))
        .count();
    assert_eq!(key_requests, 1, "key fetched once and cached");
}

#[test]
fn fragmented_mp4_init_plus_segments_needs_no_ffmpeg() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let sel = MediaSelection {
        container: "mp4".into(),
        ..Default::default()
    };
    let st = media_state(
        &engine,
        s.url("/hls/media.m3u8?segs=5&size=10000&seed=23&init=1"),
        d.path(),
        sel,
        "clip.mp4",
    );
    let r = engine.start(st).wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    let mut want = hls_init_bytes(23);
    want.extend(expected(23, 5, 10000));
    assert!(std::fs::read(r.final_path.unwrap()).unwrap() == want);
}

#[test]
fn pause_and_resume_after_restart() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let persist = Arc::new(MemPersist::default());
    let engine = Engine::new(cfg(), persist.clone());
    let url = s.url("/hls/media.m3u8?segs=40&size=20000&seed=24&rate=100000");
    let h = engine.start(media_state(&engine, url, d.path(), ts(), "long.ts"));
    std::thread::sleep(Duration::from_millis(1200));
    assert!(h.progress().downloaded > 0);
    h.pause();
    let paused = h.wait();
    assert_eq!(paused.status, Status::Paused, "{:?}", paused.error);
    let p = paused.media.as_ref().unwrap().progress[0];
    assert!(p.done > 0 && p.done < 40, "{p:?}");
    let part = paused.temp_path.as_ref().unwrap().join("track0.ts");
    assert!(
        std::fs::metadata(&part).unwrap().len() >= p.bytes,
        "saved progress never exceeds the file"
    );

    let before = s.requests().len();
    let r = Engine::new(cfg(), Arc::new(MemPersist::default()))
        .start(paused.clone())
        .wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    assert!(std::fs::read(r.final_path.unwrap()).unwrap() == expected(24, 40, 20000));
    let refetched = s
        .requests()
        .iter()
        .skip(before)
        .filter(|q| {
            q.uri
                .strip_prefix("/hls/seg/")
                .and_then(|x| x.split('?').next()?.parse::<usize>().ok())
                .is_some_and(|i| i < p.done)
        })
        .count();
    assert_eq!(refetched, 0, "completed segments are not downloaded again");
}

/// Picture and sound arrive together: what is recorded at a pause is on disk
/// for both, and neither is fetched again afterwards.
#[test]
fn pause_while_two_tracks_are_written() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let url = |seed: u64| {
        s.url(&format!(
            "/hls/media.m3u8?segs=40&size=20000&seed={seed}&rate=100000"
        ))
    };
    let mut st = media_state(&engine, url(41), d.path(), ts(), "two.mkv");
    st.max_connections = 8;
    let mut plan = st.media.take().unwrap().plan;
    let mut sound = engine
        .media_plan(&req(url(42)), &ts())
        .unwrap()
        .tracks
        .remove(0);
    sound.kind = TrackKind::Audio;
    plan.tracks.push(sound);
    plan.container = "mkv".into();
    st.media = Some(MediaState::new(plan));

    let check = |st: &DownloadState| -> Vec<usize> {
        let m = st.media.as_ref().unwrap();
        let dir = st.temp_path.as_ref().unwrap();
        (m.progress.iter().zip([41, 42]).enumerate())
            .map(|(i, (p, seed))| {
                let got = std::fs::read(dir.join(format!("track{i}.ts"))).unwrap();
                let n = p.bytes as usize;
                assert!(got.len() >= n, "track {i}: recorded more than written");
                assert!(got[..n] == expected(seed, 40, 20000)[..n], "track {i}");
                p.done
            })
            .collect()
    };
    let h = engine.start(st);
    std::thread::sleep(Duration::from_millis(700));
    h.pause();
    let paused = h.wait();
    assert_eq!(paused.status, Status::Paused, "{:?}", paused.error);
    let done = check(&paused);
    assert!(done.iter().all(|n| (1..40).contains(n)), "{done:?}");

    // Without FFmpeg it ends at the merge, with both tracks complete.
    let before = s.requests().len();
    let r = Engine::new(cfg(), Arc::new(MemPersist::default()))
        .start(paused)
        .wait();
    assert_eq!(r.error, Some(DownloadError::FfmpegMissing));
    assert_eq!(check(&r), [40, 40]);
    let fetched = s.requests()[before..]
        .iter()
        .filter(|q| q.uri.starts_with("/hls/seg/"))
        .count();
    assert_eq!(fetched, 80 - done.iter().sum::<usize>());
}

#[test]
fn transient_segment_failure_is_retried() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    let st = media_state(
        &engine,
        s.url("/hls/media.m3u8?segs=5&size=5000&seed=25&failseg=2"),
        d.path(),
        ts(),
        "x.ts",
    );
    let r = engine.start(st).wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    assert!(std::fs::read(r.final_path.unwrap()).unwrap() == expected(25, 5, 5000));
}

#[test]
fn drm_live_and_missing_ffmpeg() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    assert!(
        engine
            .media_info(&req(s.url("/hls/media.m3u8?drm=1")))
            .unwrap()
            .drm
    );
    assert_eq!(
        engine.media_plan(&req(s.url("/hls/media.m3u8?drm=1")), &ts()),
        Err(DownloadError::DrmProtected)
    );
    assert_eq!(
        engine.media_plan(&req(s.url("/hls/media.m3u8?live=1")), &ts()),
        Err(DownloadError::LiveStream)
    );
    assert!(
        engine.media_info(&req(s.url("/file/100"))).is_err(),
        "not a manifest"
    );

    // TS → MP4 needs FFmpeg; without it the download fails clearly (parts are kept).
    let sel = MediaSelection {
        container: "mp4".into(),
        ..Default::default()
    };
    let st = media_state(
        &engine,
        s.url("/hls/media.m3u8?segs=2&size=1000&seed=26"),
        d.path(),
        sel,
        "needs-ffmpeg.mp4",
    );
    let r = engine.start(st).wait();
    assert_eq!(r.error, Some(DownloadError::FfmpegMissing));
    assert!(r.temp_path.as_ref().unwrap().join("track0.ts").exists());
}

fn site_state(engine: &Engine, json: &str, dir: &std::path::Path) -> DownloadState {
    let m = vdm_engine::media::site::parse(json).unwrap();
    let page = "https://page.test/v";
    let (plan, _, _) = engine
        .site_plan(&req(page.into()), &m, page, &MediaSelection::default(), 0)
        .unwrap();
    let mut st = DownloadState::new(page, dir);
    st.id = 1;
    st.file_name = Some("v.mp4".into());
    st.media = Some(MediaState::new(plan));
    st
}

/// A server that answers with less than was asked for must not damage the file.
#[test]
fn short_range_answers_are_asked_again() {
    let s = TestServer::start().unwrap();
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(cfg(), Arc::new(MemPersist::default()));
    // The size is not told (Facebook): it is asked for (request 1), and the
    // next two answers are too short.
    let size = 25_000_000;
    let json = format!(
        r#"{{"formats":[{{"format_id":"hd","ext":"mp4","video_ext":"mp4","url":"{}"}}]}}"#,
        s.url(&format!("/file/{size}?seed=31&shortfirst=3"))
    );
    let st = site_state(&engine, &json, d.path());
    assert_eq!(
        st.media.as_ref().unwrap().total_segments(),
        24,
        "comes in pieces of about a megabyte"
    );
    let r = engine.start(st).wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    let got = std::fs::read(r.final_path.unwrap()).unwrap();
    assert!(got == vdm_testserver::expected_bytes(31, 0, 0, size));
}

/// A clip much shorter than the page says is a failure, not a finished video.
#[test]
fn cut_off_video_is_not_reported_as_complete() {
    let Some(ff) = ffmpeg().filter(|f| f.with_file_name("ffprobe.exe").is_file()) else {
        eprintln!("SKIPPED: FFmpeg and ffprobe not found");
        return;
    };
    let site = tempfile::tempdir().unwrap();
    #[rustfmt::skip]
    run_ffmpeg(&ff, site.path(), &[
        "-f", "lavfi", "-i", "testsrc=duration=4:size=160x120:rate=10", "-c:v", "mpeg4", "clip.mp4",
    ]);
    let s = TestServer::start().unwrap();
    s.serve_dir(site.path());
    let engine = Engine::new(
        EngineConfig {
            ffmpeg: Some(ff),
            ..cfg()
        },
        Arc::new(MemPersist::default()),
    );
    for (seconds, ok) in [(4, true), (268, false)] {
        let d = tempfile::tempdir().unwrap();
        let json = format!(
            r#"{{"duration":{seconds},"formats":[{{"format_id":"hd","ext":"mp4","video_ext":"mp4","url":"{}"}}]}}"#,
            s.url("/static/clip.mp4")
        );
        let r = engine.start(site_state(&engine, &json, d.path())).wait();
        assert_eq!(r.status == Status::Completed, ok, "{:?}", r.error);
        if !ok {
            assert!(r.error.unwrap().to_string().contains("incomplete"));
            assert_eq!(
                std::fs::read_dir(d.path()).unwrap().count(),
                0,
                "nothing kept"
            );
            assert_eq!(r.media.unwrap().bytes(), 0, "starts over when resumed");
        }
    }
}

/// ffmpeg.exe from `VDM_TEST_FFMPEG` or PATH; FFmpeg tests are skipped (and say
/// so) when it is missing.
fn ffmpeg() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("VDM_TEST_FFMPEG").map(std::path::PathBuf::from) {
        return p.is_file().then_some(p);
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join("ffmpeg.exe"))
        .find(|p| p.is_file())
}

/// A Windows Media stream over MMS, received by FFmpeg and stored unchanged.
#[test]
fn mms_stream_is_saved_and_reports_errors() {
    let Some(ff) = ffmpeg() else {
        eprintln!("SKIPPED: FFmpeg not found (set VDM_TEST_FFMPEG or put ffmpeg.exe on PATH)");
        return;
    };
    let site = tempfile::tempdir().unwrap();
    #[rustfmt::skip]
    run_ffmpeg(&ff, site.path(), &[
        "-f", "lavfi", "-i", "testsrc=duration=3:size=320x240:rate=15",
        "-f", "lavfi", "-i", "sine=duration=3",
        "-c:v", "wmv2", "-c:a", "wmav2", "-f", "asf", "clip.wmv",
    ]);
    let s = TestServer::start().unwrap();
    s.serve_dir(site.path());
    let d = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        EngineConfig {
            ffmpeg: Some(ff.clone()),
            ..cfg()
        },
        Arc::new(MemPersist::default()),
    );
    let mut st = DownloadState::new(format!("mms://{}/mms/clip.wmv", s.addr()), d.path());
    st.id = 5;
    let r = engine.start(st).wait();
    assert_eq!(r.status, Status::Completed, "{:?}", r.error);
    let path = r.final_path.clone().unwrap();
    assert_eq!(path, d.path().join("clip.wmv"));
    let size = std::fs::metadata(&path).unwrap().len();
    assert!(size > 10_000);
    assert_eq!(r.total_size, Some(size));
    assert_eq!(r.downloaded(), size);
    // Every video frame arrived.
    let frames = |p: &std::path::Path| {
        let o = std::process::Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(p)
            .args(["-map", "0:v", "-f", "framemd5", "-"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter(|l| !l.starts_with('#'))
            .count()
    };
    assert_eq!(frames(&path), frames(&site.path().join("clip.wmv")));

    // No such stream, and no FFmpeg.
    let mut st = DownloadState::new(format!("mmsh://{}/mms/none.wmv", s.addr()), d.path());
    st.id = 6;
    let r = engine.start(st.clone()).wait();
    assert!(
        matches!(r.error, Some(DownloadError::Protocol(_))),
        "{:?}",
        r.error
    );
    let r = Engine::new(cfg(), Arc::new(MemPersist::default()))
        .start(st)
        .wait();
    assert_eq!(r.error, Some(DownloadError::FfmpegMissing));
}

fn run_ffmpeg(ff: &std::path::Path, dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new(ff)
        .current_dir(dir)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn probe(ff: &std::path::Path, file: &std::path::Path) -> Vec<(String, f64)> {
    let probe = ff.with_file_name("ffprobe.exe");
    let out = std::process::Command::new(probe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,codec_name,duration",
            "-of",
            "json",
        ])
        .arg(file)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["streams"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["codec_type"].as_str().unwrap_or("").to_owned(),
                s["duration"]
                    .as_str()
                    .and_then(|d| d.parse().ok())
                    .unwrap_or(0.0),
            )
        })
        .collect()
}

#[test]
fn ffmpeg_merges_separate_audio_and_video_and_converts() {
    let Some(ff) = ffmpeg() else {
        eprintln!("SKIPPED: FFmpeg not found (set VDM_TEST_FFMPEG or put ffmpeg.exe on PATH)");
        return;
    };
    // A real 6-second stream: video-only and audio-only renditions plus a master playlist.
    let site = tempfile::tempdir().unwrap();
    let root = site.path();
    std::fs::create_dir_all(root.join("v")).unwrap();
    std::fs::create_dir_all(root.join("a")).unwrap();
    run_ffmpeg(
        &ff,
        &root.join("v"),
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=25",
            "-t",
            "6",
            "-c:v",
            "mpeg4",
            "-q:v",
            "5",
            // Repeat the codec headers in-band, as real HLS streams do: MPEG-TS
            // cannot carry global extradata, so without this the segments have
            // no frame size and cannot be remuxed (not even by FFmpeg itself).
            "-bsf:v",
            "dump_extra",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_playlist_type",
            "vod",
            "-hls_segment_filename",
            "v%d.ts",
            "index.m3u8",
        ],
    );
    run_ffmpeg(
        &ff,
        &root.join("a"),
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-t",
            "6",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_playlist_type",
            "vod",
            "-hls_segment_filename",
            "a%d.ts",
            "index.m3u8",
        ],
    );
    // Three WebVTT subtitle segments, each with its own header (as HLS packagers write them).
    std::fs::create_dir_all(root.join("s")).unwrap();
    let mut sub_pl = String::from(
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MEDIA-SEQUENCE:0\n",
    );
    for i in 0..3 {
        std::fs::write(
            root.join("s").join(format!("s{i}.vtt")),
            format!(
                "WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:900000,LOCAL:00:00:00.000\n\n00:00:0{a}.200 --> 00:00:0{a}.900\nLine {i}\n",
                a = i * 2
            ),
        )
        .unwrap();
        sub_pl.push_str(&format!("#EXTINF:2.0,\ns{i}.vtt\n"));
    }
    sub_pl.push_str("#EXT-X-ENDLIST\n");
    std::fs::write(root.join("s").join("index.m3u8"), sub_pl).unwrap();
    std::fs::write(
        root.join("master.m3u8"),
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,URI=\"a/index.m3u8\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"Deutsch\",LANGUAGE=\"de\",URI=\"s/index.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=900000,RESOLUTION=320x240,AUDIO=\"aud\",SUBTITLES=\"subs\"\nv/index.m3u8\n",
    )
    .unwrap();
    // The same content as DASH (fragmented MP4 with a SegmentTimeline).
    std::fs::create_dir_all(root.join("d")).unwrap();
    run_ffmpeg(
        &ff,
        &root.join("d"),
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-t",
            "6",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "mpeg4",
            "-q:v",
            "5",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-seg_duration",
            "2",
            "-f",
            "dash",
            "manifest.mpd",
        ],
    );
    let s = TestServer::start().unwrap();
    s.serve_dir(root);
    let url = s.url("/static/master.m3u8");

    let out = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        EngineConfig {
            ffmpeg: Some(ff.clone()),
            ..cfg()
        },
        Arc::new(MemPersist::default()),
    );
    let info = engine.media_info(&req(url.clone())).unwrap();
    assert_eq!(info.subtitles.len(), 1, "{info:?}");
    let sub_id = info.subtitles[0].id.clone();

    let dash = s.url("/static/d/manifest.mpd");
    let cases: [(&str, &str, bool, bool, &str); 7] = [
        // (manifest, container, audio only, subtitles, file name)
        (&url, "mp4", false, true, "merged.mp4"),
        (&url, "mkv", false, true, "merged.mkv"),
        (&url, "webm", false, false, "merged.webm"),
        (&url, "mp3", true, false, "sound.mp3"),
        (&url, "m4a", true, false, "sound.m4a"),
        (&dash, "mp4", false, false, "dash.mp4"),
        (&dash, "mkv", false, false, "dash.mkv"),
    ];
    for (manifest, container, audio_only, subs, name) in cases {
        let sel = MediaSelection {
            container: container.into(),
            audio_only,
            subtitles: if subs { vec![sub_id.clone()] } else { vec![] },
            ..Default::default()
        };
        let st = media_state(&engine, manifest.to_owned(), out.path(), sel, name);
        let r = engine.start(st).wait();
        assert_eq!(r.status, Status::Completed, "{name}: {:?}", r.error);
        let path = r.final_path.clone().unwrap();
        assert_eq!(path.file_name().unwrap(), name);
        let streams = probe(&ff, &path);
        let kinds: Vec<&str> = streams.iter().map(|(k, _)| k.as_str()).collect();
        if audio_only {
            assert_eq!(kinds, ["audio"], "{name}");
        } else {
            assert!(
                kinds.contains(&"video") && kinds.contains(&"audio"),
                "{name}: {kinds:?}"
            );
            assert_eq!(r.note, None, "{name}: audio and video in sync");
        }
        if subs {
            assert!(kinds.contains(&"subtitle"), "{name}: {kinds:?}");
            // All three cues survive, with their original times.
            let srt = out.path().join(format!("{name}.srt"));
            run_ffmpeg(
                &ff,
                out.path(),
                &[
                    "-i",
                    path.to_str().unwrap(),
                    "-map",
                    "0:s:0",
                    srt.to_str().unwrap(),
                ],
            );
            let text = std::fs::read_to_string(&srt).unwrap();
            std::fs::remove_file(&srt).unwrap();
            for i in 0..3 {
                assert!(text.contains(&format!("Line {i}")), "{name}: {text}");
                assert!(
                    text.contains(&format!("00:00:0{},200 -->", i * 2)),
                    "{name}: {text}"
                );
            }
            assert!(!text.contains("WEBVTT"), "{name}: {text}");
        }
        if container == "webm" {
            let codecs = codecs(&ff, &path);
            assert!(
                codecs
                    .iter()
                    .all(|c| ["vp8", "vp9", "av1", "opus", "vorbis"].contains(&c.as_str())),
                "webm codecs: {codecs:?}"
            );
        }
        for (_, d) in streams.iter().filter(|(k, d)| k != "subtitle" && *d > 0.0) {
            assert!((*d - 6.0).abs() < 0.5, "{name}: duration {d}");
        }
    }
    let left: Vec<_> = std::fs::read_dir(out.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 7, "only the final files remain: {left:?}");
}

fn codecs(ff: &std::path::Path, file: &std::path::Path) -> Vec<String> {
    let out = std::process::Command::new(ff.with_file_name("ffprobe.exe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect()
}
