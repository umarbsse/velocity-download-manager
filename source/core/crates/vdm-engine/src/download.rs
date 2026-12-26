//! Download coordinator and connection workers.
//!
//! One coordinator thread per download, one worker thread per connection. Each
//! worker owns a libcurl easy handle for its whole life, so its connection is
//! reused across the segments it works on.
//!
//! Crash-safety contract (see docs/ARCHITECTURE.md):
//! 1. snapshot segment `pos` values (bytes already handed to the OS),
//! 2. `FlushFileBuffers` the part file,
//! 3. save the snapshot in one transaction.
//!
//! The store can therefore under-report progress, never over-report it.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use curl::easy::{Auth, Easy, IpResolve, List, SslOpt};

use crate::checksum::hash_file;
use crate::error::DownloadError;
use crate::fsutil;
use crate::headers::{choose_filename, Head, HeadParser};
use crate::limits::{host_of, network_epoch, Limits, RateLimiter};
use crate::persist::Persist;
use crate::proxy::{bypassed, system_proxy_for, ProxyConfig};
use crate::segment::{validate_tiling, Claim, SegTable, DEFAULT_ALIGN};
use crate::types::{now_unix, DownloadState, Segment, Status, Validators, UNKNOWN_END};

/// The longest time received bytes stay in memory before they are written.
const FLUSH_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IpMode {
    Any,
    V4,
    V6,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub connect_timeout: Duration,
    /// Abort a connection that receives nothing for this long.
    pub stall_timeout: Duration,
    /// Consecutive failures without progress before a download fails.
    pub max_retries: u32,
    pub retry_base: Duration,
    pub retry_max: Duration,
    pub checkpoint_interval: Duration,
    /// Minimum bytes for each half of a split.
    pub min_split: u64,
    /// Per-connection write buffer.
    pub write_buffer: usize,
    /// Bytes re-downloaded and compared when resuming without validators.
    pub overlap_check: u64,
    pub verify_tls: bool,
    pub user_agent: String,
    pub ip_mode: IpMode,
    pub proxy: ProxyConfig,
    /// ffmpeg.exe used to merge/convert media (ffprobe.exe is looked up next to it).
    pub ffmpeg: Option<PathBuf>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            connect_timeout: Duration::from_secs(30),
            stall_timeout: Duration::from_secs(60),
            max_retries: 20,
            retry_base: Duration::from_secs(1),
            retry_max: Duration::from_secs(30),
            checkpoint_interval: Duration::from_secs(2),
            min_split: 256 * 1024,
            write_buffer: 1024 * 1024,
            overlap_check: 16 * 1024,
            verify_tls: true,
            user_agent: format!("VelocityDM/{}", env!("CARGO_PKG_VERSION")),
            ip_mode: IpMode::Any,
            proxy: ProxyConfig::None,
            ffmpeg: None,
        }
    }
}

/// Live progress for UIs.
#[derive(Debug, Clone)]
pub struct Progress {
    pub id: i64,
    pub status: Status,
    pub file_name: Option<String>,
    pub total: Option<u64>,
    pub downloaded: u64,
    pub connections: usize,
    /// Segments sorted by start, with whether a connection is working on each.
    pub segments: Vec<(Segment, bool)>,
}

/// Result of [`Engine::fetch`].
#[derive(Debug, Clone, Default)]
pub struct Fetched {
    pub status: u32,
    pub final_url: String,
    /// Sanitized name from the server's answer or the address.
    pub file_name: String,
    pub content_type: Option<String>,
    /// Full size of the resource, when the server said.
    pub size: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub body: Vec<u8>,
    /// The body was longer than `max_body`.
    pub truncated: bool,
}

pub struct Engine {
    cfg: EngineConfig,
    persist: Arc<dyn Persist>,
    limits: Arc<Limits>,
}

impl Engine {
    pub fn new(cfg: EngineConfig, persist: Arc<dyn Persist>) -> Self {
        Engine {
            cfg,
            persist,
            limits: Arc::new(Limits::default()),
        }
    }

    /// Use limits shared with other engines (global speed, per-host connections).
    pub fn with_limits(cfg: EngineConfig, persist: Arc<dyn Persist>, limits: Arc<Limits>) -> Self {
        Engine {
            cfg,
            persist,
            limits,
        }
    }

    pub fn limits(&self) -> &Arc<Limits> {
        &self.limits
    }

    /// The same settings and limits, saving progress elsewhere.
    pub fn with_persist(&self, persist: Arc<dyn Persist>) -> Self {
        Engine::with_limits(self.cfg.clone(), persist, self.limits.clone())
    }

    fn make_shared(&self, state: DownloadState) -> Arc<Shared> {
        self.make_shared_with(state, self.cfg.clone())
    }

    fn make_shared_with(&self, mut state: DownloadState, cfg: EngineConfig) -> Arc<Shared> {
        state.max_connections = state.max_connections.clamp(1, 32);
        let own_rate = state.speed_limit.unwrap_or(0);
        let min_split = cfg.min_split;
        Arc::new(Shared {
            cfg,
            persist: self.persist.clone(),
            limits: self.limits.clone(),
            limiter: RateLimiter::new(own_rate),
            inner: Mutex::new(Inner {
                table: SegTable::new(Vec::new(), min_split, DEFAULT_ALIGN),
                state,
                fatal: None,
                verify_at: HashSet::new(),
                probe: ProbeState::Pending,
            }),
            probe_cv: Condvar::new(),
            file: Mutex::new(None),
            stop: AtomicBool::new(false),
            alive: AtomicUsize::new(0),
            buffered: Default::default(),
        })
    }

    /// Has the file on the server changed since `state` was downloaded? Compares
    /// size, ETag and Last-Modified (FTP: size and modification time). Downloads
    /// at most a few bytes.
    pub fn check_remote(&self, state: &DownloadState) -> Result<bool, DownloadError> {
        let sh = self.make_shared(state.clone());
        let mut easy = Easy::new();
        if is_ftp(&state.request.url) {
            let (size, mtime) = ftp_stat(&mut easy, &sh, &state.request.url)?;
            let lm = &state.validators.last_modified;
            return Ok(
                size != state.total_size || (lm.is_some() && mtime.map(|m| m.to_string()) != *lm)
            );
        }
        let url = state
            .final_url
            .clone()
            .unwrap_or_else(|| state.request.url.clone());
        configure(&mut easy, &sh, &url, Some("bytes=0-0".into()), None)
            .map_err(|e| DownloadError::from_curl(&e))?;
        let head = RefCell::new(HeadParser::new(&url));
        let res = {
            let mut t = easy.transfer();
            let setup = t
                .header_function(|l| head.borrow_mut().line(l))
                // Stop after the headers: a server ignoring Range must not send the whole file.
                .and_then(|_| t.write_function(|_| Ok(0)));
            match setup {
                Ok(()) => t.perform(),
                Err(e) => Err(e),
            }
        };
        let Some(h) = head.into_inner().complete else {
            return Err(match res {
                Err(e) => DownloadError::from_curl(&e),
                Ok(()) => DownloadError::Protocol("no response head".into()),
            });
        };
        if h.status >= 400 {
            return Err(DownloadError::HttpStatus(h.status));
        }
        let total = if h.status == 206 {
            h.content_range().and_then(|c| c.total)
        } else {
            h.content_length()
        };
        let differs = |a: Option<&str>, b: &Option<String>| matches!((a, b.as_deref()), (Some(x), Some(y)) if x != y);
        Ok(
            matches!((total, state.total_size), (Some(a), Some(b)) if a != b)
                || differs(h.get("etag"), &state.validators.etag)
                || differs(h.get("last-modified"), &state.validators.last_modified),
        )
    }

