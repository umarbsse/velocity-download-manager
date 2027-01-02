//! Running a media download: parallel segment fetching, in-order assembly,
//! AES-128 decryption, crash-safe progress, then merging.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use curl::easy::Easy;

use super::mux::{self, MuxInput};
use super::{SegmentRef, TrackKind, TrackPlan};
use crate::download::{backoff, configure, Shared};
use crate::error::DownloadError;
use crate::headers::HeadParser;
use crate::types::{now_unix, DownloadState, Status};

/// Largest single segment kept in memory (bigger single files are streamed).
const MAX_SEGMENT: usize = 256 * 1024 * 1024;

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

pub(crate) fn run(sh: Arc<Shared>) -> DownloadState {
    {
        let mut g = sh.lock();
        g.state.status = Status::Downloading;
        g.state.error = None;
        g.state.completed_at = None;
    }
    let result = run_inner(&sh);
    let mut g = sh.lock();
    match result {
        Ok(true) => {}
        Ok(false) => g.state.status = Status::Paused,
        Err(e) => {
            g.state.status = if sh.stopping()
                && matches!(e, DownloadError::MergeFailed(ref m) if m == "cancelled")
            {
                Status::Paused
            } else {
                Status::Failed
            };
            if g.state.status == Status::Failed {
                g.state.error = Some(e);
            }
        }
    }
    let st = g.state.clone();
    drop(g);
    let _ = sh.persist.save(&st);
    st
}

fn save(sh: &Shared) -> Result<(), DownloadError> {
    let st = sh.lock().state.clone();
    sh.persist.save(&st).map_err(DownloadError::Persist)
}

/// Checkpoints of tracks that are written at the same time: a saved state
/// names the progress of all of them, so all files are flushed before it.
#[derive(Default)]
struct Checkpoint {
    files: Mutex<Vec<File>>,
}

impl Checkpoint {
    fn add(&self, f: &File) -> Result<(), DownloadError> {
        let f = f.try_clone().map_err(|e| DownloadError::from_io(&e))?;
        self.files.lock().unwrap_or_else(|p| p.into_inner()).push(f);
        Ok(())
    }

    fn save(&self, sh: &Shared) -> Result<(), DownloadError> {
        // Held until saved, so an older state never replaces a newer one.
        let files = self.files.lock().unwrap_or_else(|p| p.into_inner());
        // Taken first: what is written during the flush is not in it.
        let st = sh.lock().state.clone();
        for f in files.iter() {
            f.sync_data().map_err(|e| DownloadError::from_io(&e))?;
        }
        sh.persist.save(&st).map_err(DownloadError::Persist)
    }
}

/// The download's connections, shared by its tracks. While several still have
/// pieces to fetch each keeps to its share; what one no longer needs goes to
/// the others.
struct Slots {
    max: usize,
    share: Vec<usize>,
    /// Per track: connections in use, and whether pieces are left to fetch.
    tracks: Mutex<Vec<(usize, bool)>>,
}

impl Slots {
    fn new(kinds: &[TrackKind], max: usize) -> Self {
        let max = max.clamp(1, 8);
        // Sound and subtitles are small: a quarter for all of them.
        let videos = kinds.iter().filter(|k| **k == TrackKind::Video).count();
        let others = kinds.len() - videos;
        let (video, other) = match (videos, others) {
            (0, n) | (n, 0) => (max / n.max(1), max / n.max(1)),
            _ => {
                let other = (max / 4 / others).max(1);
                (max.saturating_sub(other * others) / videos, other)
            }
        };
        Self {
            max,
            share: kinds
                .iter()
                .map(|k| if *k == TrackKind::Video { video } else { other }.max(1))
                .collect(),
            tracks: Mutex::new(vec![(0, true); kinds.len()]),
        }
    }

    fn take(&self, track: usize) -> bool {
        let mut t = self.tracks.lock().unwrap_or_else(|p| p.into_inner());
        let used: usize = t.iter().map(|(n, _)| n).sum();
        let others_wait = t
            .iter()
            .enumerate()
            .any(|(i, (n, left))| i != track && *left && *n < self.share[i]);
        let ok = used < self.max && (t[track].0 < self.share[track] || !others_wait);
        if ok {
            t[track].0 += 1;
        }
        ok
    }