    /// One HTTP request for the site grabber, with the request's headers,
    /// cookies and credentials. `max_body` = 0 reads only the response head
    /// (a `Range: bytes=0-0` GET, which servers answer more reliably than
    /// HEAD); otherwise the body is read up to `max_body` bytes. HTTP error
    /// statuses are returned, not turned into errors.
    pub fn fetch(
        &self,
        request: &crate::types::Request,
        url: &str,
        max_body: usize,
    ) -> Result<Fetched, DownloadError> {
        let mut st = DownloadState::new(url, std::env::temp_dir());
        st.request = request.clone();
        let sh = self.make_shared(st);
        let mut easy = Easy::new();
        let range = (max_body == 0).then(|| "bytes=0-0".to_owned());
        configure(&mut easy, &sh, url, range, None).map_err(|e| DownloadError::from_curl(&e))?;
        let head = RefCell::new(HeadParser::new(url));
        let body = RefCell::new(Vec::new());
        let truncated = std::cell::Cell::new(false);
        let res = {
            let mut t = easy.transfer();
            t.header_function(|l| head.borrow_mut().line(l))
                .map_err(|e| DownloadError::from_curl(&e))?;
            t.write_function(|d| {
                let mut b = body.borrow_mut();
                if b.len() + d.len() > max_body {
                    truncated.set(true);
                    return Ok(0);
                }
                b.extend_from_slice(d);
                Ok(d.len())
            })
            .map_err(|e| DownloadError::from_curl(&e))?;
            t.perform()
        };
        let h = head.into_inner();
        let Some(c) = h.complete else {
            return Err(match res {
                Err(e) => DownloadError::from_curl(&e),
                Ok(()) => DownloadError::Protocol("no response head".into()),
            });
        };
        if let Err(e) = res {
            if !truncated.get() {
                return Err(DownloadError::from_curl(&e));
            }
        }
        let size = if c.status == 206 {
            c.content_range().and_then(|r| r.total)
        } else if max_body == 0 || !truncated.get() {
            c.content_length()
        } else {
            None
        };
        let get = |n: &str| c.get(n).map(str::to_owned);
        Ok(Fetched {
            status: c.status,
            file_name: crate::headers::choose_filename(&c, &h.effective_url, url),
            final_url: h.effective_url,
            content_type: get("content-type"),
            size,
            etag: get("etag"),
            last_modified: get("last-modified"),
            body: if max_body == 0 {
                Vec::new()
            } else {
                body.into_inner()
            },
            truncated: max_body > 0 && truncated.get(),
        })
    }

    /// GET a (small) text resource such as a manifest, with the request's
    /// headers, cookies and credentials. Returns the body and final URL.
    pub fn fetch_text(
        &self,
        request: &crate::types::Request,
        url: &str,
    ) -> Result<(String, String), DownloadError> {
        let mut st = DownloadState::new(url, std::env::temp_dir());
        st.request = request.clone();
        let sh = self.make_shared(st);
        let mut easy = Easy::new();
        configure(&mut easy, &sh, url, None, None).map_err(|e| DownloadError::from_curl(&e))?;
        // Someone is waiting for the menu: a server that does not answer is given up early.
        easy.connect_timeout(self.cfg.connect_timeout.min(Duration::from_secs(10)))
            .and_then(|()| easy.low_speed_time(self.cfg.stall_timeout.min(Duration::from_secs(15))))
            .map_err(|e| DownloadError::from_curl(&e))?;
        let head = RefCell::new(HeadParser::new(url));
        let body = RefCell::new(Vec::new());
        let res = {
            let mut t = easy.transfer();
            t.header_function(|l| head.borrow_mut().line(l))
                .map_err(|e| DownloadError::from_curl(&e))?;
            t.write_function(|d| {
                let mut b = body.borrow_mut();
                if b.len() + d.len() > 16 * 1024 * 1024 {
                    return Ok(0);
                }
                b.extend_from_slice(d);
                Ok(d.len())
            })
            .map_err(|e| DownloadError::from_curl(&e))?;
            t.perform()
        };
        let h = head.into_inner();
        res.map_err(|e| DownloadError::from_curl(&e))?;
        if let Some(c) = &h.complete {
            if c.status >= 400 {
                return Err(DownloadError::HttpStatus(c.status));
            }
        }
        Ok((
            String::from_utf8_lossy(&body.into_inner()).into_owned(),
            h.effective_url,
        ))
    }

    /// HTTP status for a few bytes at `offset`; `None` when there is no answer.
    pub fn part_status(
        &self,
        request: &crate::types::Request,
        url: &str,
        offset: u64,
    ) -> Option<u32> {
        let mut st = DownloadState::new(url, std::env::temp_dir());
        st.request = request.clone();
        let sh = self.make_shared(st);
        let mut easy = Easy::new();
        let range = format!("bytes={offset}-{}", offset + 99);
        configure(&mut easy, &sh, url, Some(range), None).ok()?;
        easy.timeout(Duration::from_secs(8)).ok()?;
        let head = RefCell::new(HeadParser::new(url));
        {
            let mut t = easy.transfer();
            t.header_function(|l| head.borrow_mut().line(l)).ok()?;
            // Enough: a server that sends the whole file is cut off.
            t.write_function(|d| Ok(if d.len() > 100 { 0 } else { d.len() }))
                .ok()?;
            let _ = t.perform();
        }
        head.into_inner().complete.map(|h| h.status)
    }

    /// Size of `url` from a one-byte range request; `None` when the server does
    /// not answer ranges or does not tell the size.
    pub fn ranged_size(&self, request: &crate::types::Request, url: &str) -> Option<u64> {
        let mut st = DownloadState::new(url, std::env::temp_dir());
        st.request = request.clone();
        let sh = self.make_shared(st);
        let mut easy = Easy::new();
        configure(&mut easy, &sh, url, Some("bytes=0-0".into()), None).ok()?;
        let head = RefCell::new(HeadParser::new(url));
        {
            let mut got = 0;
            let mut t = easy.transfer();
            t.header_function(|l| head.borrow_mut().line(l)).ok()?;
            // A server that ignores the range is cut off after a little data.
            t.write_function(|d| {
                got += d.len();
                Ok(if got > 64 * 1024 { 0 } else { d.len() })
            })
            .ok()?;
            let _ = t.perform();
        }
        let h = head.into_inner().complete?;
        (h.status == 206)
            .then(|| h.content_range())
            .flatten()?
            .total
            .filter(|&n| n > 0)
    }

    /// Qualities, audio and subtitle tracks offered by an HLS/DASH manifest.
    pub fn media_info(
        &self,
        request: &crate::types::Request,
    ) -> Result<crate::media::plan::MediaInfo, DownloadError> {
        crate::media::plan::media_info(
            &EngineFetch {
                engine: self,
                request,
            },
            &request.url,
        )
    }

    /// Resolve a selection into the tracks and segments to download.
    pub fn media_plan(
        &self,
        request: &crate::types::Request,
        sel: &crate::media::plan::MediaSelection,
    ) -> Result<crate::media::MediaPlan, DownloadError> {
        crate::media::plan::media_plan(
            &EngineFetch {
                engine: self,
                request,
            },
            &request.url,
            sel,
        )
    }

    /// Plan a site video (described by yt-dlp); HLS formats are read with `request`'s headers.
    pub fn site_plan(
        &self,
        request: &crate::types::Request,
        media: &crate::media::site::SiteMedia,
        page_url: &str,
        sel: &crate::media::plan::MediaSelection,
        now: i64,
    ) -> Result<crate::media::site::SitePlan, DownloadError> {
        crate::media::site::site_plan(
            &EngineFetch {
                engine: self,
                request,
            },
            media,
            page_url,
            sel,
            now,
        )
    }

    /// Fresh addresses for a site video's plan (see `site::refreshed_plan`).
    pub fn site_refresh(
        &self,
        request: &crate::types::Request,
        media: &crate::media::site::SiteMedia,
        old: &crate::media::MediaPlan,
        source: &crate::media::site::SiteSource,
        now: i64,
    ) -> Result<crate::media::site::RefreshedPlan, DownloadError> {
        crate::media::site::refreshed_plan(
            &EngineFetch {
                engine: self,
                request,
            },
            media,
            old,
            source,
            now,
        )
    }

    /// Start (or resume) a download on a background thread.
    pub fn start(&self, state: DownloadState) -> DownloadHandle {
        self.start_with(state, None)
    }

    /// Like [`Engine::start`], with another number of retries than the engine's own.
    pub fn start_with(&self, state: DownloadState, max_retries: Option<u32>) -> DownloadHandle {
        let mut cfg = self.cfg.clone();
        if let Some(n) = max_retries {
            cfg.max_retries = n;
        }
        let shared = self.make_shared_with(state, cfg);
        let s2 = shared.clone();
        let thread = std::thread::Builder::new()
            .name("vdm-download".into())
            .spawn(move || coordinate(s2))
            .map_err(|e| e.to_string());
        DownloadHandle {
            shared,
            thread: Some(thread),
        }
    }
}

struct EngineFetch<'a> {
    engine: &'a Engine,
    request: &'a crate::types::Request,
}

impl crate::media::plan::Fetch for EngineFetch<'_> {
    fn fetch(&self, url: &str) -> Result<(String, String), DownloadError> {
        // One slow or failed answer must not cost the whole video.
        let mut tries = 0;
        loop {
            match self.engine.fetch_text(self.request, url) {
                Err(e) if e.is_transient() && tries < 2 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(400 * tries));
                }
                r => return r,
            }
        }
    }
    fn size(&self, url: &str) -> Option<u64> {
        self.engine.ranged_size(self.request, url)
    }
}

pub struct DownloadHandle {
    shared: Arc<Shared>,
    thread: Option<Result<JoinHandle<DownloadState>, String>>,
}

impl DownloadHandle {
    /// Change this download's speed limit while it runs (`None` = unlimited).
    pub fn set_speed_limit(&self, bytes_per_sec: Option<u64>) {
        self.shared.limiter.set_rate(bytes_per_sec.unwrap_or(0));
        self.shared.lock().state.speed_limit = bytes_per_sec;
    }

    /// Change user-editable fields (description, completion options) while the
    /// download runs; saved with its next checkpoint.
    pub fn edit(&self, f: impl FnOnce(&mut DownloadState)) {
        f(&mut self.shared.lock().state);
    }

    /// Ask the download to stop; it saves a checkpoint and ends as `Paused`.
    pub fn pause(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }

    pub fn is_finished(&self) -> bool {
        match &self.thread {
            Some(Ok(t)) => t.is_finished(),
            _ => true,
        }
    }

    pub fn progress(&self) -> Progress {
        let g = self.shared.lock();
        if let Some(m) = &g.state.media {
            let (done, total_segs, bytes) = (m.done_segments(), m.total_segments(), m.bytes());
            // Estimate the size from the average segment so far.
            let total = (done > 0)
                .then(|| bytes / done as u64 * total_segs as u64)
                .filter(|t| *t >= bytes);
            return Progress {
                id: g.state.id,
                status: g.state.status,
                file_name: g.state.file_name.clone(),
                total: if done >= total_segs {
                    Some(bytes)
                } else {
                    total
                },
                // Pieces on their way count too, so the numbers move steadily.
                downloaded: bytes + self.shared.buffered.load(Ordering::SeqCst),
                connections: self.shared.alive.load(Ordering::SeqCst),
                segments: Vec::new(),
            };
        }
        Progress {
            id: g.state.id,
            status: g.state.status,
            file_name: g.state.file_name.clone(),
            total: g.state.total_size,
            downloaded: g.table.downloaded(),
            connections: g.table.active(),
            segments: g.table.view(),
        }
    }

    /// Wait for the download to end and return its final state.
    pub fn wait(mut self) -> DownloadState {
        match self.thread.take() {
            Some(Ok(t)) => match t.join() {
                Ok(s) => s,
                Err(_) => self.failed_state("download thread panicked"),
            },
            Some(Err(e)) => self.failed_state(&format!("could not start download thread: {e}")),
            None => self.failed_state("download already waited on"),
        }
    }