    fn give_back(&self, track: usize) {
        let mut t = self.tracks.lock().unwrap_or_else(|p| p.into_inner());
        t[track].0 -= 1;
    }

    /// The track has no more pieces to hand out.
    fn all_taken(&self, track: usize) {
        let mut t = self.tracks.lock().unwrap_or_else(|p| p.into_inner());
        t[track].1 = false;
    }
}

/// Download all tracks at the same time. Returns their files, or `None` when
/// stopped (paused). One that fails ends the others; what they have is kept.
fn download_tracks(
    sh: &Arc<Shared>,
    tracks: &[TrackPlan],
    work: &Path,
) -> Result<Option<Vec<PathBuf>>, DownloadError> {
    let paths: Vec<PathBuf> = tracks
        .iter()
        .enumerate()
        .map(|(ti, t)| work.join(format!("track{ti}.{}", t.ext)))
        .collect();
    let kinds: Vec<TrackKind> = tracks.iter().map(|t| t.kind).collect();
    let max = sh.lock().state.max_connections as usize;
    let slots = Arc::new(Slots::new(&kinds, max));
    let checkpoint = Checkpoint::default();
    let failed = Arc::new(AtomicBool::new(false));
    let results: Vec<Result<bool, DownloadError>> = std::thread::scope(|s| {
        let running: Vec<_> = tracks
            .iter()
            .enumerate()
            .map(|(ti, t)| {
                let (path, failed, checkpoint, slots) = (&paths[ti], &failed, &checkpoint, &slots);
                s.spawn(move || {
                    let r = download_track(sh, ti, t, path, slots, failed, checkpoint);
                    // Done or not: nothing is waiting here any more.
                    slots.all_taken(ti);
                    if r.is_err() {
                        failed.store(true, Ordering::SeqCst);
                    }
                    r
                })
            })
            .collect();
        running
            .into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| {
                    Err(DownloadError::Protocol(
                        "a track stopped unexpectedly".into(),
                    ))
                })
            })
            .collect()
    });
    let mut complete = true;
    for r in results {
        complete &= r?;
    }
    Ok(complete.then_some(paths))
}