    fn failed_state(&self, msg: &str) -> DownloadState {
        let mut s = self.shared.lock().state.clone();
        s.status = Status::Failed;
        s.error = Some(DownloadError::Io(msg.to_owned()));
        let _ = self.shared.persist.save(&s);
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeState {
    Pending,
    Ready,
    /// Resumed from a checkpoint; no probe needed.
    Skipped,
}

pub(crate) struct Inner {
    pub(crate) state: DownloadState,
    table: SegTable,
    fatal: Option<DownloadError>,
    /// Segment positions holding data from an earlier session that must be
    /// verified by overlap comparison (no validators available).
    verify_at: HashSet<u64>,
    probe: ProbeState,
}

pub(crate) struct Shared {
    pub(crate) cfg: EngineConfig,
    pub(crate) persist: Arc<dyn Persist>,
    pub(crate) limits: Arc<Limits>,
    /// This download's own speed limit.
    pub(crate) limiter: RateLimiter,
    inner: Mutex<Inner>,
    probe_cv: Condvar,
    file: Mutex<Option<Arc<File>>>,
    stop: AtomicBool,
    pub(crate) alive: AtomicUsize,
    /// Media bytes received but not yet written in order.
    pub(crate) buffered: std::sync::atomic::AtomicU64,
}

impl Inner {
    /// Bytes received by a transfer the engine does not do itself (FFmpeg).
    pub(crate) fn set_received(&mut self, bytes: u64) {
        let segs = vec![Segment {
            start: 0,
            end: if bytes == 0 { UNKNOWN_END } else { bytes },
            pos: bytes,
        }];
        self.table = SegTable::new(segs.clone(), 1, DEFAULT_ALIGN);
        self.state.segments = segs;
    }
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn file(&self) -> Option<Arc<File>> {
        self.file.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn set_fatal(&self, e: DownloadError) {
        let mut g = self.lock();
        if g.fatal.is_none() {
            g.fatal = Some(e);
        }
        drop(g);
        self.stop.store(true, Ordering::SeqCst);
        self.probe_cv.notify_all();
    }

    /// Claim work for `worker`. Non-resumable downloads always restart from 0.
    fn claim(&self, worker: usize) -> Option<Claim> {
        let mut g = self.lock();
        let c = g.table.claim(worker)?;
        if !g.state.resumable {
            g.table.rewind(c.idx);
            return Some(Claim { from: 0, ..c });
        }
        Some(c)
    }

    fn release(&self, idx: usize) {
        self.lock().table.release(idx);
    }

    /// Flush then persist (see module docs for the ordering guarantee).
    fn checkpoint(&self) -> Result<(), DownloadError> {
        let snap = {
            let g = self.lock();
            let mut s = g.state.clone();
            s.segments = g.table.snapshot();
            s
        };
        if let Some(f) = self.file() {
            f.sync_data().map_err(|e| DownloadError::from_io(&e))?;
        }
        self.persist.save(&snap).map_err(DownloadError::Persist)
    }

    /// Called by the probe connection once the final response head is known.
    fn setup_from_probe(
        &self,
        head: &Head,
        effective_url: &str,
        worker: usize,
    ) -> Result<Claim, DownloadError> {
        let g = self.lock();
        let (total, resumable) = match head.status {
            206 => {
                let cr = head.content_range().ok_or_else(|| {
                    DownloadError::Protocol("206 without a valid Content-Range".into())
                })?;
                if cr.start != 0 {
                    return Err(DownloadError::Protocol(format!(
                        "asked for byte 0, got {}",
                        cr.start
                    )));
                }
                (cr.total, cr.total.is_some())
            }
            _ => (head.content_length(), false),
        };

        let validators = Validators {
            etag: head.get("etag").map(str::to_owned),
            last_modified: head.get("last-modified").map(str::to_owned),
        };
        let content_type = head.get("content-type").map(str::to_owned);
        drop(g);
        self.setup_common(
            total,
            resumable,
            validators,
            content_type,
            effective_url,
            head,
            worker,
        )
    }

    /// Create the part file and the first segment once size and range support are known.
    #[allow(clippy::too_many_arguments)]
    fn setup_common(
        &self,
        total: Option<u64>,
        resumable: bool,
        validators: Validators,
        content_type: Option<String>,
        effective_url: &str,
        head: &Head,
        worker: usize,
    ) -> Result<Claim, DownloadError> {
        let mut g = self.lock();
        let st = &mut g.state;
        st.total_size = total;
        st.resumable = resumable;
        st.validators = validators;
        st.content_type = content_type;
        st.final_url = Some(effective_url.to_owned());
        if !st.user_file_name || st.file_name.is_none() {
            st.file_name = Some(choose_filename(head, effective_url, &st.request.url));
        }
        let name = st
            .file_name
            .clone()
            .unwrap_or_else(|| crate::sanitize::FALLBACK_NAME.into());
        let temp_dir = st.temp_dir.clone().unwrap_or_else(|| st.dest_dir.clone());
        std::fs::create_dir_all(&temp_dir).map_err(|e| DownloadError::from_io(&e))?;
        if let Some(total) = total {
            let available =
                fsutil::free_space(&temp_dir).map_err(|e| DownloadError::from_io(&e))?;
            if available < total {
                return Err(DownloadError::InsufficientSpace {
                    needed: total,
                    available,
                });
            }
        }
        let temp_path = temp_dir.join(format!("{name}.{}.vdmpart", st.id));
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp_path)
            .map_err(|e| DownloadError::from_io(&e))?;
        if let (true, Some(total)) = (resumable, total) {
            fsutil::set_sparse(&f).map_err(|e| DownloadError::from_io(&e))?;
            f.set_len(total).map_err(|e| DownloadError::from_io(&e))?;
        }
        st.temp_path = Some(temp_path);
        let end = total.unwrap_or(UNKNOWN_END);
        g.table = SegTable::new(
            vec![Segment {
                start: 0,
                end,
                pos: 0,
            }],
            self.cfg.min_split,
            DEFAULT_ALIGN,
        );
        let claim = g.table.assign(0, worker);
        g.probe = ProbeState::Ready;
        let mut snap = g.state.clone();
        snap.segments = g.table.snapshot();
        drop(g);
        *self.file.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(f));
        self.persist.save(&snap).map_err(DownloadError::Persist)?;
        self.probe_cv.notify_all();
        Ok(claim)
    }
}

// ---------------------------------------------------------------------------
// Coordinator
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Job {
    Probe,
    Work(Claim),
    Next,
}

/// Try to reuse an earlier checkpoint. Returns false if a fresh start is needed.
fn prepare_resume(sh: &Shared) -> bool {
    let mut g = sh.lock();
    let st = &g.state;
    let (Some(total), Some(temp)) = (st.total_size, st.temp_path.clone()) else {
        return false;
    };
    if !st.resumable || st.segments.is_empty() || validate_tiling(&st.segments, total).is_err() {
        return false;
    }
    let Ok(f) = OpenOptions::new().read(true).write(true).open(&temp) else {
        return false;
    };
    if f.metadata().map(|m| m.len()).unwrap_or(0) != total {
        return false;
    }
    let segments = st.segments.clone();
    let overlap = sh.cfg.overlap_check;
    let verify: HashSet<u64> = if st.validators.is_empty() {
        segments
            .iter()
            .filter(|s| !s.is_done() && s.pos - s.start >= overlap)
            .map(|s| s.pos)
            .collect()
    } else {
        HashSet::new()
    };
    g.table = SegTable::new(segments, sh.cfg.min_split, DEFAULT_ALIGN);
    g.verify_at = verify;
    g.probe = ProbeState::Skipped;
    drop(g);
    *sh.file.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(f));
    true
}

fn reset_for_fresh_start(sh: &Shared) {
    let mut g = sh.lock();
    if let Some(p) = g.state.temp_path.take() {
        let _ = std::fs::remove_file(p);
    }
    let st = &mut g.state;
    st.segments.clear();
    st.total_size = None;
    st.resumable = false;
    st.validators = Validators::default();
    st.final_url = None;
    g.probe = ProbeState::Pending;
}

fn spawn_worker(sh: &Arc<Shared>, id: usize, job: Job) -> Option<JoinHandle<()>> {
    sh.alive.fetch_add(1, Ordering::SeqCst);
    let s = sh.clone();
    match std::thread::Builder::new()
        .name(format!("vdm-conn-{id}"))
        .spawn(move || worker(s, id, job))
    {
        Ok(h) => Some(h),
        Err(e) => {
            sh.alive.fetch_sub(1, Ordering::SeqCst);
            if id == 0 {
                sh.set_fatal(DownloadError::Io(format!(
                    "could not start connection thread: {e}"
                )));
            }
            None
        }
    }
}

fn coordinate(sh: Arc<Shared>) -> DownloadState {
    if sh.lock().state.media.is_some() {
        return crate::media::run::run(sh);
    }
    if crate::media::mms::is_mms(&sh.lock().state.request.url) {
        return crate::media::mms::run(sh);
    }
    {
        let mut g = sh.lock();
        g.state.status = Status::Downloading;
        g.state.error = None;
        g.state.completed_at = None;
    }
    let resumed = prepare_resume(&sh);
    if !resumed {
        reset_for_fresh_start(&sh);
    } else if let Err(e) = ftp_check_unchanged(&sh) {
        if !e.is_transient() {
            sh.set_fatal(e);
            return finish(&sh, Vec::new());
        }
    }
    if let Err(e) = sh.checkpoint() {
        sh.set_fatal(e);
        return finish(&sh, Vec::new());
    }

    let max = sh.lock().state.max_connections as usize;
    let mut handles = Vec::new();
    if resumed {
        handles.extend((0..max).filter_map(|i| spawn_worker(&sh, i, Job::Next)));
    } else {
        handles.extend(spawn_worker(&sh, 0, Job::Probe));
        // Wait for the probe to establish size and range support.
        let mut g = sh.lock();
        while g.probe == ProbeState::Pending
            && sh.alive.load(Ordering::SeqCst) > 0
            && !sh.stopping()
        {
            g = sh
                .probe_cv
                .wait_timeout(g, Duration::from_millis(100))
                .map(|r| r.0)
                .unwrap_or_else(|p| p.into_inner().0);
        }
        let extra = if g.probe == ProbeState::Ready && g.state.resumable {
            max - 1
        } else {
            0
        };
        drop(g);
        handles.extend((1..=extra).filter_map(|i| spawn_worker(&sh, i, Job::Next)));
    }

    let mut last = Instant::now();
    while sh.alive.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(Duration::from_millis(50));
        if last.elapsed() >= sh.cfg.checkpoint_interval {
            if let Err(e) = sh.checkpoint() {
                sh.set_fatal(e);
            }
            last = Instant::now();
        }
    }
    finish(&sh, handles)
}

fn finish(sh: &Shared, handles: Vec<JoinHandle<()>>) -> DownloadState {
    for h in handles {
        let _ = h.join();
    }
    let ckpt = sh.checkpoint();
    let mut g = sh.lock();
    let mut fatal = g.fatal.take();
    if fatal.is_none() {
        if let Err(e) = ckpt {
            fatal = Some(e);
        }
    }
    let probed = g.probe != ProbeState::Pending;
    let done = probed && g.table.is_done();
    g.state.segments = g.table.snapshot();
    drop(g);

    let result = match fatal {
        Some(e) => Err(e),
        None if done => complete(sh),
        None if sh.stopping() => {
            sh.lock().state.status = Status::Paused;
            Ok(())
        }
        None => Err(DownloadError::Protocol(
            "download ended without completing".into(),
        )),
    };
    let mut g = sh.lock();
    if let Err(e) = result {
        g.state.status = Status::Failed;
        g.state.error = Some(e);
    }
    let st = g.state.clone();
    drop(g);
    if let Err(e) = sh.persist.save(&st) {
        let mut st = st;
        st.status = Status::Failed;
        st.error = Some(DownloadError::Persist(e));
        return st;
    }
    st
}

/// Verify and move the finished file into place.
fn complete(sh: &Shared) -> Result<(), DownloadError> {
    let file = sh.file.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(f) = file {
        f.sync_all().map_err(|e| DownloadError::from_io(&e))?;
        drop(f);
    }
    let (temp, total, segments, checksum, dest, name, replace) = {
        let mut g = sh.lock();
        // Unknown-length downloads learn their size at the end.
        if g.state.total_size.is_none() {
            g.state.total_size = Some(g.table.downloaded());
        }
        let st = &g.state;
        (
            st.temp_path
                .clone()
                .ok_or_else(|| DownloadError::Io("no part file".into()))?,
            st.total_size.unwrap_or(0),
            g.table.snapshot(),
            st.checksum.clone(),
            st.dest_dir.clone(),
            st.file_name
                .clone()
                .unwrap_or_else(|| crate::sanitize::FALLBACK_NAME.into()),
            st.replace_path.clone(),
        )
    };
    validate_tiling(&segments, total).map_err(DownloadError::Protocol)?;
    if segments.iter().any(|s| !s.is_done()) {
        return Err(DownloadError::Protocol("segments incomplete".into()));
    }
    let len = std::fs::metadata(&temp)
        .map_err(|e| DownloadError::from_io(&e))?
        .len();
    if len != total {
        return Err(DownloadError::Io(format!(
            "part file is {len} bytes, expected {total}"
        )));
    }
    if let Some(c) = checksum {
        let actual = hash_file(&temp, c.algo).map_err(|e| DownloadError::from_io(&e))?;
        if actual != c.hex {
            return Err(DownloadError::ChecksumMismatch {
                expected: c.hex,
                actual,
            });
        }
    }
    let final_path: PathBuf = match replace {
        // Synchronization: the new version replaces the old file in place.
        Some(target) => {
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(|e| DownloadError::from_io(&e))?;
            }
            fsutil::replace_file(&temp, &target).map_err(|e| DownloadError::from_io(&e))?;
            target
        }
        None => {
            std::fs::create_dir_all(&dest).map_err(|e| DownloadError::from_io(&e))?;
            fsutil::finalize_into(&temp, &dest, &name).map_err(|e| DownloadError::from_io(&e))?
        }
    };
    let mut g = sh.lock();
    g.state.replace_path = None;
    g.state.final_path = Some(final_path);
    g.state.temp_path = None;
    g.state.status = Status::Completed;
    g.state.completed_at = Some(now_unix());
    Ok(())
}

// ---------------------------------------------------------------------------
// Worker
// ---------------------------------------------------------------------------

pub(crate) fn backoff(
    cfg: &EngineConfig,
    failures: u32,
    retry_after: Option<Duration>,
) -> Duration {
    let exp = cfg
        .retry_base
        .saturating_mul(1u32 << failures.min(10).saturating_sub(1));
    let base = exp.min(cfg.retry_max);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    // Full jitter in [base/2, base].
    let jitter = base / 2 + base.mul_f64((nanos % 1000) as f64 / 2000.0);
    match retry_after {
        Some(ra) => ra.min(cfg.retry_max).max(jitter),
        None => jitter,
    }
}