fn run_inner(sh: &Arc<Shared>) -> Result<bool, DownloadError> {
    let (plan, name, dest, work_root, id) = {
        let g = sh.lock();
        let st = &g.state;
        let media = st
            .media
            .clone()
            .ok_or_else(|| DownloadError::Invalid("not a media download".into()))?;
        let name = st.file_name.clone().unwrap_or_else(|| "video".into());
        (
            media.plan,
            name,
            st.dest_dir.clone(),
            st.temp_dir.clone().unwrap_or_else(|| st.dest_dir.clone()),
            st.id,
        )
    };
    let stem = Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.clone());
    let work = work_root.join(format!("{stem}.{id}.parts"));
    std::fs::create_dir_all(&work).map_err(|e| DownloadError::from_io(&e))?;
    sh.lock().state.temp_path = Some(work.clone());
    save(sh)?;

    let mut inputs = Vec::new();
    let Some(paths) = download_tracks(sh, &plan.tracks, &work)? else {
        return Ok(false);
    };
    for (ti, (track, path)) in plan.tracks.iter().zip(paths).enumerate() {
        // Subtitle segments each carry a WEBVTT header: join them into one file.
        let path = if track.kind == TrackKind::Subtitle {
            let raw = std::fs::read(&path).map_err(|e| DownloadError::from_io(&e))?;
            let joined = work.join(format!("track{ti}.joined.vtt"));
            std::fs::write(&joined, mux::join_webvtt(&String::from_utf8_lossy(&raw)))
                .map_err(|e| DownloadError::from_io(&e))?;
            joined
        } else {
            path
        };
        inputs.push(MuxInput {
            path,
            kind: track.kind,
            ext: track.ext.clone(),
            language: track.language.clone(),
            codecs: Vec::new(),
        });
    }

    // Assemble into a temporary file next to the destination, then move into place.
    std::fs::create_dir_all(&dest).map_err(|e| DownloadError::from_io(&e))?;
    let out_name = format!("{stem}.{}", plan.container);
    let staging = dest.join(format!("{stem}.{id}.merging.{}", plan.container));
    let mut note = None;
    let mut lengths = None;
    let media_inputs: Vec<MuxInput> = inputs
        .iter()
        .filter(|i| i.kind != TrackKind::Subtitle)
        .cloned()
        .collect();
    if mux::needs_ffmpeg(&inputs, &plan.container) {
        let ffmpeg = sh
            .cfg
            .ffmpeg
            .clone()
            .filter(|p| p.exists())
            .ok_or(DownloadError::FfmpegMissing)?;
        let probe = ffmpeg.with_file_name("ffprobe.exe");
        if plan.container == "webm" && probe.exists() {
            // Copy streams that WebM can hold; convert the rest.
            for i in inputs.iter_mut().filter(|i| i.kind != TrackKind::Subtitle) {
                i.codecs = mux::probe_codecs(&probe, &i.path);
            }
        }
        let args = mux::ffmpeg_args(&inputs, &plan.container, &staging);
        mux::run_ffmpeg(&ffmpeg, &args, &|| sh.stopping())?;
        // Audio/video synchronization check (needs ffprobe next to ffmpeg).
        if probe.exists() && !matches!(plan.container.as_str(), "mp3" | "m4a") {
            lengths = mux::probe_lengths(&probe, &staging);
            note = lengths.and_then(|l| mux::sync_note(l.video, l.audio));
        }
    } else {
        std::fs::rename(&media_inputs[0].path, &staging).map_err(|e| DownloadError::from_io(&e))?;
    }
    // The finished file must be as long as the video: a cut-off one is not kept.
    if let (Some(want), Some(ffmpeg)) = (plan.duration, sh.cfg.ffmpeg.as_ref()) {
        let probe = ffmpeg.with_file_name("ffprobe.exe");
        let got = lengths
            .or_else(|| {
                probe
                    .exists()
                    .then(|| mux::probe_lengths(&probe, &staging))
                    .flatten()
            })
            .and_then(|l| l.whole());
        if got.is_some_and(|got| mux::too_short(got, want)) {
            let _ = std::fs::remove_file(&staging);
            let _ = std::fs::remove_dir_all(&work);
            if let Some(m) = sh.lock().state.media.as_mut() {
                m.progress.iter_mut().for_each(|p| *p = Default::default());
            }
            return Err(DownloadError::MergeFailed(format!(
                "the video is incomplete ({:.0} of {want:.0} seconds)",
                got.unwrap_or(0.0)
            )));
        }
    }
    let final_path = crate::fsutil::finalize_into(
        &staging,
        &dest,
        &crate::sanitize::sanitize_filename(&out_name),
    )
    .map_err(|e| DownloadError::from_io(&e))?;
    let _ = std::fs::remove_dir_all(&work);
    let size = std::fs::metadata(&final_path).map(|m| m.len()).ok();
    let mut g = sh.lock();
    g.state.final_path = Some(final_path);
    g.state.temp_path = None;
    g.state.total_size = size;
    g.state.note = note;
    g.state.status = Status::Completed;
    g.state.completed_at = Some(now_unix());
    Ok(true)
}

fn decrypt(mut data: Vec<u8>, key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>, DownloadError> {
    let n = Aes128CbcDec::new(key.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .map_err(|_| {
            DownloadError::Protocol(
                "segment could not be decrypted (wrong key or corrupt data)".into(),
            )
        })?
        .len();
    data.truncate(n);
    Ok(data)
}

/// Bytes of a piece added to the progress; taken back when dropped, unless kept.
struct Counted<'a> {
    total: &'a AtomicU64,
    mine: std::cell::Cell<u64>,
}

impl<'a> Counted<'a> {
    fn new(total: &'a AtomicU64) -> Self {
        Counted {
            total,
            mine: std::cell::Cell::new(0),
        }
    }
    fn add(&self, n: u64) {
        self.mine.set(self.mine.get() + n);
        self.total.fetch_add(n, Ordering::SeqCst);
    }
    fn keep(self) {
        self.mine.set(0);
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.total.fetch_sub(self.mine.get(), Ordering::SeqCst);
    }
}

struct Fetcher<'a> {
    sh: &'a Shared,
    keys: &'a Mutex<HashMap<String, [u8; 16]>>,
}