/// Wait for a retry, but wake up early when stopped or when the network changed.
fn sleep_unless_stopped(sh: &Shared, d: Duration) {
    let until = Instant::now() + d;
    let epoch = network_epoch();
    while Instant::now() < until && !sh.stopping() && network_epoch() == epoch {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn worker(sh: Arc<Shared>, id: usize, first: Job) {
    let mut easy = Easy::new();
    let mut failures = 0u32;
    let mut job = first;
    loop {
        if sh.stopping() {
            break;
        }
        // Respect the per-host connection limit across all downloads.
        let host = {
            let g = sh.lock();
            host_of(g.state.final_url.as_deref().unwrap_or(&g.state.request.url))
        };
        let Some(_slot) = sh.limits.hosts.acquire(&host, &|| sh.stopping()) else {
            break;
        };
        let current = match job {
            Job::Next => match sh.claim(id) {
                Some(c) => Job::Work(c),
                None => break,
            },
            j => j,
        };
        let out = transfer(&sh, &mut easy, id, current);
        if out.progressed {
            failures = 0;
        }
        let claimed_idx = out.idx.or(match current {
            Job::Work(c) => Some(c.idx),
            _ => None,
        });
        match out.result {
            Ok(End::Done) => job = Job::Next,
            Ok(End::Stopped) => {
                if let Some(i) = claimed_idx {
                    sh.release(i);
                }
                break;
            }
            Err(e) => {
                if let Some(i) = claimed_idx {
                    sh.release(i);
                }
                let probe_pending = sh.lock().probe == ProbeState::Pending;
                if !e.is_transient() {
                    sh.set_fatal(e);
                    break;
                }
                // Extra connections back off for good when the server limits us.
                if e.is_connection_limit() && !probe_pending && sh.alive.load(Ordering::SeqCst) > 1
                {
                    break;
                }
                failures += 1;
                if failures > sh.cfg.max_retries {
                    sh.set_fatal(DownloadError::RetriesExhausted(e.to_string()));
                    break;
                }
                sleep_unless_stopped(&sh, backoff(&sh.cfg, failures, out.retry_after));
                job = if probe_pending { Job::Probe } else { Job::Next };
            }
        }
    }
    sh.alive.fetch_sub(1, Ordering::SeqCst);
    sh.probe_cv.notify_all();
}

enum End {
    Done,
    Stopped,
}

struct XferOut {
    result: Result<End, DownloadError>,
    progressed: bool,
    idx: Option<usize>,
    retry_after: Option<Duration>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Probe,
    /// Ranged request starting at `request_from`, expecting `total`.
    Ranged {
        request_from: u64,
        total: u64,
        if_range: bool,
    },
    /// Whole-file request (server without range support).
    Full,
    /// FTP data transfer (validated by size/modification time, not headers).
    Ftp,
}

struct Ctx<'a> {
    sh: &'a Shared,
    worker: usize,
    mode: Mode,
    head: HeadParser,
    started: bool,
    idx: Option<usize>,
    /// Bytes still to compare against existing data (overlap check).
    verify_left: u64,
    verify_off: u64,
    buf: Vec<u8>,
    buf_off: u64,
    cap: usize,
    last_flush: Instant,
    file: Option<Arc<File>>,
    end: Option<End>,
    err: Option<DownloadError>,
    progressed: bool,
    stored_etag: Option<String>,
}

impl Ctx<'_> {
    fn start(&mut self) -> Result<(), DownloadError> {
        if self.mode == Mode::Ftp {
            self.file = self.sh.file();
            return match self.file {
                Some(_) => Ok(()),
                None => Err(DownloadError::Io("part file not open".into())),
            };
        }
        if self.head.overflow {
            return Err(DownloadError::Protocol("response headers too large".into()));
        }
        let mut head = self
            .head
            .complete
            .clone()
            .ok_or_else(|| DownloadError::Protocol("no response head".into()))?;
        match self.mode {
            Mode::Probe => {
                // `Range: bytes=0-` on an empty file is correctly answered with
                // 416 and `Content-Range: bytes */0`: that is a 0-byte file.
                if head.status == 416
                    && head
                        .get("content-range")
                        .and_then(crate::headers::unsatisfied_range_total)
                        == Some(0)
                {
                    head.status = 200;
                    head.headers
                        .retain(|(k, _)| !k.eq_ignore_ascii_case("content-length"));
                    head.headers.push(("Content-Length".into(), "0".into()));
                }
                if head.status >= 400 {
                    return Err(DownloadError::HttpStatus(head.status));
                }
                if !(200..300).contains(&head.status) {
                    return Err(DownloadError::Protocol(format!(
                        "unexpected HTTP {}",
                        head.status
                    )));
                }
                let c = self
                    .sh
                    .setup_from_probe(&head, &self.head.effective_url, self.worker)?;
                self.idx = Some(c.idx);
                self.buf_off = 0;
            }
            Mode::Ftp => {}
            Mode::Full => {
                if head.status >= 400 {
                    return Err(DownloadError::HttpStatus(head.status));
                }
                if head.status != 200 {
                    return Err(DownloadError::Protocol(format!(
                        "expected HTTP 200, got {}",
                        head.status
                    )));
                }
            }
            Mode::Ranged {
                request_from,
                total,
                if_range,
            } => match head.status {
                206 => {
                    let cr = head.content_range().ok_or_else(|| {
                        DownloadError::Protocol("206 without a valid Content-Range".into())
                    })?;
                    if cr.total.is_some_and(|t| t != total) {
                        return Err(DownloadError::RemoteChanged);
                    }
                    if cr.start != request_from {
                        return Err(DownloadError::Protocol(format!(
                            "asked for byte {request_from}, got {}",
                            cr.start
                        )));
                    }
                    if let (Some(a), Some(b)) = (self.stored_etag.as_deref(), head.get("etag")) {
                        if !a.starts_with("W/") && a != b {
                            return Err(DownloadError::RemoteChanged);
                        }
                    }
                }
                200 if if_range => return Err(DownloadError::RemoteChanged),
                200 => return Err(DownloadError::RangeNotHonored),
                416 => return Err(DownloadError::RemoteChanged),
                s if s >= 400 => return Err(DownloadError::HttpStatus(s)),
                s => return Err(DownloadError::Protocol(format!("unexpected HTTP {s}"))),
            },
        }
        self.file = self.sh.file();
        if self.file.is_none() {
            return Err(DownloadError::Io("part file not open".into()));
        }
        Ok(())
    }

    fn on_data(&mut self, data: &[u8]) -> usize {
        if self.sh.stopping() {
            self.end = Some(End::Stopped);
            return 0;
        }
        if self.err.is_some() {
            return 0;
        }
        if !self.started {
            if let Err(e) = self.start() {
                self.err = Some(e);
                return 0;
            }
            self.started = true;
        }
        let total_len = data.len();
        let mut data = data;
        if self.verify_left > 0 {
            let n = (self.verify_left as usize).min(data.len());
            let mut existing = vec![0u8; n];
            let ok = match &self.file {
                Some(f) => {
                    read_exact_at(f, &mut existing, self.verify_off).is_ok()
                        && existing == data[..n]
                }
                None => false,
            };
            if !ok {
                self.err = Some(DownloadError::RemoteChanged);
                return 0;
            }
            self.verify_left -= n as u64;
            self.verify_off += n as u64;
            data = &data[n..];
            if data.is_empty() {
                return total_len;
            }
        }
        let Some(idx) = self.idx else {
            self.err = Some(DownloadError::Protocol("no segment".into()));
            return 0;
        };
        let (off, granted) = self.sh.lock().table.reserve(idx, data.len() as u64);
        if self.buf.is_empty() {
            self.buf_off = off;
        }
        let granted = granted as usize;
        self.buf.extend_from_slice(&data[..granted]);
        // Slow connections write before the buffer is full: only written bytes
        // count as downloaded, and progress must not stand still meanwhile.
        if self.buf.len() >= self.cap || self.last_flush.elapsed() >= FLUSH_INTERVAL {
            if let Err(e) = self.flush() {
                self.err = Some(e);
                return 0;
            }
        }
        if granted < data.len() {
            self.end = Some(End::Done);
            return 0;
        }
        self.throttle(total_len as u64);
        total_len
    }

    /// Apply the global and per-download speed limits.
    fn throttle(&self, n: u64) {
        let stop = || self.sh.stopping();
        self.sh.limits.global.consume(n, &stop);
        self.sh.limiter.consume(n, &stop);
    }

    fn flush(&mut self) -> Result<(), DownloadError> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let (Some(f), Some(idx)) = (&self.file, self.idx) else {
            return Err(DownloadError::Io("part file not open".into()));
        };
        write_all_at(f, &self.buf, self.buf_off).map_err(|e| DownloadError::from_io(&e))?;
        let upto = self.buf_off + self.buf.len() as u64;
        self.sh.lock().table.commit(idx, upto);
        self.buf_off = upto;
        self.buf.clear();
        self.last_flush = Instant::now();
        self.progressed = true;
        Ok(())
    }
}

fn write_all_at(f: &File, mut buf: &[u8], mut off: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let n = f.seek_write(buf, off)?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "write returned 0",
            ));
        }
        buf = &buf[n..];
        off += n as u64;
    }
    Ok(())
}

fn read_exact_at(f: &File, mut buf: &mut [u8], mut off: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        let n = f.seek_read(buf, off)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        off += n as u64;
    }
    Ok(())
}

/// Both addresses belong to one site: the same host, or hosts of one domain.
fn same_site(a: &str, b: &str) -> bool {
    let host = |u: &str| {
        url::Url::parse(u)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    };
    let (Some(a), Some(b)) = (host(a), host(b)) else {
        return false;
    };
    if a == b {
        return true;
    }
    if a.parse::<std::net::Ipv4Addr>().is_ok() || a.starts_with('[') {
        return false;
    }
    let shared: Vec<&str> = a
        .rsplit('.')
        .zip(b.rsplit('.'))
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x)
        .collect();
    // "co.uk" and "com.au" are not a site of their own.
    shared.len() > 2 || (shared.len() == 2 && shared[1].len() > 3)
}

pub(crate) fn configure(
    easy: &mut Easy,
    sh: &Shared,
    url: &str,
    range: Option<String>,
    if_range: Option<&str>,
) -> Result<(), curl::Error> {
    let req = sh.lock().state.request.clone();
    let cfg = &sh.cfg;
    easy.url(url)?;
    easy.follow_location(true)?;
    easy.max_redirections(20)?;
    easy.connect_timeout(cfg.connect_timeout)?;
    easy.low_speed_limit(1)?;
    easy.low_speed_time(cfg.stall_timeout)?;
    easy.buffer_size(256 * 1024)?;
    easy.useragent(req.user_agent.as_deref().unwrap_or(&cfg.user_agent))?;
    easy.ssl_verify_peer(cfg.verify_tls)?;
    easy.ssl_verify_host(cfg.verify_tls)?;
    let mut so = SslOpt::new();
    so.revoke_best_effort(true);
    easy.ssl_options(&so)?;
    easy.ip_resolve(match cfg.ip_mode {
        IpMode::Any => IpResolve::Any,
        IpMode::V4 => IpResolve::V4,
        IpMode::V6 => IpResolve::V6,
    })?;
    easy.progress(true)?;
    apply_proxy(easy, &proxy_for(&req, cfg), url)?;
    if let Some(r) = &req.referer {
        easy.referer(r)?;
    }
    if let Some(u) = &req.username {
        easy.username(u)?;
        easy.password(req.password.as_deref().unwrap_or(""))?;
        let mut a = Auth::new();
        a.basic(true).digest(true).ntlm(true).gssnegotiate(true);
        easy.http_auth(&a)?;
    }
    let mut list = List::new();
    const RESERVED: [&str; 6] = [
        "range",
        "if-range",
        "host",
        "content-length",
        "transfer-encoding",
        "connection",
    ];
    for (k, v) in &req.headers {
        let k = k.trim();
        if k.is_empty()
            || RESERVED.iter().any(|r| k.eq_ignore_ascii_case(r))
            || k.contains(['\r', '\n', ':'])
            || v.contains(['\r', '\n'])
        {
            continue;
        }
        list.append(&format!("{k}: {v}"))?;
    }
    // Sent as a header (not CURLOPT_COOKIE) so libcurl drops it on cross-host redirects.
    // The page's cookies belong to the page's site: video servers elsewhere never get them.
    let own = req
        .headers
        .iter()
        .any(|(k, _)| k.trim().eq_ignore_ascii_case("cookie"));
    if let Some(c) = req
        .cookie
        .as_deref()
        .filter(|c| !own && !c.contains(['\r', '\n']) && same_site(&req.url, url))
    {
        list.append(&format!("Cookie: {c}"))?;
    }
    if let Some(r) = range {
        list.append(&format!("Range: {r}"))?;
    }
    if let Some(v) = if_range {
        list.append(&format!("If-Range: {v}"))?;
    }
    easy.http_headers(list)?;
    Ok(())
}

fn transfer(sh: &Shared, easy: &mut Easy, worker: usize, job: Job) -> XferOut {
    if is_ftp(&sh.lock().state.request.url) {
        return transfer_ftp(sh, easy, worker, job);
    }
    let (url, mode, idx, verify, if_range_val, stored_etag) = {
        let g = sh.lock();
        let st = &g.state;
        let url = st
            .final_url
            .clone()
            .unwrap_or_else(|| st.request.url.clone());
        let etag = st.validators.etag.clone();
        match job {
            Job::Probe => (st.request.url.clone(), Mode::Probe, None, 0, None, None),
            Job::Work(c) if !st.resumable => (url, Mode::Full, Some(c), 0, None, None),
            Job::Work(c) => {
                let verify = if g.verify_at.contains(&c.from) {
                    sh.cfg.overlap_check
                } else {
                    0
                };
                let ir = st.validators.if_range().map(str::to_owned);
                let total = st.total_size.unwrap_or(0);
                (
                    url,
                    Mode::Ranged {
                        request_from: c.from - verify,
                        total,
                        if_range: ir.is_some(),
                    },
                    Some(c),
                    verify,
                    ir,
                    etag,
                )
            }
            Job::Next => unreachable!("Next is resolved before transfer"),
        }
    };
    if let Some(c) = idx {
        if verify > 0 {
            sh.lock().verify_at.remove(&c.from);
        }
    }
    let range = match (mode, idx) {
        (Mode::Probe, _) => Some("bytes=0-".to_owned()),
        (Mode::Ranged { request_from, .. }, Some(c)) => {
            Some(format!("bytes={request_from}-{}", c.end - 1))
        }
        _ => None,
    };
    let fail = |e: DownloadError| XferOut {
        result: Err(e),
        progressed: false,
        idx: idx.map(|c| c.idx),
        retry_after: None,
    };
    if let Err(e) = configure(easy, sh, &url, range, if_range_val.as_deref()) {
        return fail(DownloadError::from_curl(&e));
    }

    let ctx = RefCell::new(Ctx {
        sh,
        worker,
        mode,
        head: HeadParser::new(&url),
        started: false,
        idx: idx.map(|c| c.idx),
        verify_left: verify,
        verify_off: idx.map(|c| c.from - verify).unwrap_or(0),
        buf: Vec::with_capacity(sh.cfg.write_buffer),
        buf_off: idx.map(|c| c.from).unwrap_or(0),
        cap: sh.cfg.write_buffer,
        last_flush: Instant::now(),
        file: None,
        end: None,
        err: None,
        progressed: false,
        stored_etag,
    });
    let res = {
        let mut t = easy.transfer();
        let setup = t
            .header_function(|l| ctx.borrow_mut().head.line(l))
            .and_then(|_| t.write_function(|d| Ok(ctx.borrow_mut().on_data(d))))
            .and_then(|_| t.progress_function(|_, _, _, _| !sh.stopping()));
        match setup {
            Ok(()) => t.perform(),
            Err(e) => Err(e),
        }
    };
    finish_transfer(sh, ctx.into_inner(), res)
}

/// Common end of an HTTP or FTP transfer: flush buffered data and classify the outcome.
fn finish_transfer(sh: &Shared, mut ctx: Ctx<'_>, res: Result<(), curl::Error>) -> XferOut {
    let flush_err = ctx.flush().err();
    let retry_after = ctx
        .head
        .complete
        .as_ref()
        .and_then(|h| h.get("retry-after"))
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let mut out = XferOut {
        result: Ok(End::Done),
        progressed: ctx.progressed,
        idx: ctx.idx,
        retry_after,
    };

    if let Some(e) = ctx.err.take().or(flush_err) {
        out.result = Err(e);
        return out;
    }
    if let Some(end) = ctx.end.take() {
        out.result = Ok(end);
        return out;
    }
    if sh.stopping() {
        out.result = Ok(End::Stopped);
        return out;
    }
    if let Err(e) = res {
        out.result = Err(if ctx.head.overflow {
            DownloadError::Protocol("response headers too large".into())
        } else {
            DownloadError::from_curl(&e)
        });
        return out;
    }
    // Transfer finished normally. An empty body never reached `on_data`.
    if !ctx.started {
        if let Err(e) = ctx.start() {
            out.result = Err(e);
            return out;
        }
        out.idx = ctx.idx;
    }
    let Some(i) = ctx.idx else {
        out.result = Err(DownloadError::Protocol("no segment".into()));
        return out;
    };
    let mut g = sh.lock();
    let seg = g.table.segment(i);
    if seg.end == UNKNOWN_END {
        let size = g.table.finish_unknown(i);
        g.state.total_size = Some(size);
    } else if !seg.is_done() {
        out.result = Err(DownloadError::Network(format!(
            "connection closed early at byte {} of segment ending at {}",
            seg.pos, seg.end
        )));
    }
    out
}

// ---------------------------------------------------------------------------
// Proxy and FTP
// ---------------------------------------------------------------------------

fn is_ftp(url: &str) -> bool {
    let l = url.trim_start().to_ascii_lowercase();
    l.starts_with("ftp://") || l.starts_with("ftps://")
}

/// The download's own proxy, else the one in the settings.
fn proxy_for<'a>(req: &crate::types::Request, cfg: &'a EngineConfig) -> Cow<'a, ProxyConfig> {
    match req.proxy.as_deref().filter(|p| !p.is_empty()) {
        Some(p) => Cow::Owned(ProxyConfig::Manual {
            url: p.to_owned(),
            username: None,
            password: None,
            bypass: Vec::new(),
        }),
        None => Cow::Borrowed(&cfg.proxy),
    }
}