impl Fetcher<'_> {
    /// GET `url` (optionally a byte range) into memory.
    fn get(
        &self,
        easy: &mut Easy,
        url: &str,
        range: Option<(u64, u64)>,
    ) -> Result<Vec<u8>, DownloadError> {
        let r = range.map(|(o, l)| format!("bytes={o}-{}", o.saturating_add(l.max(1) - 1)));
        configure(easy, self.sh, url, r, None).map_err(|e| DownloadError::from_curl(&e))?;
        // Pieces are asked for again: do not wait long for a server that does not answer.
        let cfg = &self.sh.cfg;
        easy.connect_timeout(cfg.connect_timeout.min(Duration::from_secs(10)))
            .and_then(|()| easy.low_speed_time(cfg.stall_timeout.min(Duration::from_secs(20))))
            .map_err(|e| DownloadError::from_curl(&e))?;
        let head = RefCell::new(HeadParser::new(url));
        let body = RefCell::new(Vec::new());
        let too_big = AtomicBool::new(false);
        // Shown as progress while the piece arrives; taken back if it fails.
        let counted = Counted::new(&self.sh.buffered);
        let res = {
            let mut t = easy.transfer();
            t.header_function(|l| head.borrow_mut().line(l))
                .map_err(|e| DownloadError::from_curl(&e))?;
            t.write_function(|d| {
                let mut b = body.borrow_mut();
                if b.len() + d.len() > MAX_SEGMENT {
                    too_big.store(true, Ordering::SeqCst);
                    return Ok(0);
                }
                b.extend_from_slice(d);
                counted.add(d.len() as u64);
                Ok(d.len())
            })
            .map_err(|e| DownloadError::from_curl(&e))?;
            t.progress_function(|_, _, _, _| !self.sh.stopping())
                .map_err(|e| DownloadError::from_curl(&e))?;
            t.perform()
        };
        if too_big.load(Ordering::SeqCst) {
            return Err(DownloadError::Protocol("segment too large".into()));
        }
        let status = head
            .borrow()
            .complete
            .as_ref()
            .map(|h| h.status)
            .unwrap_or(0);
        if let Err(e) = res {
            return Err(DownloadError::from_curl(&e));
        }
        if status >= 400 {
            return Err(DownloadError::HttpStatus(status));
        }
        let data = body.into_inner();
        if let Some((offset, length)) = range {
            // The whole file is fine when the whole file was asked for.
            if status == 200 && !(offset == 0 && data.len() as u64 == length) {
                return Err(DownloadError::RangeNotHonored);
            }
            let other_place = head
                .borrow()
                .complete
                .as_ref()
                .and_then(|h| h.content_range())
                .is_some_and(|r| r.start != offset);
            // A short or misplaced piece would damage the file: ask again.
            if other_place || data.len() as u64 != length {
                return Err(DownloadError::Network(format!(
                    "the server sent {} of {length} bytes",
                    data.len()
                )));
            }
        }
        let stop = || self.sh.stopping();
        self.sh.limits.global.consume(data.len() as u64, &stop);
        self.sh.limiter.consume(data.len() as u64, &stop);
        counted.keep();
        Ok(data)
    }

    fn key(&self, easy: &mut Easy, uri: &str) -> Result<[u8; 16], DownloadError> {
        // Held while fetching, so parallel workers request each key only once.
        let mut keys = self.keys.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(k) = keys.get(uri) {
            return Ok(*k);
        }
        let data = self.get(easy, uri, None)?;
        self.sh
            .buffered
            .fetch_sub(data.len() as u64, Ordering::SeqCst);
        let k: [u8; 16] = data
            .as_slice()
            .try_into()
            .map_err(|_| DownloadError::Protocol("AES key is not 16 bytes".into()))?;
        keys.insert(uri.to_owned(), k);
        Ok(k)
    }

    /// Fetch one segment (decrypted), retrying transient errors.
    fn segment(&self, easy: &mut Easy, seg: &SegmentRef) -> Result<Vec<u8>, DownloadError> {
        let mut failures = 0u32;
        loop {
            let attempt = (|| {
                let data = self.get(easy, &seg.url, seg.range.map(|r| (r.offset, r.length)))?;
                match &seg.key {
                    Some(k) => {
                        let raw = data.len() as u64;
                        let plain = self
                            .key(easy, &k.uri)
                            .and_then(|key| decrypt(data, &key, &k.iv.unwrap_or([0; 16])));
                        let len = plain.as_ref().map_or(0, |p| p.len() as u64);
                        self.sh.buffered.fetch_sub(raw - len, Ordering::SeqCst);
                        plain
                    }
                    None => Ok(data),
                }
            })();
            match attempt {
                Ok(d) => return Ok(d),
                Err(e)
                    if (e.is_transient() && failures < self.sh.cfg.max_retries
                        // One server of many may refuse what the next one gives.
                        || matches!(e, DownloadError::HttpStatus(401 | 403)) && failures < 2)
                        && !self.sh.stopping() =>
                {
                    failures += 1;
                    let until = Instant::now() + backoff(&self.sh.cfg, failures, None);
                    while Instant::now() < until && !self.sh.stopping() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

/// Download one track into `path`. Returns false when stopped (paused, or
/// another track `failed`).
fn download_track(
    sh: &Arc<Shared>,
    ti: usize,
    track: &TrackPlan,
    path: &PathBuf,
    slots: &Arc<Slots>,
    failed: &Arc<AtomicBool>,
    checkpoint: &Checkpoint,
) -> Result<bool, DownloadError> {
    let items: Vec<SegmentRef> = track
        .init
        .iter()
        .cloned()
        .chain(track.segments.iter().cloned())
        .collect();
    let (start, bytes) = {
        let g = sh.lock();
        let p = g
            .state
            .media
            .as_ref()
            .map(|m| m.progress[ti])
            .unwrap_or_default();
        (p.done, p.bytes)
    };
    if start >= items.len() {
        return Ok(true);
    }
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(|e| DownloadError::from_io(&e))?;
    // Drop anything written after the last saved checkpoint.
    file.set_len(bytes)
        .map_err(|e| DownloadError::from_io(&e))?;
    file.seek(SeekFrom::Start(bytes))
        .map_err(|e| DownloadError::from_io(&e))?;
    checkpoint.add(&file)?;

    let workers = slots.max.min(items.len() - start);
    let window = workers * 3;
    let next = Arc::new(AtomicUsize::new(start));
    let written = Arc::new(AtomicUsize::new(start));
    // Ends this track's own workers.
    let finished = Arc::new(AtomicBool::new(false));
    let keys = Arc::new(Mutex::new(HashMap::new()));
    let items = Arc::new(items);
    let (tx, rx) = mpsc::channel::<(usize, Result<Vec<u8>, DownloadError>)>();
    let mut handles = Vec::new();
    for _ in 0..workers {
        let (sh, slots, next, written, failed, finished, keys, items, tx) = (
            sh.clone(),
            slots.clone(),
            next.clone(),
            written.clone(),
            failed.clone(),
            finished.clone(),
            keys.clone(),
            items.clone(),
            tx.clone(),
        );
        handles.push(std::thread::spawn(move || {
            let mut easy = Easy::new();
            let f = Fetcher {
                sh: &sh,
                keys: &keys,
            };
            let over = || {
                sh.stopping() || failed.load(Ordering::SeqCst) || finished.load(Ordering::SeqCst)
            };
            while !over() && next.load(Ordering::SeqCst) < items.len() {
                // Bounded memory: stay within a window of the writer.
                let ahead = next.load(Ordering::SeqCst) >= written.load(Ordering::SeqCst) + window;
                if ahead || !slots.take(ti) {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                let idx = next.fetch_add(1, Ordering::SeqCst);
                if idx + 1 >= items.len() {
                    slots.all_taken(ti);
                }
                let r = items.get(idx).map(|item| {
                    sh.alive.fetch_add(1, Ordering::SeqCst);
                    let r = f.segment(&mut easy, item);
                    sh.alive.fetch_sub(1, Ordering::SeqCst);
                    r
                });
                slots.give_back(ti);
                let Some(r) = r else { break };
                if tx.send((idx, r)).is_err() {
                    break;
                }
            }
        }));
    }
    drop(tx);

    let mut pending: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    let mut done = start;
    let mut total_bytes = bytes;
    let mut last_save = Instant::now();
    let mut error = None;
    while done < items.len() {
        if sh.stopping() || failed.load(Ordering::SeqCst) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok((idx, Ok(data))) => {
                pending.insert(idx, data);
            }
            // Requests aborted because the user paused are not failures.
            Ok((_, Err(_))) if sh.stopping() => break,
            Ok((_, Err(e))) => {
                error = Some(e);
                failed.store(true, Ordering::SeqCst);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        while let Some(data) = pending.remove(&done) {
            if let Err(e) = file.write_all(&data) {
                sh.buffered.fetch_sub(data.len() as u64, Ordering::SeqCst);
                error = Some(DownloadError::from_io(&e));
                failed.store(true, Ordering::SeqCst);
                break;
            }
            done += 1;
            total_bytes += data.len() as u64;
            sh.buffered.fetch_sub(data.len() as u64, Ordering::SeqCst);
            written.store(done, Ordering::SeqCst);
            if let Some(m) = sh.lock().state.media.as_mut() {
                m.progress[ti].done = done;
                m.progress[ti].bytes = total_bytes;
            }
        }
        if error.is_some() {
            break;
        }
        if last_save.elapsed() >= sh.cfg.checkpoint_interval {
            // Flushes first, then records: the saved progress never exceeds the file.
            if let Err(e) = checkpoint.save(sh) {
                error = Some(e);
                failed.store(true, Ordering::SeqCst);
                break;
            }
            last_save = Instant::now();
        }
    }
    finished.store(true, Ordering::SeqCst); // releases any waiting workers
    for h in handles {
        let _ = h.join();
    }
    // Pieces that arrived but were not written are not progress.
    let unwritten: usize = pending.values().map(Vec::len).sum::<usize>()
        + rx.try_iter()
            .filter_map(|(_, r)| r.ok())
            .map(|d| d.len())
            .sum::<usize>();
    sh.buffered.fetch_sub(unwritten as u64, Ordering::SeqCst);
    let saved = checkpoint.save(sh);
    if let Some(e) = error {
        return Err(e);
    }
    saved?;
    Ok(done >= items.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;

    #[test]
    fn connections_go_where_they_are_needed() {
        let (v, a) = (TrackKind::Video, TrackKind::Audio);
        let fill = |s: &Slots, t| (0..20).filter(|_| s.take(t)).count();
        let s = Slots::new(&[v, a], 8);
        assert_eq!((fill(&s, 0), fill(&s, 1)), (6, 2), "each its share");
        // The video has handed out its last piece: the sound gets what it frees.
        s.all_taken(0);
        (0..5).for_each(|_| s.give_back(0));
        assert_eq!(fill(&s, 1), 5);
        // Never more than allowed, and never none.
        assert_eq!(fill(&Slots::new(&[a], 32), 0), 8);
        let one = Slots::new(&[v, a], 1);
        assert_eq!((fill(&one, 0), fill(&one, 1)), (1, 0));
        one.give_back(0);
        assert_eq!(fill(&one, 1), 1);
    }

    #[test]
    fn aes_128_cbc_round_trip() {
        let key = [7u8; 16];
        let iv = [9u8; 16];
        let plain = b"segment payload that is not a multiple of sixteen".to_vec();
        let enc = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert_ne!(enc, plain);
        assert_eq!(decrypt(enc.clone(), &key, &iv).unwrap(), plain);
        // A wrong key yields either a padding error or different bytes, never the plaintext.
        assert_ne!(decrypt(enc, &[0u8; 16], &iv).ok(), Some(plain));
    }
}