fn apply_proxy(easy: &mut Easy, cfg: &ProxyConfig, url: &str) -> Result<(), curl::Error> {
    let chosen = match cfg {
        ProxyConfig::None => None,
        ProxyConfig::System => system_proxy_for(url).map(|p| (p, None, None)),
        ProxyConfig::Manual {
            url: p,
            username,
            password,
            bypass,
        } => {
            if bypassed(&host_of(url), bypass) {
                None
            } else {
                Some((p.clone(), username.clone(), password.clone()))
            }
        }
    };
    match chosen {
        // An empty proxy also stops libcurl from using *_proxy environment variables.
        None => easy.proxy("")?,
        Some((p, user, pass)) => {
            easy.proxy(&p)?;
            if let Some(u) = user {
                easy.proxy_username(&u)?;
                easy.proxy_password(pass.as_deref().unwrap_or(""))?;
                let mut a = Auth::new();
                a.basic(true).digest(true).ntlm(true);
                easy.proxy_auth(&a)?;
            }
            // FTP through an HTTP proxy needs a CONNECT tunnel to stay real FTP.
            easy.http_proxy_tunnel(is_ftp(url) && p.to_ascii_lowercase().starts_with("http"))?;
        }
    }
    Ok(())
}

fn configure_ftp(easy: &mut Easy, sh: &Shared, url: &str) -> Result<(), curl::Error> {
    let req = sh.lock().state.request.clone();
    let cfg = &sh.cfg;
    easy.url(url)?;
    easy.connect_timeout(cfg.connect_timeout)?;
    easy.low_speed_limit(1)?;
    easy.low_speed_time(cfg.stall_timeout)?;
    easy.buffer_size(256 * 1024)?;
    easy.ssl_verify_peer(cfg.verify_tls)?;
    easy.ssl_verify_host(cfg.verify_tls)?;
    let mut so = SslOpt::new();
    so.revoke_best_effort(true);
    easy.ssl_options(&so)?;
    easy.ip_resolve(match cfg.ip_mode {
        IpMode::Any => IpResolve::Any,
        IpMode::V4 => IpResolve::V4,
        IpMode::V6 => IpResolve::V6,
    })?;
    easy.progress(true)?;
    apply_proxy(easy, &proxy_for(&req, cfg), url)?;
    if let Some(u) = &req.username {
        easy.username(u)?;
        easy.password(req.password.as_deref().unwrap_or(""))?;
    }
    Ok(())
}

/// Size and modification time of an FTP file, without transferring data.
fn ftp_stat(
    easy: &mut Easy,
    sh: &Shared,
    url: &str,
) -> Result<(Option<u64>, Option<i64>), DownloadError> {
    configure_ftp(easy, sh, url).map_err(|e| DownloadError::from_curl(&e))?;
    let r = easy
        .nobody(true)
        .and_then(|_| easy.fetch_filetime(true))
        .and_then(|_| easy.perform());
    let size = easy
        .content_length_download()
        .ok()
        .filter(|v| *v >= 0.0)
        .map(|v| v as u64);
    let mtime = easy.filetime().ok().flatten();
    let _ = easy.nobody(false);
    let _ = easy.fetch_filetime(false);
    r.map_err(|e| DownloadError::from_curl(&e))?;
    Ok((size, mtime))
}

/// FTP has no If-Range: before resuming, compare size and modification time.
fn ftp_check_unchanged(sh: &Shared) -> Result<(), DownloadError> {
    let (url, total, lm) = {
        let g = sh.lock();
        (
            g.state.request.url.clone(),
            g.state.total_size,
            g.state.validators.last_modified.clone(),
        )
    };
    if !is_ftp(&url) {
        return Ok(());
    }
    let mut easy = Easy::new();
    let (size, mtime) = ftp_stat(&mut easy, sh, &url)?;
    if size != total || (lm.is_some() && mtime.map(|m| m.to_string()) != lm) {
        return Err(DownloadError::RemoteChanged);
    }
    Ok(())
}

fn transfer_ftp(sh: &Shared, easy: &mut Easy, worker: usize, job: Job) -> XferOut {
    let url = sh.lock().state.request.url.clone();
    let fail = |e: DownloadError, idx: Option<usize>| XferOut {
        result: Err(e),
        progressed: false,
        idx,
        retry_after: None,
    };
    let claim = match job {
        Job::Probe => {
            let (size, mtime) = match ftp_stat(easy, sh, &url) {
                Ok(v) => v,
                Err(e) => return fail(e, None),
            };
            let validators = Validators {
                etag: None,
                last_modified: mtime.map(|m| m.to_string()),
            };
            match sh.setup_common(
                size,
                size.is_some(),
                validators,
                None,
                &url,
                &Head::default(),
                worker,
            ) {
                Ok(c) => c,
                Err(e) => return fail(e, None),
            }
        }
        Job::Work(c) => c,
        Job::Next => unreachable!("Next is resolved before transfer"),
    };
    let resumable = sh.lock().state.resumable;
    let configured = configure_ftp(easy, sh, &url).and_then(|_| {
        if resumable {
            easy.range(&format!("{}-{}", claim.from, claim.end - 1))
        } else {
            Ok(())
        }
    });
    if let Err(e) = configured {
        return fail(DownloadError::from_curl(&e), Some(claim.idx));
    }
    let ctx = RefCell::new(Ctx {
        sh,
        worker,
        mode: Mode::Ftp,
        head: HeadParser::new(&url),
        started: false,
        idx: Some(claim.idx),
        verify_left: 0,
        verify_off: claim.from,
        buf: Vec::with_capacity(sh.cfg.write_buffer),
        buf_off: claim.from,
        cap: sh.cfg.write_buffer,
        last_flush: Instant::now(),
        file: None,
        end: None,
        err: None,
        progressed: false,
        stored_etag: None,
    });
    let res = {
        let mut t = easy.transfer();
        let setup = t
            .write_function(|d| Ok(ctx.borrow_mut().on_data(d)))
            .and_then(|_| t.progress_function(|_, _, _, _| !sh.stopping()));
        match setup {
            Ok(()) => t.perform(),
            Err(e) => Err(e),
        }
    };
    finish_transfer(sh, ctx.into_inner(), res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_stay_on_their_site() {
        assert!(same_site("https://a.test/x", "https://a.test/y"));
        assert!(same_site(
            "https://www.video.test/x",
            "https://cdn.video.test/y"
        ));
        assert!(!same_site(
            "https://www.video.test/",
            "https://cdn.other.test/"
        ));
        assert!(!same_site(
            "https://one.co.example/",
            "https://two.co.example/"
        ));
        assert!(same_site(
            "https://www.one.co.example/",
            "https://v.one.co.example/"
        ));
        assert!(!same_site("http://127.0.0.1/", "http://10.0.0.1/"));
        assert!(!same_site("nonsense", "https://a.test/"));
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        let cfg = EngineConfig::default();
        let b1 = backoff(&cfg, 1, None);
        assert!(b1 >= Duration::from_millis(500) && b1 <= Duration::from_secs(1));
        let b20 = backoff(&cfg, 20, None);
        assert!(b20 <= cfg.retry_max);
        assert!(b20 >= cfg.retry_max / 2);
        assert!(backoff(&cfg, 1, Some(Duration::from_secs(5))) >= Duration::from_secs(5));
        assert!(backoff(&cfg, 1, Some(Duration::from_secs(3600))) <= cfg.retry_max);
    }
}
