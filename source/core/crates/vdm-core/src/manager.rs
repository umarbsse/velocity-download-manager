//! Download manager: owns the store and engine, schedules downloads, and
//! publishes events to subscribed IPC clients.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use vdm_engine::headers::url_filename;
use vdm_engine::limits::host_matches;
use vdm_engine::media::site::{self as site_media, SiteMedia};
use vdm_engine::sanitize::sanitize_filename;
use vdm_engine::{
    fsutil, Checksum, DownloadHandle, DownloadState, Engine, EngineConfig, Progress, Status,
    UNKNOWN_END,
};
use vdm_engine::{Limits, ProxyConfig};
use vdm_proto::{
    AddRequest, BrowserSettings, DownloadDetail, DownloadInfo, Event, NetworkSettings, PendingAdd,
    ProgressItem, QueueConfig, QueueStatus, SegmentInfo, Settings, SiteLogin, MAIN_QUEUE,
};
use vdm_store::Store;

use crate::creds;
use crate::schedule::{self, Due};
use crate::settings::{self, categorize_download};

/// Category name for files that match no category.
pub const GENERAL: &str = "General";
const AUTOSTART_NAME: &str = "VelocityDM";

/// Instances with their own data folder (tests) never read or write the
/// user's sign-in entry.
fn autostart_managed() -> bool {
    std::env::var_os("VDM_DATA_DIR").is_none()
}

type Notifier = Box<dyn Fn(&str, &str) + Send + Sync>;

/// What happens to the finished file when a download is removed from the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFate {
    Keep,
    Recycle,
    /// Deleted for good, without the Recycle Bin.
    Delete,
}

impl FileFate {
    pub fn new(delete_files: bool, permanent: bool) -> Self {
        match (delete_files, permanent) {
            (false, _) => Self::Keep,
            (true, false) => Self::Recycle,
            (true, true) => Self::Delete,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Pending {
    None,
    Pause,
    /// Stopped by its queue or the quota: back to waiting, not paused.
    Requeue,
    Remove {
        files: FileFate,
    },
    Restart,
    Refresh(Box<NewAddress>),
}

/// A fresh address for an existing download, and what the browser sent with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct NewAddress {
    url: String,
    /// `None` = keep the download's own.
    referer: Option<String>,
    cookie: Option<String>,
    user_agent: Option<String>,
    proxy: Option<String>,
}

impl NewAddress {
    fn apply(self, st: &mut DownloadState) {
        let r = &mut st.request;
        r.url = self.url;
        for (to, from) in [
            (&mut r.referer, self.referer),
            (&mut r.cookie, self.cookie),
            (&mut r.user_agent, self.user_agent),
            (&mut r.proxy, self.proxy),
        ] {
            if from.is_some() {
                *to = from;
            }
        }
        st.final_url = None;
        st.status = Status::Queued;
        st.error = None;
    }
}

/// How long "refresh address" waits for the browser.
const CAPTURE_WAIT: Duration = Duration::from_secs(600);

/// Name a download has or will get: the given one, else the end of its address.
fn name_of(url: &str, name: Option<&str>) -> String {
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .or_else(|| vdm_engine::headers::url_filename(url))
        .unwrap_or_default();
    sanitize_filename(&name).to_lowercase()
}

/// Is `req` the file of `st` again, under a new address? The same name, or
/// the same server and file type. Size and validators are checked on resume.
fn same_file(st: &DownloadState, req: &AddRequest) -> bool {
    let old = name_of(&st.request.url, st.file_name.as_deref());
    let new = name_of(&req.url, req.file_name.as_deref());
    if old == new {
        return true;
    }
    let ext = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_owned());
    let host = vdm_engine::limits::host_of(&st.request.url);
    ext(&old).is_some() && ext(&old) == ext(&new) && host == vdm_engine::limits::host_of(&req.url)
}

struct Running {
    handle: DownloadHandle,
    samples: VecDeque<(Instant, u64)>,
    speed: u64,
    pending: Pending,
    /// Queue and position, possibly changed while running (applied when it stops).
    queue: String,
    position: i64,
    /// Bytes at the last quota measurement.
    last_bytes: u64,
}

/// A download waiting in a queue.
#[derive(Debug, Clone)]
struct Wait {
    queue: String,
    position: i64,
}

struct State {
    settings: Settings,
    engine: Arc<Engine>,
    running: HashMap<i64, Running>,
    waiting: HashMap<i64, Wait>,
    /// Global speed limit and per-host connection limit, shared by every engine.
    limits: Arc<Limits>,
    queue_running: HashMap<String, bool>,
    /// Queues that started something since they were last found finished.
    had_work: HashSet<String>,
    /// Downloaded bytes per minute (for the quota window).
    quota_buckets: VecDeque<(i64, u64)>,
    quota_reached: bool,
    /// Last minute the schedules were evaluated.
    last_minute: i64,
    last_sync: HashMap<String, Instant>,
    /// Site videos whose expired addresses are being read again.
    refreshing: HashSet<i64>,
    /// Downloads waiting for their folder's drive (USB, network) to return.
    folder_wait: HashMap<i64, PathBuf>,
    last_folder_check: Option<Instant>,
    last_history_purge: Option<Instant>,
}

/// Site video addresses older than this are read again before (re)starting.
const SITE_FRESH_SECS: i64 = 3600;
/// How long a page read by yt-dlp is reused (quality menu, then download).
const SITE_CACHE: Duration = Duration::from_secs(600);

pub struct Manager {
    store: Arc<Store>,
    state: Mutex<State>,
    subscribers: Mutex<Vec<UnboundedSender<Event>>>,
    notifier: Mutex<Option<Notifier>>,
    stopping: AtomicBool,
    /// Browser downloads waiting for confirmation in the UI.
    pending: Mutex<(u64, Vec<PendingAdd>)>,
    /// Download waiting for a new address from the browser, and since when.
    capture: Mutex<Option<(i64, Instant)>>,
    /// Connected, subscribed UI windows.
    ui_clients: AtomicUsize,
    ui_launcher: Mutex<Option<UiLauncher>>,
    exit_handler: Mutex<Option<ExitHandler>>,
    /// Synchronization check in progress, and downloads it found changed.
    sync_busy: Arc<AtomicBool>,
    dialer: crate::dialup::Dialer,
    sync_changed: Arc<Mutex<Vec<i64>>>,
    last_clipboard: Mutex<String>,
    grabber: crate::grabber::service::Grabber,
    updater: Arc<crate::update::Updater>,
    me: std::sync::OnceLock<std::sync::Weak<Manager>>,
    site_cache: Mutex<HashMap<String, (Instant, Arc<SiteMedia>)>>,
    /// Pages being read now, so a page is never read twice at the same time.
    site_reading: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

/// Starts the UI; `true`: without its main window, for a question or the tray.
type UiLauncher = Box<dyn Fn(bool) + Send + Sync>;
type ExitHandler = Box<dyn Fn() + Send + Sync>;

const QUEUE_STATE_KEY: &str = "queue_running";

/// Queue a download belongs to (unknown queues fall back to Main).
fn queue_of(st: &DownloadState, s: &Settings) -> String {
    if s.queues.iter().any(|q| q.id == st.queue_id) {
        st.queue_id.clone()
    } else {
        MAIN_QUEUE.to_owned()
    }
}

fn enqueue(g: &mut State, st: &DownloadState) {
    let queue = queue_of(st, &g.settings);
    g.waiting.insert(
        st.id,
        Wait {
            queue,
            position: st.position,
        },
    );
}

/// New downloads go to the end of their queue.
fn next_position() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0)
}

/// `*` and `?` wildcards, case-insensitive.
fn glob(pattern: &str, s: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (
        pattern.to_lowercase().chars().collect(),
        s.to_lowercase().chars().collect(),
    );
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || (p[pi] != '*' && p[pi] == t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn engine_for(store: &Arc<Store>, s: &Settings, limits: &Arc<Limits>) -> Arc<Engine> {
    let cfg = EngineConfig {
        connect_timeout: Duration::from_secs(s.connect_timeout_secs as u64),
        max_retries: s.max_retries,
        proxy: proxy_config(&s.network),
        ffmpeg: find_ffmpeg(&s.media.ffmpeg_path),
        ..EngineConfig::default()
    };
    apply_limits(limits, &s.network);
    Arc::new(Engine::with_limits(cfg, store.clone(), limits.clone()))
}

/// Finished downloads that completed more than `days` days before `now`.
fn expired_history(all: &[DownloadState], now: i64, days: u32) -> Vec<i64> {
    let limit = now - i64::from(days) * 86_400;
    all.iter()
        .filter(|s| s.status == Status::Completed && s.completed_at.is_some_and(|t| t < limit))
        .map(|s| s.id)
        .collect()
}

/// A file name from a title: a slash is part of the title ("AC/DC"), not a folder.
fn title_filename(title: &str) -> String {
    sanitize_filename(&title.replace(['/', '\\'], "_"))
}

/// The file type a video selection ends up as.
fn media_container(sel: &vdm_proto::MediaSelection, s: &Settings) -> String {
    match sel.container.as_str() {
        "" if sel.audio_only => "m4a".into(),
        "" => s.media.container.clone(),
        c => c.to_owned(),
    }
}

/// File name of a video without its extension: from the user, the site's
/// title, the page title or the address.
fn media_stem(req: &AddRequest, site_title: Option<&str>, url: &str) -> String {
    let given = |t: Option<&str>| {
        t.map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let base = given(req.file_name.as_deref())
        .map(|n| sanitize_filename(&n))
        .or_else(|| given(site_title).map(|t| title_filename(&t)))
        .or_else(|| given(req.page_title.as_deref()).map(|t| title_filename(&t)))
        .or_else(|| url_filename(url).map(|n| sanitize_filename(&n)))
        .unwrap_or_else(|| "video".into());
    let p = Path::new(&base);
    let known = p.extension().is_some_and(|e| {
        ["m3u8", "mpd", "mp4", "mkv", "webm", "ts", "m4a", "mp3"]
            .contains(&e.to_string_lossy().to_ascii_lowercase().as_str())
    });
    match p.file_stem() {
        Some(s) if known => s.to_string_lossy().into_owned(),
        _ => base,
    }
}

/// The video page as the browser extension read it, if it did and it is usable.
fn page_media(req: &AddRequest) -> Option<SiteMedia> {
    let text = req.page_media.as_deref().filter(|t| t.len() < 1 << 20)?;
    site_media::parse(text)
        .ok()
        .filter(|m| m.formats.iter().any(|f| f.has_video()))
}

/// Headers yt-dlp says the site's streams need (its User-Agent, mostly).
/// Referer and cookies stay as the browser gave them.
/// How the browser reached a video page.
#[derive(Default)]
struct PageAccess {
    proxy: Option<String>,
    referer: Option<String>,
    cookie: Option<String>,
}

fn apply_site_headers(r: &mut vdm_engine::Request, headers: &[(String, String)]) {
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("user-agent") {
            r.user_agent = Some(v.clone());
        } else if k.eq_ignore_ascii_case("referer") {
            // The address the video server expects, which may be the player's.
            r.referer = Some(v.clone());
        } else if k.eq_ignore_ascii_case("cookie") {
            // Of these streams only (new ones each time the page is read).
            r.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(k));
            r.headers.push((k.clone(), v.clone()));
        } else if !r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(k)) {
            r.headers.push((k.clone(), v.clone()));
        }
    }
}

/// ffmpeg.exe: the configured path, else next to vdmcore.exe (or in its
/// `ffmpeg` subfolder), else the first one on PATH.
pub fn find_ffmpeg(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let p = PathBuf::from(configured);
        let p = if p.is_dir() { p.join("ffmpeg.exe") } else { p };
        return p.is_file().then_some(p);
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(d.join("ffmpeg"));
        dirs.push(d);
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.into_iter()
        .map(|d| d.join("ffmpeg.exe"))
        .find(|p| p.is_file())
}

fn apply_limits(limits: &Limits, n: &NetworkSettings) {
    limits
        .global
        .set_rate(n.global_speed_limit_kbps.saturating_mul(1024));
    limits.hosts.set_max(n.max_connections_per_host);
    limits.hosts.set_rules(
        n.host_limits
            .iter()
            .map(|l| (l.host.clone(), l.connections))
            .collect(),
    );
}

/// Proxy settings for the engine; the proxy password comes from Credential Manager.
fn proxy_config(n: &NetworkSettings) -> ProxyConfig {
    match n.proxy_mode.as_str() {
        "manual" if !n.proxy_url.trim().is_empty() => {
            let url = n.proxy_url.trim();
            let url = if url.contains("://") {
                url.to_owned()
            } else {
                format!("http://{url}")
            };
            let username = Some(n.proxy_username.trim().to_owned()).filter(|u| !u.is_empty());
            let password = username
                .as_ref()
                .and_then(|_| creds::read(&creds::proxy_target()))
                .map(|(_, p)| p);
            ProxyConfig::Manual {
                url,
                username,
                password,
                bypass: n.proxy_bypass.clone(),
            }
        }
        "system" => ProxyConfig::System,
        _ => ProxyConfig::None,
    }
}

/// Saved login (user name + Credential Manager password) for the URL's host.
pub(crate) fn site_login_for(url: &str, logins: &[SiteLogin]) -> Option<(String, String)> {
    let host = vdm_engine::limits::host_of(url);
    logins
        .iter()
        .find(|l| host_matches(&host, &l.host))
        .and_then(|l| {
            creds::read(&creds::site_target(&l.host)).map(|(_, p)| (l.username.clone(), p))
        })
}

/// Part file (single download) or parts folder (streaming media).
fn remove_parts(p: &Path) {
    let _ = if p.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
}

fn status_str(s: Status) -> &'static str {
    s.as_str()
}

fn info_from_state(st: &DownloadState) -> DownloadInfo {
    DownloadInfo {
        id: st.id,
        url: st.request.url.clone(),
        file_name: st.file_name.clone(),
        dest_dir: st.dest_dir.to_string_lossy().into_owned(),
        final_path: st
            .final_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        category: st.category.clone(),
        status: status_str(st.status).into(),
        error: st.error.as_ref().map(|e| e.to_string()),
        total: st.total_size,
        downloaded: st.downloaded(),
        speed: 0,
        connections: 0,
        max_connections: st.max_connections,
        resumable: st.resumable,
        created_at: st.created_at,
        completed_at: st.completed_at,
        speed_limit: st.speed_limit,
        queue_id: st.queue_id.clone(),
        position: st.position,
        media: st.media.is_some(),
        note: st.note.clone(),
        referer: st.request.referer.clone(),
        description: st.description.clone(),
        last_try_at: st.last_try_at,
        after: st.after.clone(),
    }
}

fn overlay(info: &mut DownloadInfo, p: &Progress, speed: u64) {
    info.status = "downloading".into();
    info.downloaded = p.downloaded;
    info.total = p.total.or(info.total);
    info.connections = p.connections as u32;
    info.speed = speed;
    if p.file_name.is_some() {
        info.file_name = p.file_name.clone();
    }
}

/// Keep only actions this version knows.
fn clean_after(mut after: vdm_proto::AfterDownload) -> vdm_proto::AfterDownload {
    after
        .actions
        .retain(|a| a.kind != "none" && crate::actions::KINDS.contains(&a.kind.as_str()));
    after.actions.truncate(8);
    after
}

fn is_supported_url(u: &str) -> bool {
    if vdm_engine::media::mms::is_mms(u) {
        return true;
    }
    match url::Url::parse(u.trim()) {
        Ok(p) => {
            matches!(p.scheme(), "http" | "https" | "ftp")
                && p.host_str().is_some_and(|h| !h.is_empty())
        }
        Err(_) => false,
    }
}

impl Manager {
    pub fn new(store: Arc<Store>) -> Arc<Manager> {
        let mut settings = settings::load(&store);
        crate::i18n::set_language(&settings.language);
        if autostart_managed() {
            settings.start_with_windows = crate::winutil::autostart_enabled(AUTOSTART_NAME);
        }
        let limits = Limits::new(0, 0);
        let engine = engine_for(&store, &settings, &limits);
        let mut queue_running: HashMap<String, bool> = store
            .get_setting(QUEUE_STATE_KEY)
            .ok()
            .flatten()
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        queue_running.entry(MAIN_QUEUE.to_owned()).or_insert(true);
        for q in settings.queues.iter().filter(|q| q.start_at_launch) {
            queue_running.insert(q.id.clone(), true);
        }
        let grabber = crate::grabber::service::Grabber::load(&store);
        let updater = Arc::new(crate::update::Updater::load(&store));
        let m = Arc::new(Manager {
            store,
            state: Mutex::new(State {
                settings,
                engine,
                running: HashMap::new(),
                waiting: HashMap::new(),
                limits,
                queue_running,
                had_work: HashSet::new(),
                quota_buckets: VecDeque::new(),
                quota_reached: false,
                last_minute: 0,
                last_sync: HashMap::new(),
                refreshing: HashSet::new(),
                folder_wait: HashMap::new(),
                last_folder_check: None,
                last_history_purge: None,
            }),
            subscribers: Mutex::new(Vec::new()),
            notifier: Mutex::new(None),
            stopping: AtomicBool::new(false),
            pending: Mutex::new((1, Vec::new())),
            capture: Mutex::new(None),
            ui_clients: AtomicUsize::new(0),
            ui_launcher: Mutex::new(None),
            exit_handler: Mutex::new(None),
            sync_busy: Arc::new(AtomicBool::new(false)),
            dialer: Default::default(),
            sync_changed: Arc::new(Mutex::new(Vec::new())),
            last_clipboard: Mutex::new(String::new()),
            grabber,
            updater,
            me: std::sync::OnceLock::new(),
            site_cache: Mutex::new(HashMap::new()),
            site_reading: Mutex::new(HashMap::new()),
        });
        let _ = m.me.set(Arc::downgrade(&m));
        m.recover();
        m
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Re-queue downloads that were running or queued when vdmcore last stopped.
    fn recover(&self) {
        let interrupted = self.store.recover_interrupted().unwrap_or_default();
        let mut ids: Vec<i64> = interrupted.iter().map(|s| s.id).collect();
        if let Ok(all) = self.store.list() {
            ids.extend(
                all.iter()
                    .filter(|s| s.status == Status::Queued)
                    .map(|s| s.id),
            );
        }
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            if let Ok(Some(mut s)) = self.store.load(id) {
                s.status = Status::Queued;
                if self.store.save(&s).is_ok() {
                    enqueue(&mut self.st(), &s);
                    crate::log!("recovered download {id}");
                }
            }
        }
    }

    pub fn set_notifier(&self, f: Notifier) {
        *self.notifier.lock().unwrap_or_else(|p| p.into_inner()) = Some(f);
    }

    /// Show a Windows notification from the tray icon (if one is set).
    pub fn notify_user(&self, title: &str, body: &str) {
        self.notify(title, body);
    }

    /// This manager as an `Arc` (for work handed to other threads).
    pub fn self_arc(&self) -> Option<Arc<Manager>> {
        self.me.get().and_then(|w| w.upgrade())
    }

    pub fn updater(&self) -> &Arc<crate::update::Updater> {
        &self.updater
    }

    fn notify(&self, title: &str, body: &str) {
        if let Some(f) = self
            .notifier
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            f(title, body);
        }
    }

    /// How to open the UI when a browser download needs confirmation and no
    /// window is connected.
    pub fn set_ui_launcher(&self, f: UiLauncher) {
        *self.ui_launcher.lock().unwrap_or_else(|p| p.into_inner()) = Some(f);
    }

    pub fn ui_attached(&self) {
        self.ui_clients.fetch_add(1, Ordering::SeqCst);
    }

    pub fn ui_detached(&self) {
        let _ = self
            .ui_clients
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    pub fn browser_settings(&self) -> BrowserSettings {
        self.st().settings.browser.clone()
    }

    /// A download from the browser extension. Returns `Some(info)` when it was
    /// started directly, `None` when it waits for confirmation in the UI.
    pub fn browser_add(
        &self,
        mut req: AddRequest,
        ask: bool,
    ) -> Result<Option<DownloadInfo>, String> {
        if !is_supported_url(&req.url) {
            return Err("only http, https and ftp URLs are supported".into());
        }
        if ask {
            self.park_for_confirmation(req);
            return Ok(None);
        }
        let waiting = if req.media.is_none() {
            self.captured(&req)
        } else {
            None
        };
        if let Some(id) = waiting {
            let info = self.refresh(
                id,
                NewAddress {
                    url: req.url.trim().to_owned(),
                    referer: req.referer.take().filter(|v| !v.is_empty()),
                    cookie: req.cookie.take().filter(|v| !v.is_empty()),
                    user_agent: req.user_agent.take().filter(|v| !v.is_empty()),
                    proxy: self.browser_proxy(&req),
                },
            );
            crate::log!("download {id}: new address from the browser");
            info?;
            let st = self.store.load(id).map_err(|e| e.to_string())?;
            return Ok(st.as_ref().map(info_from_state));
        }
        if !self.st().settings.browser.confirm_dialog {
            req.allow_duplicate = true;
            req.start = true;
            return self.add(req).map(Some);
        }
        self.park_for_confirmation(req);
        Ok(None)
    }

    /// Wait for the browser to download this file again (`None` = stop waiting).
    pub fn capture_refresh(&self, id: Option<i64>) -> Result<(), String> {
        if let Some(id) = id {
            let st = self.store.load(id).map_err(|e| e.to_string())?;
            let st = st.ok_or("no such download")?;
            if st.status == Status::Completed {
                return Err("download is already complete".into());
            }
            if st.media.is_some() {
                return Err("a stream's address cannot be changed; add it again instead".into());
            }
        }
        *self.capture.lock().unwrap_or_else(|p| p.into_inner()) = id.map(|i| (i, Instant::now()));
        Ok(())
    }

    /// The download whose new address `req` is, if one waits for it.
    fn captured(&self, req: &AddRequest) -> Option<i64> {
        let mut g = self.capture.lock().unwrap_or_else(|p| p.into_inner());
        let (id, since) = (*g)?;
        if since.elapsed() > CAPTURE_WAIT {
            *g = None;
            return None;
        }
        let st = self.store.load(id).ok().flatten()?;
        if st.status == Status::Completed || !same_file(&st, req) {
            return None;
        }
        *g = None;
        Some(id)
    }

    /// The browser extension's proxy for this download, if the user allows it.
    fn browser_proxy(&self, req: &AddRequest) -> Option<String> {
        let p = req.proxy.as_deref()?;
        if !self.st().settings.browser.use_browser_proxy {
            return None;
        }
        vdm_engine::proxy::valid_address(p)
    }

    /// Replace a download's cookies (a new sign-in on the site).
    pub(crate) fn set_cookie(&self, id: i64, cookie: Option<String>) {
        let _ = self.edit(id, |s| s.request.cookie = cookie.clone());
    }

    /// Waiting, downloading, or about to do so by itself.
    pub(crate) fn is_busy(&self, id: i64) -> bool {
        let g = self.st();
        g.running.contains_key(&id)
            || g.waiting.contains_key(&id)
            || g.refreshing.contains(&id)
            || g.folder_wait.contains_key(&id)
    }

    /// Bring an open window to the front, or open one.
    pub fn show_ui(&self) {
        if self.ui_clients.load(Ordering::SeqCst) == 0 {
            self.launch_ui(false);
        } else {
            self.emit(Event::ShowUi);
        }
    }

    fn launch_ui(&self, background: bool) {
        if let Some(f) = self
            .ui_launcher
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            f(background);
        }
    }

    /// Change a download's speed limit (also while it runs).
    pub fn set_speed_limit(&self, id: i64, bytes_per_sec: Option<u64>) -> Result<(), String> {
        let limit = bytes_per_sec.filter(|b| *b > 0);
        if self
            .with_running(id, |r| r.handle.set_speed_limit(limit))
            .is_some()
        {
            return Ok(());
        }
        let mut s = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        s.speed_limit = limit;
        self.store.save(&s).map_err(|e| e.to_string())?;
        self.emit_changed(&s);
        Ok(())
    }

    /// The user's own note about a download (also while it runs).
    pub fn set_description(&self, id: i64, text: String) -> Result<(), String> {
        let text: String = text.trim().chars().take(1000).collect();
        self.edit(id, |s| s.description = text.clone())
    }

    /// "Options on completion" of one download (also while it runs).
    pub fn set_after(&self, id: i64, after: vdm_proto::AfterDownload) -> Result<(), String> {
        let after = clean_after(after);
        self.edit(id, |s| s.after = after.clone())
    }

    fn edit(&self, id: i64, f: impl Fn(&mut DownloadState)) -> Result<(), String> {
        let running = self.with_running(id, |r| r.handle.edit(&f)).is_some();
        let mut s = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        f(&mut s);
        // A running download saves the change with its next checkpoint.
        if !running {
            self.store.save(&s).map_err(|e| e.to_string())?;
        }
        let mut info = info_from_state(&s);
        if let Some(r) = self.st().running.get(&id) {
            overlay(&mut info, &r.handle.progress(), r.speed);
            info.queue_id = r.queue.clone();
            info.position = r.position;
        }
        self.emit(Event::Changed { download: info });
        Ok(())
    }

    /// Name and size of the file behind an address, without downloading it.
    pub fn probe_url(&self, req: AddRequest) -> Result<vdm_proto::UrlInfo, String> {
        let url = req.url.trim().to_owned();
        if !is_supported_url(&url) {
            return Err("only http, https and ftp URLs are supported".into());
        }
        if let Some(sel) = &req.media {
            return self.probe_media(&req, sel);
        }
        // A Windows Media stream has no size to ask for.
        if vdm_engine::media::mms::is_mms(&url) {
            let file_name = vdm_engine::media::mms::file_name(&url);
            let s = self.settings();
            return Ok(vdm_proto::UrlInfo {
                category: categorize_download(
                    &url,
                    req.referer.as_deref(),
                    &file_name,
                    &s.categories,
                )
                .map(|c| c.name.clone())
                .unwrap_or_default(),
                file_name,
                size: None,
                content_type: None,
            });
        }
        let f = self
            .engine()
            .fetch(&self.request_for(&req), &url, 0)
            .map_err(|e| e.to_string())?;
        if f.status >= 400 {
            return Err(vdm_engine::DownloadError::HttpStatus(f.status).to_string());
        }
        let s = self.settings();
        Ok(vdm_proto::UrlInfo {
            category: categorize_download(
                &url,
                req.referer.as_deref(),
                &f.file_name,
                &s.categories,
            )
            .map(|c| c.name.clone())
            .unwrap_or_default(),
            file_name: f.file_name,
            size: f.size,
            content_type: f.content_type,
        })
    }

    /// Name, size and category of the video `add` would download.
    fn probe_media(
        &self,
        req: &AddRequest,
        sel: &vdm_proto::MediaSelection,
    ) -> Result<vdm_proto::UrlInfo, String> {
        let info = self.media_probe(req.clone())?;
        let s = self.settings();
        let title = info.title.as_deref().filter(|t| !t.trim().is_empty());
        let file_name = format!(
            "{}.{}",
            media_stem(req, title, req.url.trim()),
            media_container(sel, &s)
        );
        let variant = match &sel.video {
            Some(id) => info.variants.iter().find(|v| v.id == *id),
            None => info.variants.first(),
        };
        Ok(vdm_proto::UrlInfo {
            category: categorize_download(
                &req.url,
                req.referer.as_deref(),
                &file_name,
                &s.categories,
            )
            .map(|c| c.name.clone())
            .unwrap_or_default(),
            file_name,
            // The size of the video is not the size of its sound.
            size: variant.filter(|_| !sel.audio_only).and_then(|v| v.size),
            content_type: None,
        })
    }

    /// Store or delete (empty password) a proxy, dial-up or site password.
    pub fn set_secret(
        &self,
        kind: &str,
        key: &str,
        username: &str,
        password: &str,
    ) -> Result<(), String> {
        let target = match kind {
            "proxy" => creds::proxy_target(),
            "dialup" => creds::dialup_target(),
            "site" if !key.trim().is_empty() => creds::site_target(key),
            _ => return Err("kind must be \"proxy\" or \"site\" with a host".into()),
        };
        let r = if password.is_empty() {
            creds::delete(&target)
        } else {
            creds::write(&target, username, password)
        };
        r.map_err(|e| format!("Credential Manager: {e}"))?;
        // Proxy password changes take effect for new connections.
        let s = self.settings();
        let mut g = self.st();
        g.engine = engine_for(&self.store, &s, &g.limits);
        Ok(())
    }

    /// Stored secrets as `proxy` / `site:<host>` (never the passwords).
    pub fn list_secrets(&self) -> Vec<String> {
        creds::list()
            .into_iter()
            .filter_map(|t| {
                let rest = t.strip_prefix(creds::PREFIX)?;
                if rest == "proxy" || rest == "dialup" {
                    Some(rest.to_owned())
                } else {
                    rest.strip_prefix("site/").map(|h| format!("site:{h}"))
                }
            })
            .collect()
    }

    pub fn take_pending(&self) -> Vec<PendingAdd> {
        std::mem::take(&mut self.pending.lock().unwrap_or_else(|p| p.into_inner()).1)
    }

    pub fn subscribe(&self) -> UnboundedReceiver<Event> {
        let (tx, rx) = unbounded_channel();
        self.subscribers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(tx);
        rx
    }

    pub fn emit(&self, e: Event) {
        self.subscribers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|tx| tx.send(e.clone()).is_ok());
    }

    fn emit_changed(&self, st: &DownloadState) {
        self.emit(Event::Changed {
            download: info_from_state(st),
        });
    }

    pub fn settings(&self) -> Settings {
        self.st().settings.clone()
    }

    pub fn set_settings(&self, s: Settings) -> Result<Settings, String> {
        let s = settings::normalize(s);
        settings::save(&self.store, &s)?;
        crate::i18n::set_language(&s.language);
        let autostart = s.start_with_windows;
        let was = self.st().settings.start_with_windows;
        {
            let mut g = self.st();
            g.engine = engine_for(&self.store, &s, &g.limits);
            g.settings = s.clone();
            // Re-evaluate schedules for the current minute (a time set to "now" applies now).
            g.last_minute = 0;
        }
        self.dialer.retry();
        // The registry Run value is the truth (the installer may set it too);
        // it is written only when the setting changes, and never by isolated
        // (test) instances.
        if autostart != was && autostart_managed() {
            let cmd = std::env::current_exe()
                .ok()
                .map(|p| format!("\"{}\" --background", p.display()));
            let res = crate::winutil::set_autostart(
                AUTOSTART_NAME,
                if autostart { cmd.as_deref() } else { None },
            );
            if let Err(e) = res {
                crate::log!("autostart update failed: {e}");
            }
        }
        self.emit(Event::SettingsChanged {
            settings: s.clone(),
        });
        self.tick();
        Ok(s)
    }

    // -- queries -----------------------------------------------------------

    pub fn list(&self) -> Result<Vec<DownloadInfo>, String> {
        let all = self.store.list().map_err(|e| e.to_string())?;
        let g = self.st();
        Ok(all
            .iter()
            .map(|s| {
                let mut info = info_from_state(s);
                if let Some(r) = g.running.get(&s.id) {
                    overlay(&mut info, &r.handle.progress(), r.speed);
                    info.queue_id = r.queue.clone();
                    info.position = r.position;
                }
                info
            })
            .collect())
    }

    pub fn detail(&self, id: i64) -> Result<DownloadDetail, String> {
        let st = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        let mut info = info_from_state(&st);
        let to_seg = |s: &vdm_engine::Segment, active: bool| SegmentInfo {
            start: s.start,
            end: (s.end != UNKNOWN_END).then_some(s.end),
            pos: s.pos,
            active,
        };
        let mut segments: Vec<SegmentInfo> = st.segments.iter().map(|s| to_seg(s, false)).collect();
        if let Some(r) = self.st().running.get(&id) {
            let p = r.handle.progress();
            overlay(&mut info, &p, r.speed);
            segments = p.segments.iter().map(|(s, a)| to_seg(s, *a)).collect();
        }
        Ok(DownloadDetail {
            info,
            segments,
            final_url: st.final_url.clone(),
            content_type: st.content_type.clone(),
            etag: st.validators.etag.clone(),
            last_modified: st.validators.last_modified.clone(),
            checksum: st
                .checksum
                .as_ref()
                .map(|c| format!("{:?}:{}", c.algo, c.hex).to_ascii_lowercase()),
            referer: st.request.referer.clone(),
        })
    }

    // -- commands ----------------------------------------------------------

    pub fn add(&self, req: AddRequest) -> Result<DownloadInfo, String> {
        let url = req.url.trim().to_owned();
        if !is_supported_url(&url) {
            return Err("only http, https and ftp URLs are supported".into());
        }
        let s = self.settings();
        if !req.allow_duplicate {
            if let Some(id) = self.store.find_by_url(&url).map_err(|e| e.to_string())? {
                return Err(format!(
                    "duplicate:{id}: this address is already in the download list"
                ));
            }
        }
        // Streaming media: resolve the selection into tracks now (reads the manifest).
        let mut site_title: Option<String> = None;
        let mut site_headers: Vec<(String, String)> = Vec::new();
        let media = match &req.media {
            Some(sel) => {
                let mut sel = sel.clone();
                sel.container = media_container(&sel, &s);
                if sel.source == "site" {
                    let page = page_media(&req);
                    let m = match page {
                        // The page told the addresses (Facebook): no need to read it again.
                        Some(p) if !p.listing => Arc::new(p),
                        page => {
                            let m = self.read_site(&url, false, self.page_access(&req))?;
                            if let (Some(p), Some(id)) = (page, sel.video.clone()) {
                                let q = site_media::matching_quality(&p, &m, &id, &sel.container);
                                sel.video = q.or(Some(id));
                            }
                            m
                        }
                    };
                    let (plan, source, headers) = self
                        .engine()
                        .site_plan(
                            &self.request_for(&req),
                            &m,
                            &url,
                            &sel,
                            vdm_engine::now_unix(),
                        )
                        .map_err(|e| e.to_string())?;
                    site_title = m.title.clone();
                    site_headers = headers;
                    let mut ms = vdm_engine::media::MediaState::new(plan);
                    ms.site = Some(source);
                    Some(ms)
                } else {
                    let plan = self
                        .engine()
                        .media_plan(&self.request_for(&req), &sel)
                        .map_err(|e| e.to_string())?;
                    Some(vdm_engine::media::MediaState::new(plan))
                }
            }
            None => None,
        };
        let user_name = req
            .file_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(sanitize_filename);
        let user_name = match &media {
            // Name from the user, the page title, or the manifest; extension = container.
            Some(m) => Some(format!(
                "{}.{}",
                media_stem(&req, site_title.as_deref(), &url),
                m.plan.container
            )),
            None => user_name,
        };
        let guess = user_name
            .clone()
            .or_else(|| url_filename(&url).map(|n| sanitize_filename(&n)))
            .unwrap_or_default();
        let (dest, category) = match req
            .dest_dir
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            Some(d) => {
                if !Path::new(d).is_absolute() {
                    return Err("destination folder must be an absolute path".into());
                }
                // Unknown type stays pending (empty) and is decided from the server's name.
                (
                    PathBuf::from(d),
                    categorize_download(&url, req.referer.as_deref(), &guess, &s.categories)
                        .map(|c| c.name.clone())
                        .unwrap_or_default(),
                )
            }
            // Unknown type: decided after the server names the file (empty = pending).
            None => {
                match categorize_download(&url, req.referer.as_deref(), &guess, &s.categories) {
                    Some(c) => (PathBuf::from(&c.folder), c.name.clone()),
                    None => (PathBuf::from(&s.default_dir), String::new()),
                }
            }
        };
        // A category the user picked: its folder, unless a folder was given too.
        let chosen = req
            .category
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty());
        let known = chosen.and_then(|c| s.categories.iter().find(|k| k.name == c));
        let (dest, category) = match (known, chosen) {
            (Some(c), _)
                if req
                    .dest_dir
                    .as_deref()
                    .is_some_and(|d| !d.trim().is_empty()) =>
            {
                (dest, c.name.clone())
            }
            (Some(c), _) => (PathBuf::from(&c.folder), c.name.clone()),
            (None, Some(GENERAL))
                if req
                    .dest_dir
                    .as_deref()
                    .is_some_and(|d| !d.trim().is_empty()) =>
            {
                (dest, GENERAL.to_owned())
            }
            (None, Some(GENERAL)) => (PathBuf::from(&s.default_dir), GENERAL.to_owned()),
            _ => (dest, category),
        };
        let mut st = DownloadState::new(url, dest);
        st.description = req
            .description
            .as_deref()
            .unwrap_or_default()
            .trim()
            .chars()
            .take(1000)
            .collect();
        st.temp_dir = s.temp_dir.as_ref().map(PathBuf::from);
        st.max_connections = req
            .connections
            .unwrap_or(s.default_connections)
            .clamp(1, 32);
        st.category = category;
        st.dest_explicit = req
            .dest_dir
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty());
        if let Some(n) = user_name {
            st.file_name = Some(n);
            st.user_file_name = true;
        }
        if media.is_some() {
            st.resumable = true;
            st.media = media;
        }
        if let Some(c) = req
            .checksum
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            st.checksum = Some(
                Checksum::parse(c)
                    .ok_or("invalid checksum (use sha256:<hex>, sha1:<hex> or md5:<hex>)")?,
            );
        }
        st.request.proxy = self.browser_proxy(&req);
        st.after = clean_after(req.after.unwrap_or_default());
        st.request.referer = req.referer.filter(|v| !v.is_empty());
        st.request.cookie = req.cookie.filter(|v| !v.is_empty());
        st.request.user_agent = req
            .user_agent
            .filter(|v| !v.is_empty())
            .or_else(|| Some(s.user_agent.clone()).filter(|v| !v.is_empty()));
        st.request.headers = req.headers;
        apply_site_headers(&mut st.request, &site_headers);
        st.request.username = req.username.filter(|v| !v.is_empty());
        if st.media.is_some() {
            // A plan already holds resolved segment addresses; keep the manifest's.
            st.final_url = None;
        }
        st.status = if req.start {
            Status::Queued
        } else {
            Status::Paused
        };
        st.queue_id = req
            .queue_id
            .filter(|q| s.queues.iter().any(|c| c.id == *q))
            .unwrap_or_else(|| MAIN_QUEUE.to_owned());
        st.position = next_position();
        self.store.insert(&mut st).map_err(|e| e.to_string())?;
        {
            let mut g = self.st();
            if let (Some(u), Some(p)) = (st.request.username.as_deref(), req.password.as_deref()) {
                // Kept in Credential Manager so the download still works after a restart.
                if let Err(e) = creds::write(&creds::download_target(st.id), u, p) {
                    crate::log!("could not save the password for download {}: {e}", st.id);
                }
            }
            if req.start {
                enqueue(&mut g, &st);
            }
        }
        crate::log!(
            "added download {} ({})",
            st.id,
            crate::log::redact(&st.request.url)
        );
        self.emit_changed(&st);
        self.tick();
        Ok(info_from_state(&st))
    }

    pub(crate) fn engine(&self) -> Arc<Engine> {
        self.st().engine.clone()
    }

    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn grabber(&self) -> &crate::grabber::service::Grabber {
        &self.grabber
    }

    /// Download an existing record again, replacing its file in place when it
    /// had completed. `Ok(false)`: it is already waiting or running.
    pub(crate) fn redownload_in_place(&self, id: i64) -> Result<bool, String> {
        if self.st().running.contains_key(&id) {
            return Ok(false);
        }
        let st = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        match st.status {
            Status::Completed => {
                let mut st = st;
                st.replace_path = st.final_path.clone().filter(|p| p.exists());
                self.requeue_fresh(st);
                Ok(true)
            }
            Status::Paused | Status::Failed => {
                self.resume(&[id]);
                Ok(true)
            }
            Status::Queued | Status::Downloading => Ok(false),
        }
    }

    /// Request (headers, cookies, credentials) for reading a manifest.
    fn request_for(&self, req: &AddRequest) -> vdm_engine::Request {
        let mut r = vdm_engine::Request {
            url: req.url.trim().to_owned(),
            referer: req.referer.clone().filter(|v| !v.is_empty()),
            cookie: req.cookie.clone().filter(|v| !v.is_empty()),
            user_agent: req
                .user_agent
                .clone()
                .filter(|v| !v.is_empty())
                .or_else(|| Some(self.settings().user_agent).filter(|v| !v.is_empty())),
            headers: req.headers.clone(),
            username: req.username.clone().filter(|v| !v.is_empty()),
            password: req.password.clone().filter(|v| !v.is_empty()),
            proxy: self.browser_proxy(req),
        };
        if r.username.is_none() {
            if let Some((u, p)) = site_login_for(&r.url, &self.settings().network.site_logins) {
                r.username = Some(u);
                r.password = Some(p);
            }
        }
        r
    }

    /// Read a video page with yt-dlp; reused for a few minutes (menu, then download).
    fn read_site(
        &self,
        page_url: &str,
        fresh: bool,
        from: PageAccess,
    ) -> Result<Arc<SiteMedia>, String> {
        self.read_site_as(page_url, fresh, true, from)
    }

    /// How the browser reached the page of a request.
    fn page_access(&self, req: &AddRequest) -> PageAccess {
        PageAccess {
            proxy: self.browser_proxy(req),
            referer: req.referer.clone(),
            cookie: req.cookie.clone(),
        }
    }

    /// `quick`: try the faster way first (YouTube).
    fn read_site_as(
        &self,
        page_url: &str,
        fresh: bool,
        quick: bool,
        from: PageAccess,
    ) -> Result<Arc<SiteMedia>, String> {
        let key = page_url.trim().to_owned();
        let cached = || {
            let mut c = self.site_cache.lock().unwrap_or_else(|p| p.into_inner());
            c.retain(|_, (t, _)| t.elapsed() < SITE_CACHE);
            c.get(&key).filter(|_| !fresh).map(|(_, m)| m.clone())
        };
        if let Some(m) = cached() {
            return Ok(m);
        }
        // Another request may be reading this page: wait for its answer.
        let reading = {
            let mut r = self.site_reading.lock().unwrap_or_else(|p| p.into_inner());
            r.retain(|_, l| Arc::strong_count(l) > 1);
            r.entry(key.clone()).or_default().clone()
        };
        let _reading = reading.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(m) = cached() {
            return Ok(m);
        }
        let s = self.settings();
        if !s.media.use_ytdlp {
            return Err("reading video pages is turned off (Options → Media)".into());
        }
        let exe = crate::ytdlp::find(&s.media.ytdlp_path).ok_or(
            "yt-dlp was not found: reinstall Velocity or choose yt-dlp.exe in Options → Media",
        )?;
        let proxy = from.proxy.or_else(|| match proxy_config(&s.network) {
            ProxyConfig::Manual { url, .. } => Some(url),
            _ => None,
        });
        let referer = from.referer.filter(|r| !r.is_empty() && *r != key);
        let cookie = from.cookie.filter(|c| !c.is_empty());
        let try_with = |quick: bool, impersonate: bool, cookie: Option<String>| {
            let opt = crate::ytdlp::ProbeOptions {
                proxy: proxy.clone(),
                quick,
                referer: referer.clone(),
                cookie,
                impersonate,
            };
            site_media::parse(&crate::ytdlp::probe(
                &exe,
                &crate::ytdlp::known_address(&key),
                &opt,
            )?)
        };
        // First like any visitor. A site that turns programs away is asked
        // again as a browser, then (only if the user allows cookies) signed in.
        let full = || {
            let quick = false;
            let first = match try_with(quick, false, None) {
                Err(e) if !crate::ytdlp::hopeless(&e) => e,
                r => return r,
            };
            let refused = crate::ytdlp::refused(&first);
            let second = match refused {
                true => try_with(quick, true, None),
                false => Err(first.clone()),
            };
            match (second, &cookie) {
                (Err(_), Some(c)) => try_with(quick, refused, Some(c.clone())).map_err(|_| first),
                (r, _) => r.map_err(|_| first),
            }
        };
        let usable = |m: &SiteMedia| m.live || m.formats.iter().any(|f| f.has_video());
        let youtube = crate::ytdlp::is_youtube(&key);
        let once = || {
            if quick && youtube {
                match try_with(true, false, None) {
                    Ok(m) if usable(&m) => return Ok(m),
                    Err(e) if crate::ytdlp::hopeless(&e) => return Err(e),
                    // Asking the same again changes nothing: signed in, or not at all.
                    Err(e) if crate::ytdlp::wants_sign_in(&e) => {
                        return match &cookie {
                            Some(c) => try_with(false, false, Some(c.clone())),
                            None => Err(e),
                        }
                    }
                    _ => {}
                }
            }
            full()
        };
        let explained = |e: String| {
            crate::log!("could not read a video page: {e}");
            crate::ytdlp::explain(&e, cookie.is_some())
        };
        let mut m = once().map_err(explained)?;
        // YouTube sometimes hands out addresses that give the first megabyte
        // only: noticed here, not in the middle of the download.
        for _ in 0..3 {
            if !youtube || self.whole_files(&m) {
                break;
            }
            crate::log!("YouTube gave incomplete addresses, reading the page again");
            m = once().map_err(explained)?;
        }
        let m = Arc::new(m);
        let mut c = self.site_cache.lock().unwrap_or_else(|p| p.into_inner());
        if c.len() >= 50 {
            c.clear();
        }
        c.insert(key, (Instant::now(), m.clone()));
        Ok(m)
    }

    /// False when the server refuses the end of a file it lists.
    fn whole_files(&self, m: &SiteMedia) -> bool {
        let Some((f, size)) = m
            .formats
            .iter()
            .filter(|f| f.is_file())
            .find_map(|f| f.filesize.filter(|s| *s > 2_000_000).map(|s| (f, s)))
        else {
            return true;
        };
        let mut r = vdm_engine::Request {
            url: f.url.clone(),
            proxy: self.browser_proxy(&AddRequest::default()),
            ..Default::default()
        };
        apply_site_headers(&mut r, &f.headers);
        !matches!(
            self.engine().part_status(&r, &f.url, size - 1000),
            Some(401 | 403)
        )
    }

    /// Forget pages read by yt-dlp (after updating it).
    pub fn clear_site_cache(&self) {
        self.site_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    /// Qualities and tracks of an HLS/DASH manifest, or of a video page
    /// (`add.media.source == "site"`, read by yt-dlp).
    pub fn media_probe(&self, req: AddRequest) -> Result<vdm_proto::MediaInfo, String> {
        if req.media.as_ref().is_some_and(|m| m.source == "site") {
            if !is_supported_url(&req.url) || req.url.trim().to_ascii_lowercase().starts_with("ftp")
            {
                return Err("only http and https pages are supported".into());
            }
            let s = self.settings();
            let m = match page_media(&req) {
                Some(m) => {
                    if m.listing {
                        if !s.media.use_ytdlp {
                            return Err(
                                "reading video pages is turned off (Options → Media)".into()
                            );
                        }
                        // Read the addresses while the user chooses a quality.
                        if let Some(me) = self.self_arc() {
                            let (url, from) = (req.url.clone(), self.page_access(&req));
                            let _ = std::thread::Builder::new()
                                .name("vdm-site-read".into())
                                .spawn(move || {
                                    let _ = me.read_site(&url, false, from);
                                });
                        }
                    }
                    Arc::new(m)
                }
                None => self.read_site(&req.url, false, self.page_access(&req))?,
            };
            let mut info = site_media::info(&m, &s.media.container);
            info.ffmpeg_available = find_ffmpeg(&s.media.ffmpeg_path).is_some();
            return Ok(info);
        }
        if !is_supported_url(&req.url) {
            return Err("only http and https URLs are supported".into());
        }
        let mut info = self
            .engine()
            .media_info(&self.request_for(&req))
            .map_err(|e| e.to_string())?;
        info.ffmpeg_available = find_ffmpeg(&self.settings().media.ffmpeg_path).is_some();
        Ok(info)
    }

    fn with_running<R>(&self, id: i64, f: impl FnOnce(&mut Running) -> R) -> Option<R> {
        self.st().running.get_mut(&id).map(f)
    }

    pub fn pause(&self, ids: &[i64]) {
        for &id in ids {
            let was_running = self.with_running(id, |r| {
                if r.pending == Pending::None {
                    r.pending = Pending::Pause;
                }
                r.handle.pause();
            });
            if was_running.is_some() {
                continue;
            }
            self.st().waiting.remove(&id);
            if let Ok(Some(mut s)) = self.store.load(id) {
                if s.status == Status::Queued {
                    s.status = Status::Paused;
                    if self.store.save(&s).is_ok() {
                        self.emit_changed(&s);
                    }
                }
            }
        }
    }

    pub fn resume(&self, ids: &[i64]) {
        self.dialer.retry();
        for &id in ids {
            if self.st().running.contains_key(&id) {
                continue;
            }
            let Ok(Some(mut s)) = self.store.load(id) else {
                continue;
            };
            if !matches!(s.status, Status::Paused | Status::Failed | Status::Queued) {
                continue;
            }
            s.status = Status::Queued;
            s.error = None;
            if self.store.save(&s).is_ok() {
                enqueue(&mut self.st(), &s);
                self.emit_changed(&s);
            }
        }
        self.tick();
    }

    pub fn pause_all(&self) {
        let ids: Vec<i64> = {
            let g = self.st();
            g.running
                .keys()
                .copied()
                .chain(g.waiting.keys().copied())
                .collect()
        };
        self.pause(&ids);
    }

    pub fn resume_all(&self) {
        let ids: Vec<i64> = self
            .store
            .list()
            .unwrap_or_default()
            .iter()
            .filter(|s| matches!(s.status, Status::Paused | Status::Failed))
            .map(|s| s.id)
            .collect();
        self.resume(&ids);
    }

    /// Remove downloads from the list, with their files if asked. A download
    /// whose file could not be deleted stays in the list and is named in the error.
    pub fn remove(&self, ids: &[i64], files: FileFate) -> Result<(), String> {
        let mut kept = Vec::new();
        for &id in ids {
            let running = self.with_running(id, |r| {
                r.pending = Pending::Remove { files };
                r.handle.pause();
            });
            if running.is_none() {
                self.st().waiting.remove(&id);
                if let Ok(Some(s)) = self.store.load(id) {
                    if let Err(e) = self.finish_remove(&s, files) {
                        kept.push(e);
                    }
                }
            }
        }
        if kept.is_empty() {
            return Ok(());
        }
        let more = kept.len().saturating_sub(5);
        kept.truncate(5);
        let mut msg = format!(
            "These files could not be deleted. Close the program that uses them and try again.\n\n{}",
            kept.join("\n")
        );
        if more > 0 {
            msg.push_str(&format!("\n… +{more}"));
        }
        Err(msg)
    }

    fn finish_remove(&self, s: &DownloadState, files: FileFate) -> Result<(), String> {
        if files != FileFate::Keep {
            if let Some(p) = s.final_path.as_ref().filter(|p| p.exists()) {
                let r = match files {
                    FileFate::Delete => crate::winutil::delete_for_good(p),
                    _ => crate::winutil::recycle(p),
                };
                if let Err(e) = r {
                    crate::log!("could not delete file of download {}: {e}", s.id);
                    return Err(p.display().to_string());
                }
            }
        }
        // Part files are incomplete data owned by us: always remove them.
        if let Some(p) = s.temp_path.as_ref().filter(|p| p.exists()) {
            remove_parts(p);
        }
        if self.store.delete(s.id).is_ok() {
            let _ = creds::delete(&creds::download_target(s.id));
            self.emit(Event::Removed { ids: vec![s.id] });
        }
        Ok(())
    }

    pub fn restart(&self, id: i64) -> Result<(), String> {
        if self
            .with_running(id, |r| {
                r.pending = Pending::Restart;
                r.handle.pause();
            })
            .is_some()
        {
            return Ok(());
        }
        let s = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        self.requeue_fresh(s);
        Ok(())
    }

    fn requeue_fresh(&self, mut s: DownloadState) {
        if let Some(p) = s.temp_path.take() {
            remove_parts(&p);
        }
        if let Some(m) = s.media.as_mut() {
            m.progress.iter_mut().for_each(|p| *p = Default::default());
        }
        s.note = None;
        s.segments.clear();
        s.total_size = None;
        s.final_path = None;
        s.completed_at = None;
        s.resumable = false;
        s.validators = Default::default();
        s.final_url = None;
        s.error = None;
        s.status = Status::Queued;
        if self.store.save(&s).is_ok() {
            enqueue(&mut self.st(), &s);
            self.emit_changed(&s);
            self.tick();
        }
    }

    /// Replace an expired URL. The engine validates size and validators on
    /// resume, so a different file is detected instead of mixed in.
    /// Move and/or rename a finished download's file. Never overwrites a file;
    /// the name is sanitized like every downloaded name.
    pub fn move_download(
        &self,
        id: i64,
        dest_dir: Option<String>,
        file_name: Option<String>,
    ) -> Result<DownloadInfo, String> {
        if self.st().running.contains_key(&id) {
            return Err("the download is running".into());
        }
        let mut st = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        if st.status != Status::Completed {
            return Err("only finished downloads can be moved or renamed".into());
        }
        let from = st
            .final_path
            .clone()
            .filter(|p| p.is_file())
            .ok_or("the downloaded file is no longer there")?;
        let dir = match dest_dir.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            Some(d) => {
                let d = PathBuf::from(d);
                if !d.is_absolute() {
                    return Err("the folder must be a full path".into());
                }
                d
            }
            None => from.parent().map(Path::to_path_buf).ok_or("no folder")?,
        };
        let name = match file_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            Some(n) => sanitize_filename(n),
            None => from
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .ok_or("no file name")?,
        };
        let to = dir.join(&name);
        if to == from {
            return Ok(info_from_state(&st));
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Renaming only the letter case is a move onto "itself" on Windows: allowed.
        let same_file =
            to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase();
        if to.exists() && !same_file {
            return Err(format!("{} already exists", to.display()));
        }
        fsutil::move_no_replace(&from, &to)
            .or_else(|e| {
                if same_file {
                    std::fs::rename(&from, &to)
                } else {
                    Err(e)
                }
            })
            .map_err(|e| format!("could not move the file: {e}"))?;
        st.final_path = Some(to);
        st.dest_dir = dir;
        st.dest_explicit = true;
        st.file_name = Some(name);
        st.user_file_name = true;
        self.store.save(&st).map_err(|e| e.to_string())?;
        self.emit_changed(&st);
        Ok(info_from_state(&st))
    }

    pub fn refresh_url(&self, id: i64, url: String) -> Result<(), String> {
        if !is_supported_url(&url) {
            return Err("only http, https and ftp URLs are supported".into());
        }
        self.refresh(
            id,
            NewAddress {
                url,
                ..Default::default()
            },
        )
    }

    fn refresh(&self, id: i64, new: NewAddress) -> Result<(), String> {
        if matches!(self.store.load(id), Ok(Some(ref d)) if d.media.is_some()) {
            return Err("a stream's address cannot be changed; add it again instead".into());
        }
        if self
            .with_running(id, |r| {
                r.pending = Pending::Refresh(Box::new(new.clone()));
                r.handle.pause();
            })
            .is_some()
        {
            return Ok(());
        }
        let mut s = self
            .store
            .load(id)
            .map_err(|e| e.to_string())?
            .ok_or("no such download")?;
        if s.status == Status::Completed {
            return Err("download is already complete".into());
        }
        new.apply(&mut s);
        self.store.save(&s).map_err(|e| e.to_string())?;
        enqueue(&mut self.st(), &s);
        self.emit_changed(&s);
        self.tick();
        Ok(())
    }

    // -- scheduling --------------------------------------------------------

    /// Collect finished downloads, start queued ones, publish progress.
    pub fn tick(&self) {
        let finished: Vec<(i64, Running)> = {
            let mut g = self.st();
            let ids: Vec<i64> = g
                .running
                .iter()
                .filter(|(_, r)| r.handle.is_finished())
                .map(|(k, _)| *k)
                .collect();
            ids.into_iter()
                .filter_map(|id| g.running.remove(&id).map(|r| (id, r)))
                .collect()
        };
        for (_, r) in finished {
            let pending = r.pending.clone();
            let (queue, position, last_bytes) = (r.queue.clone(), r.position, r.last_bytes);
            let mut st = r.handle.wait();
            // Count the bytes received since the last quota measurement.
            self.add_quota_bytes(st.downloaded().saturating_sub(last_bytes));
            if st.queue_id != queue || st.position != position {
                st.queue_id = queue;
                st.position = position;
                let _ = self.store.save(&st);
            }
            self.on_finished(st, pending);
        }
        if !self.stopping.load(Ordering::SeqCst) {
            self.apply_sync_results();
            self.start_queued();
            self.housekeeping();
            self.check_folder_waits();
            self.purge_history();
            self.grabber.tick(self);
        }
        self.publish_progress();
    }

    fn on_finished(&self, mut st: DownloadState, pending: Pending) {
        match pending {
            Pending::Remove { files } => {
                // Unfinished: there is no finished file that could be in use.
                let _ = self.finish_remove(&st, files);
            }
            Pending::Restart => self.requeue_fresh(st),
            Pending::Refresh(new) => {
                new.apply(&mut st);
                if self.store.save(&st).is_ok() {
                    enqueue(&mut self.st(), &st);
                    self.emit_changed(&st);
                }
            }
            Pending::Requeue => {
                if st.status == Status::Paused {
                    st.status = Status::Queued;
                    if self.store.save(&st).is_ok() {
                        enqueue(&mut self.st(), &st);
                    }
                } else if st.status == Status::Completed {
                    self.post_complete(&mut st);
                }
                self.emit_changed(&st);
            }
            Pending::None | Pending::Pause => {
                if st.status == Status::Completed {
                    self.post_complete(&mut st);
                } else if st.status == Status::Failed {
                    if pending == Pending::None && self.wait_for_folder(&mut st) {
                        return;
                    }
                    if pending == Pending::None && self.retry_site_after_refresh(&mut st) {
                        self.start_queued();
                        return;
                    }
                    crate::log!("download {} failed: {:?}", st.id, st.error);
                    if pending == Pending::None {
                        crate::sound::play(&self.settings().sounds.failed);
                    }
                }
                self.emit_changed(&st);
            }
        }
    }

    fn post_complete(&self, st: &mut DownloadState) {
        let s = self.settings();
        // Category was pending (unknown type at add time): file it now.
        if st.category.is_empty() {
            let name = st.file_name.clone().unwrap_or_default();
            match categorize_download(
                &st.request.url,
                st.request.referer.as_deref(),
                &name,
                &s.categories,
            ) {
                Some(c) => {
                    if let Some(from) = st.final_path.clone().filter(|_| !st.dest_explicit) {
                        let folder = PathBuf::from(&c.folder);
                        let moved = std::fs::create_dir_all(&folder)
                            .and_then(|_| fsutil::finalize_into(&from, &folder, &name));
                        match moved {
                            Ok(to) => {
                                st.final_path = Some(to);
                                st.dest_dir = folder;
                            }
                            Err(e) => {
                                crate::log!("could not move download {} to {}: {e}", st.id, c.name)
                            }
                        }
                    }
                    st.category = c.name.clone();
                }
                None => st.category = GENERAL.into(),
            }
            let _ = self.store.save(st);
        }
        if s.mark_of_the_web {
            if let Some(p) = &st.final_path {
                let host = st.final_url.as_deref().unwrap_or(&st.request.url);
                if let Err(e) = crate::motw::mark(p, host, st.request.referer.as_deref()) {
                    crate::log!("mark of the web failed for download {}: {e}", st.id);
                }
            }
        }
        crate::log!("download {} completed", st.id);
        if s.scan.enabled {
            if let Some(p) = st.final_path.clone() {
                self.start_scan(st.id, p, &s.scan);
            }
        }
        self.grabber.on_complete(st);
        if s.notify_on_complete {
            let name = st.file_name.clone().unwrap_or_else(|| "File".into());
            self.notify(crate::i18n::t("download_complete"), &name);
        }
        crate::sound::play(&s.sounds.complete);
        if st.after.hide_dialog {
            let name = st.file_name.clone().unwrap_or_default();
            for a in &st.after.actions {
                self.perform(a, &crate::i18n::f("download_done", &[&name]));
            }
        }
    }

    /// Scan a finished file on its own thread; the result becomes the
    /// download's note (and a notification when something was found).
    fn start_scan(&self, id: i64, path: PathBuf, cfg: &vdm_proto::ScanSettings) {
        let Some(me) = self.self_arc() else { return };
        let cmd = crate::scan::command_for(cfg);
        let _ = std::thread::Builder::new()
            .name("vdm-scan".into())
            .spawn(move || {
                let outcome = match cmd {
                    Ok((prog, args)) => {
                        crate::scan::scan(&prog, &args, &path, crate::scan::TIMEOUT)
                    }
                    Err(e) => crate::scan::Outcome::Error(e),
                };
                crate::log!("virus scan of download {id}: {outcome:?}");
                let Some(note) = crate::scan::note_for(&outcome) else {
                    return;
                };
                if let Ok(Some(mut st)) = me.store.load(id) {
                    st.note = Some(match st.note.take() {
                        Some(n) if !n.is_empty() => format!("{n}\n{note}"),
                        _ => note.clone(),
                    });
                    if me.store.save(&st).is_ok() {
                        me.emit_changed(&st);
                    }
                    if matches!(outcome, crate::scan::Outcome::Flagged(_)) {
                        let name = st.file_name.clone().unwrap_or_else(|| "File".into());
                        me.notify(crate::i18n::t("scan_warning"), &format!("{name}: {note}"));
                    }
                }
            });
    }

    /// Start waiting downloads: running queues in their configured order, then
    /// by position, within the global and per-queue limits and the quota.
    /// Read a site video's page again for fresh addresses, keep the progress
    /// of tracks that did not change, and queue it again.
    fn refresh_site(&self, id: i64) {
        let now = vdm_engine::now_unix();
        let result = (|| -> Result<DownloadState, String> {
            let st = self
                .store
                .load(id)
                .map_err(|e| e.to_string())?
                .ok_or("removed")?;
            let ms = st.media.clone().ok_or("not a media download")?;
            let src = ms.site.clone().ok_or("not a site video")?;
            let refresh = |quick: bool| {
                let from = PageAccess {
                    proxy: st.request.proxy.clone(),
                    referer: st.request.referer.clone(),
                    cookie: st.request.cookie.clone(),
                };
                let m = self.read_site_as(&src.page_url, true, quick, from)?;
                self.engine()
                    .site_refresh(&st.request, &m, &ms.plan, &src, now)
                    .map_err(|e| e.to_string())
            };
            // The quick way may not list a format chosen earlier.
            let (plan, keep, headers) = match refresh(true) {
                Err(_) if crate::ytdlp::is_youtube(&src.page_url) => refresh(false)?,
                r => r?,
            };
            let mut progress = ms.progress.clone();
            progress.resize(plan.tracks.len(), Default::default());
            for (p, k) in progress.iter_mut().zip(&keep) {
                if !k {
                    *p = Default::default();
                }
            }
            // The download may have been paused or removed meanwhile: reload.
            let mut st = self
                .store
                .load(id)
                .map_err(|e| e.to_string())?
                .ok_or("removed")?;
            apply_site_headers(&mut st.request, &headers);
            st.media = Some(vdm_engine::media::MediaState {
                plan,
                progress,
                site: Some(site_media::SiteSource {
                    resolved_at: now,
                    ..src
                }),
            });
            Ok(st)
        })();
        self.st().refreshing.remove(&id);
        match result {
            Ok(st) => {
                if self.store.save(&st).is_ok() && st.status == Status::Queued {
                    enqueue(&mut self.st(), &st);
                }
                self.start_queued();
            }
            Err(e) if e == "removed" => {}
            Err(e) => {
                if let Ok(Some(mut st)) = self.store.load(id) {
                    if st.status == Status::Queued {
                        st.status = Status::Failed;
                        st.error = Some(vdm_engine::DownloadError::SiteFailed(e));
                        let _ = self.store.save(&st);
                        self.emit_changed(&st);
                    }
                }
            }
        }
    }

    /// A download failed writing because its folder's drive is gone (a USB
    /// disk, a network share): wait for it instead of failing.
    fn wait_for_folder(&self, st: &mut DownloadState) -> bool {
        if !matches!(
            st.error,
            Some(vdm_engine::DownloadError::Io(_) | vdm_engine::DownloadError::Persist(_))
        ) {
            return false;
        }
        let dirs = [Some(st.dest_dir.clone()), st.temp_dir.clone()];
        let Some(root) = dirs
            .into_iter()
            .flatten()
            .filter_map(|d| d.ancestors().last().map(Path::to_path_buf))
            .find(|r| !r.as_os_str().is_empty() && !r.exists())
        else {
            return false;
        };
        st.status = Status::Paused;
        st.error = None;
        st.note = Some(crate::i18n::f(
            "folder_waiting",
            &[&root.display().to_string()],
        ));
        if self.store.save(st).is_err() {
            return false;
        }
        crate::log!("download {} waits for {}", st.id, root.display());
        self.st().folder_wait.insert(st.id, root);
        self.emit_changed(st);
        true
    }

    /// Resume downloads whose folder's drive is back (checked every few seconds).
    fn check_folder_waits(&self) {
        let back: Vec<i64> = {
            let mut g = self.st();
            if g.folder_wait.is_empty()
                || g.last_folder_check
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
            {
                return;
            }
            g.last_folder_check = Some(Instant::now());
            let back: Vec<i64> = g
                .folder_wait
                .iter()
                .filter(|(_, root)| root.exists())
                .map(|(id, _)| *id)
                .collect();
            for id in &back {
                g.folder_wait.remove(id);
            }
            back
        };
        for id in back {
            let Ok(Some(mut st)) = self.store.load(id) else {
                continue;
            };
            // Resumed, removed or paused by the user meanwhile: leave it.
            if st.status != Status::Paused || st.note.is_none() {
                continue;
            }
            st.status = Status::Queued;
            st.note = None;
            if self.store.save(&st).is_ok() {
                enqueue(&mut self.st(), &st);
                self.emit_changed(&st);
            }
        }
    }

    /// Finished downloads older than the history limit (list entries only).
    fn purge_history(&self) {
        let days = {
            let mut g = self.st();
            if g.last_history_purge
                .is_some_and(|t| t.elapsed() < Duration::from_secs(3600))
            {
                return;
            }
            g.last_history_purge = Some(Instant::now());
            g.settings.history_days
        };
        if days == 0 {
            return;
        }
        let Ok(all) = self.store.list() else {
            return;
        };
        let ids = expired_history(&all, vdm_engine::now_unix(), days);
        if !ids.is_empty() {
            crate::log!(
                "history: removing {} finished downloads older than {days} days",
                ids.len()
            );
            let _ = self.remove(&ids, FileFate::Keep); // list only: nothing can be in use
        }
    }

    /// A site video stopped because its addresses expired (HTTP 403/410):
    /// queue it again so the page is read anew (at most four times).
    fn retry_site_after_refresh(&self, st: &mut DownloadState) -> bool {
        let expired = match &st.error {
            Some(vdm_engine::DownloadError::HttpStatus(401 | 403 | 410)) => true,
            Some(vdm_engine::DownloadError::RetriesExhausted(m)) => {
                m.contains("HTTP 403") || m.contains("HTTP 410")
            }
            _ => false,
        };
        let Some(src) = st.media.as_mut().and_then(|m| m.site.as_mut()) else {
            return false;
        };
        if !expired || src.refresh_failures >= 4 {
            return false;
        }
        src.refresh_failures += 1;
        src.resolved_at = 0;
        st.status = Status::Queued;
        st.error = None;
        if self.store.save(st).is_err() {
            return false;
        }
        crate::log!(
            "download {}: site addresses expired, reading the page again",
            st.id
        );
        enqueue(&mut self.st(), st);
        self.emit_changed(st);
        true
    }

    fn start_queued(&self) {
        if !self.dial_ready() {
            return;
        }
        let mut g = self.st();
        if g.quota_reached {
            return;
        }
        let order: HashMap<&str, usize> = g
            .settings
            .queues
            .iter()
            .enumerate()
            .map(|(i, q)| (q.id.as_str(), i))
            .collect();
        let mut candidates: Vec<(usize, i64, i64, String)> = g
            .waiting
            .iter()
            .filter(|(_, w)| g.queue_running.get(&w.queue).copied().unwrap_or(false))
            .map(|(id, w)| {
                (
                    order.get(w.queue.as_str()).copied().unwrap_or(usize::MAX),
                    w.position,
                    *id,
                    w.queue.clone(),
                )
            })
            .collect();
        drop(order);
        candidates.sort();
        let mut started = Vec::new();
        let mut refresh = Vec::new();
        for (_, _, id, queue) in candidates {
            if g.running.len() >= g.settings.max_parallel as usize {
                break;
            }
            let (cap, retries) = g
                .settings
                .queues
                .iter()
                .find(|q| q.id == queue)
                .map(|q| (q.max_parallel, q.max_retries))
                .unwrap_or((0, None));
            if cap > 0 && g.running.values().filter(|r| r.queue == queue).count() >= cap as usize {
                continue;
            }
            g.waiting.remove(&id);
            let Ok(Some(mut st)) = self.store.load(id) else {
                continue;
            };
            if st.status != Status::Queued {
                continue;
            }
            // Site video addresses expire: read the page again first.
            if let Some(src) = st.media.as_ref().and_then(|m| m.site.as_ref()) {
                if vdm_engine::now_unix() - src.resolved_at > SITE_FRESH_SECS {
                    if g.refreshing.insert(id) {
                        refresh.push(id);
                    }
                    continue;
                }
            }
            if st.request.username.is_some() {
                st.request.password = creds::read(&creds::download_target(id)).map(|(_, p)| p);
            } else if let Some((u, p)) =
                site_login_for(&st.request.url, &g.settings.network.site_logins)
            {
                st.request.username = Some(u);
                st.request.password = Some(p);
            }
            st.last_try_at = Some(vdm_engine::now_unix());
            let handle = g.engine.start_with(st.clone(), retries);
            g.had_work.insert(queue.clone());
            g.running.insert(
                id,
                Running {
                    handle,
                    samples: VecDeque::new(),
                    speed: 0,
                    pending: Pending::None,
                    queue,
                    position: st.position,
                    last_bytes: st.downloaded(),
                },
            );
            let mut info = info_from_state(&st);
            info.status = "downloading".into();
            started.push(info);
        }
        drop(g);
        if let Some(me) = self.self_arc() {
            for id in refresh {
                let me = me.clone();
                let _ = std::thread::Builder::new()
                    .name("vdm-site-refresh".into())
                    .spawn(move || me.refresh_site(id));
            }
        }
        let any = !started.is_empty();
        for info in started {
            self.emit(Event::Changed { download: info });
        }
        if any {
            self.emit_queues();
        }
    }

    /// False while the chosen dial-up / VPN connection must be connected first.
    /// Downloads then stay waiting; they never start over another connection.
    fn dial_ready(&self) -> bool {
        let cfg = {
            let g = self.st();
            if !g.settings.dialup.enabled || g.settings.dialup.entry.is_empty() {
                return true;
            }
            let work = g
                .waiting
                .values()
                .any(|w| g.queue_running.get(&w.queue).copied().unwrap_or(false));
            if !work || g.quota_reached {
                return true;
            }
            g.settings.dialup.clone()
        };
        if self.dialer.connected(&cfg.entry) {
            return true;
        }
        if let Some(me) = self.self_arc() {
            let entry = cfg.entry.clone();
            self.dialer.dial(cfg, move |r| match r {
                Ok(()) => me.tick(),
                Err(e) => {
                    crate::log!("dial-up connection failed: {e}");
                    me.notify(
                        crate::i18n::t("dial_failed"),
                        &crate::i18n::f("dial_failed_body", &[&entry, &e]),
                    );
                }
            });
        }
        false
    }

    // -- queues ----------------------------------------------------------------

    fn persist_queue_state(&self, g: &State) {
        if let Ok(j) = serde_json::to_string(&g.queue_running) {
            let _ = self.store.set_setting(QUEUE_STATE_KEY, &j);
        }
    }

    pub fn queue_statuses(&self) -> Vec<QueueStatus> {
        let g = self.st();
        g.settings
            .queues
            .iter()
            .map(|q| QueueStatus {
                id: q.id.clone(),
                name: q.name.clone(),
                running: g.queue_running.get(&q.id).copied().unwrap_or(false),
                downloading: g.running.values().filter(|r| r.queue == q.id).count() as u32,
                waiting: g.waiting.values().filter(|w| w.queue == q.id).count() as u32,
                quota_reached: g.quota_reached,
            })
            .collect()
    }

    fn emit_queues(&self) {
        let queues = self.queue_statuses();
        self.emit(Event::Queues { queues });
    }

    pub fn start_queue(&self, queue_id: &str) -> Result<(), String> {
        let in_tray;
        {
            let mut g = self.st();
            if !g.settings.queues.iter().any(|q| q.id == queue_id) {
                return Err(format!("no queue \"{queue_id}\""));
            }
            let was = g.queue_running.insert(queue_id.to_owned(), true);
            if was != Some(true) {
                crate::sound::play(&g.settings.sounds.queue_started);
            }
            self.persist_queue_state(&g);
            in_tray =
                g.settings.show_progress_window && g.waiting.values().any(|w| w.queue == queue_id);
        }
        // The UI lists the queue's downloads near the clock.
        if in_tray && self.ui_clients.load(Ordering::SeqCst) == 0 {
            self.launch_ui(true);
        }
        self.dialer.retry();
        crate::log!("queue {queue_id} started");
        self.emit_queues();
        self.tick();
        Ok(())
    }

    /// Stop a queue: its running downloads go back to waiting (not paused).
    pub fn stop_queue(&self, queue_id: &str) {
        {
            let mut g = self.st();
            g.queue_running.insert(queue_id.to_owned(), false);
            g.had_work.remove(queue_id);
            for r in g.running.values_mut().filter(|r| r.queue == queue_id) {
                if r.pending == Pending::None {
                    r.pending = Pending::Requeue;
                }
                r.handle.pause();
            }
            self.persist_queue_state(&g);
        }
        crate::log!("queue {queue_id} stopped");
        self.emit_queues();
    }

    pub fn move_to_queue(&self, ids: &[i64], queue_id: &str) -> Result<(), String> {
        if !self.settings().queues.iter().any(|q| q.id == queue_id) {
            return Err(format!("no queue \"{queue_id}\""));
        }
        for &id in ids {
            let pos = next_position();
            if self
                .with_running(id, |r| {
                    r.queue = queue_id.to_owned();
                    r.position = pos;
                })
                .is_some()
            {
                continue;
            }
            let Ok(Some(mut st)) = self.store.load(id) else {
                continue;
            };
            st.queue_id = queue_id.to_owned();
            st.position = pos;
            if self.store.save(&st).is_ok() {
                let mut g = self.st();
                if g.waiting.contains_key(&id) {
                    enqueue(&mut g, &st);
                }
                drop(g);
                self.emit_changed(&st);
            }
        }
        self.emit_queues();
        self.tick();
        Ok(())
    }

    /// Put `ids` before `before` in its queue (or at the end of the first id's queue).
    pub fn reorder(&self, ids: &[i64], before: Option<i64>) -> Result<(), String> {
        let all = self.store.list().map_err(|e| e.to_string())?;
        let anchor = before
            .or_else(|| ids.first().copied())
            .ok_or("nothing to move")?;
        let queue = {
            let g = self.st();
            match g.running.get(&anchor) {
                Some(r) => r.queue.clone(),
                None => all
                    .iter()
                    .find(|d| d.id == anchor)
                    .map(|d| queue_of(d, &g.settings))
                    .ok_or("no such download")?,
            }
        };
        let current_pos = |d: &DownloadState| {
            self.st()
                .running
                .get(&d.id)
                .map(|r| r.position)
                .unwrap_or(d.position)
        };
        let mut order: Vec<(i64, i64)> = all
            .iter()
            .filter(|d| !ids.contains(&d.id) && queue_of(d, &self.settings()) == queue)
            .map(|d| (current_pos(d), d.id))
            .collect();
        order.sort();
        let mut seq: Vec<i64> = order.into_iter().map(|(_, id)| id).collect();
        let at = before
            .and_then(|b| seq.iter().position(|x| *x == b))
            .unwrap_or(seq.len());
        for (k, id) in ids.iter().enumerate() {
            seq.insert(at + k, *id);
        }
        for (i, id) in seq.iter().enumerate() {
            let pos = (i as i64 + 1) * 1000;
            if self
                .with_running(*id, |r| {
                    r.queue = queue.clone();
                    r.position = pos;
                })
                .is_some()
            {
                continue;
            }
            if let Some(mut st) = all.iter().find(|d| d.id == *id).cloned() {
                if st.position != pos || st.queue_id != queue {
                    st.position = pos;
                    st.queue_id = queue.clone();
                    if self.store.save(&st).is_ok() {
                        let mut g = self.st();
                        if g.waiting.contains_key(id) {
                            enqueue(&mut g, &st);
                        }
                        drop(g);
                        self.emit_changed(&st);
                    }
                }
            }
        }
        self.emit_queues();
        Ok(())
    }

    pub fn set_exit_handler(&self, f: ExitHandler) {
        *self.exit_handler.lock().unwrap_or_else(|p| p.into_inner()) = Some(f);
    }

    /// Schedules (once per minute), quota, finished queues, synchronization.
    fn housekeeping(&self) {
        let now = schedule::local_now();
        let key = now.minute_key();
        let due: Vec<(String, Due)> = {
            let mut g = self.st();
            if g.last_minute == key {
                Vec::new()
            } else {
                g.last_minute = key;
                g.settings
                    .queues
                    .iter()
                    .flat_map(|q| {
                        schedule::due(&q.schedule, &now)
                            .into_iter()
                            .map(move |d| (q.id.clone(), d))
                    })
                    .collect()
            }
        };
        for (q, d) in due {
            match d {
                Due::Start => {
                    let _ = self.start_queue(&q);
                }
                Due::Stop => self.stop_queue(&q),
            }
        }
        self.update_quota();
        let finished: Vec<QueueConfig> = {
            let mut g = self.st();
            let mut out = Vec::new();
            for q in g.settings.queues.clone() {
                let busy = g.waiting.values().any(|w| w.queue == q.id)
                    || g.running.values().any(|r| r.queue == q.id);
                if g.had_work.contains(&q.id) && !busy && !g.quota_reached {
                    g.had_work.remove(&q.id);
                    out.push(q);
                }
            }
            out
        };
        for q in finished {
            crate::log!("queue {} finished", q.id);
            if q.id != MAIN_QUEUE && q.sync_minutes == 0 {
                self.stop_queue(&q.id);
            }
            crate::sound::play(&self.settings().sounds.queue_finished);
            self.run_after(&q);
        }
        self.start_sync_checks();
    }

    fn run_after(&self, q: &QueueConfig) {
        let done = crate::i18n::f("queue_done", &[&q.name]);
        for a in std::iter::once(&q.after).chain(&q.after_more) {
            self.perform(a, &done);
        }
    }

    /// Run a completion action; `done` says what finished (for notifications).
    pub(crate) fn perform(&self, a: &vdm_proto::AfterAction, done: &str) {
        if a.kind == "none" || a.kind.is_empty() {
            return;
        }
        let notify = |t: &str, b: &str| self.notify(t, b);
        let exit = || {
            if let Some(f) = self
                .exit_handler
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
            {
                f();
            }
        };
        crate::log!("running completion action {}", a.kind);
        if let Err(e) = crate::actions::perform(a, done, &notify, &exit) {
            crate::log!("completion action {} failed: {e}", a.kind);
        }
    }

    fn add_quota_bytes(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let minute = vdm_engine::now_unix() / 60;
        let mut g = self.st();
        match g.quota_buckets.back_mut() {
            Some(b) if b.0 == minute => b.1 += bytes,
            _ => g.quota_buckets.push_back((minute, bytes)),
        }
    }

    /// Download quota: X MB per Y hours (sliding window, per-minute buckets).
    fn update_quota(&self) {
        let minute = vdm_engine::now_unix() / 60;
        let mut changed = false;
        let reached;
        {
            let mut g = self.st();
            let mut delta = 0u64;
            for r in g.running.values_mut() {
                let d = r.handle.progress().downloaded;
                delta += d.saturating_sub(r.last_bytes);
                r.last_bytes = d;
            }
            match g.quota_buckets.back_mut() {
                Some(b) if b.0 == minute => b.1 += delta,
                _ => g.quota_buckets.push_back((minute, delta)),
            }
            let q = g.settings.quota.clone();
            let window = (q.hours.max(1) as i64) * 60;
            while g
                .quota_buckets
                .front()
                .is_some_and(|b| b.0 <= minute - window)
            {
                g.quota_buckets.pop_front();
            }
            let used: u64 = g.quota_buckets.iter().map(|b| b.1).sum();
            reached = q.enabled && used >= q.megabytes.saturating_mul(1024 * 1024);
            if reached != g.quota_reached {
                g.quota_reached = reached;
                changed = true;
                if reached {
                    for r in g.running.values_mut() {
                        if r.pending == Pending::None {
                            r.pending = Pending::Requeue;
                        }
                        r.handle.pause();
                    }
                }
            }
        }
        if changed {
            if reached {
                crate::log!("download quota reached");
                self.notify(
                    crate::i18n::t("quota_reached"),
                    crate::i18n::t("quota_body"),
                );
            }
            self.emit_queues();
        }
    }

    fn sync_interval(q: &QueueConfig) -> Option<Duration> {
        if q.sync_minutes == 0 {
            return None;
        }
        // Test hook: seconds instead of minutes.
        if let Some(secs) = std::env::var("VDM_TEST_SYNC_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            return Some(Duration::from_secs(secs));
        }
        Some(Duration::from_secs(q.sync_minutes as u64 * 60))
    }

    /// Periodic synchronization: re-check finished files of running sync queues
    /// in the background; changed ones are downloaded again (replacing the file).
    fn start_sync_checks(&self) {
        if self.sync_busy.load(Ordering::SeqCst) {
            return;
        }
        let (due_queues, engine) = {
            let mut g = self.st();
            let now = Instant::now();
            let mut due = Vec::new();
            for q in g.settings.queues.clone() {
                let Some(iv) = Self::sync_interval(&q) else {
                    continue;
                };
                if !g.queue_running.get(&q.id).copied().unwrap_or(false) {
                    continue;
                }
                if g.last_sync
                    .get(&q.id)
                    .is_some_and(|t| now.duration_since(*t) < iv)
                {
                    continue;
                }
                g.last_sync.insert(q.id.clone(), now);
                due.push(q.id.clone());
            }
            (due, g.engine.clone())
        };
        if due_queues.is_empty() {
            return;
        }
        let settings = self.settings();
        let candidates: Vec<DownloadState> = self
            .store
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter(|d| {
                d.status == Status::Completed && due_queues.contains(&queue_of(d, &settings))
            })
            .collect();
        if candidates.is_empty() {
            return;
        }
        self.sync_busy.store(true, Ordering::SeqCst);
        let (busy, changed) = (self.sync_busy.clone(), self.sync_changed.clone());
        let spawned = std::thread::Builder::new()
            .name("vdm-sync".into())
            .spawn(move || {
                for st in candidates {
                    match engine.check_remote(&st) {
                        Ok(true) => changed
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .push(st.id),
                        Ok(false) => {}
                        Err(e) => {
                            crate::log!("synchronization check of download {} failed: {e}", st.id)
                        }
                    }
                }
                busy.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.sync_busy.store(false, Ordering::SeqCst);
        }
    }

    fn apply_sync_results(&self) {
        let ids: Vec<i64> =
            std::mem::take(&mut *self.sync_changed.lock().unwrap_or_else(|p| p.into_inner()));
        for id in ids {
            if let Ok(Some(mut st)) = self.store.load(id) {
                if st.status != Status::Completed {
                    continue;
                }
                crate::log!("download {id} changed on the server; downloading the new version");
                st.replace_path = st.final_path.clone();
                self.requeue_fresh(st);
            }
        }
    }

    pub fn watches_clipboard(&self) -> bool {
        self.st().settings.clipboard_monitor
    }

    /// The user copied something in any program: offer the links to files in it
    /// (types of the capture list), all in one window.
    pub fn clipboard_copied(&self, copied: &crate::clipboard::Copied) {
        let s = self.settings();
        if !s.clipboard_monitor {
            return;
        }
        let known = |ext: &str| s.browser.extensions.iter().any(|p| glob(p, ext));
        let found = crate::clipboard::links(copied, &known);
        if found.is_empty() {
            return;
        }
        {
            let mut last = self
                .last_clipboard
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let now = found.join("\n");
            if *last == now {
                return;
            }
            *last = now;
        }
        self.park_all(found.into_iter().map(|url| AddRequest {
            url,
            start: true,
            ..Default::default()
        }));
    }

    fn park_for_confirmation(&self, req: AddRequest) {
        self.park_all([req]);
    }

    /// One window asks about all of them.
    fn park_all(&self, reqs: impl IntoIterator<Item = AddRequest>) {
        {
            let mut g = self.pending.lock().unwrap_or_else(|p| p.into_inner());
            for add in reqs {
                let pending_id = g.0;
                g.0 += 1;
                g.1.push(PendingAdd { pending_id, add });
            }
        }
        self.emit(Event::PendingAdd);
        if self.ui_clients.load(Ordering::SeqCst) == 0 {
            self.launch_ui(true);
        }
    }

    pub fn prevent_sleep_wanted(&self) -> bool {
        let g = self.st();
        g.settings.prevent_sleep && !g.running.is_empty()
    }

    fn publish_progress(&self) {
        let items: Vec<ProgressItem> = {
            let mut g = self.st();
            let now = Instant::now();
            g.running
                .iter_mut()
                .map(|(id, r)| {
                    let p = r.handle.progress();
                    r.samples.push_back((now, p.downloaded));
                    while r
                        .samples
                        .front()
                        .is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(3))
                    {
                        r.samples.pop_front();
                    }
                    r.speed = match (r.samples.front(), r.samples.back()) {
                        (Some(a), Some(b)) if b.0 > a.0 => {
                            (b.1.saturating_sub(a.1) as f64 / (b.0 - a.0).as_secs_f64()) as u64
                        }
                        _ => 0,
                    };
                    ProgressItem {
                        id: *id,
                        status: "downloading".into(),
                        file_name: p.file_name.clone(),
                        downloaded: p.downloaded,
                        total: p.total,
                        speed: r.speed,
                        connections: p.connections as u32,
                    }
                })
                .collect()
        };
        if !items.is_empty() {
            self.emit(Event::Progress { items });
        }
    }

    pub fn has_running(&self) -> bool {
        !self.st().running.is_empty()
    }

    fn any_finished(&self) -> bool {
        self.st().running.values().any(|r| r.handle.is_finished())
    }

    /// Run `tick` every 500 ms, and when a download ends, until shutdown.
    pub fn start_ticker(self: &Arc<Self>) -> std::thread::JoinHandle<()> {
        let m = self.clone();
        std::thread::Builder::new()
            .name("vdm-manager".into())
            .spawn(move || {
                let mut awake = false;
                let mut last_update_tick = Instant::now() - Duration::from_secs(3600);
                while !m.stopping.load(Ordering::SeqCst) {
                    m.tick();
                    if last_update_tick.elapsed() >= Duration::from_secs(60) {
                        last_update_tick = Instant::now();
                        m.updater.tick(&m);
                    }
                    // Execution state is per thread: this long-lived thread holds it.
                    let want = m.prevent_sleep_wanted();
                    if want != awake {
                        crate::winutil::keep_awake(want);
                        awake = want;
                    }
                    // A finished download is taken care of at once.
                    for _ in 0..10 {
                        std::thread::sleep(Duration::from_millis(50));
                        if m.any_finished() {
                            break;
                        }
                    }
                }
                crate::winutil::keep_awake(false);
            })
            .expect("spawning the manager thread")
    }

    /// Pause everything (saving checkpoints), wait for downloads to stop, and
    /// tell clients we are exiting. Paused-by-shutdown downloads are marked
    /// queued again so they resume at next start.
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.grabber.shutdown();
        let running: Vec<(i64, Running)> = self.st().running.drain().collect();
        for (_, r) in &running {
            r.handle.pause();
        }
        for (_, r) in running {
            let pending = r.pending.clone();
            let mut st = r.handle.wait();
            if pending == Pending::None && st.status == Status::Paused {
                st.status = Status::Queued;
                let _ = self.store.save(&st);
            } else {
                self.on_finished(st, pending);
            }
        }
        self.emit(Event::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_login_host_matching() {
        assert!(host_matches("files.example.com", "example.com"));
        assert!(host_matches("example.com", "Example.com"));
        assert!(!host_matches("notexample.com", "example.com"));
        assert!(host_matches("a.example.com", "*.example.com"));
        assert!(!host_matches("example.com", "*.example.com"));
        assert!(!host_matches("example.com", " "));
    }

    #[test]
    fn proxy_config_from_settings() {
        let mut n = NetworkSettings {
            proxy_mode: "manual".into(),
            proxy_url: "proxy.test:3128".into(),
            ..Default::default()
        };
        match proxy_config(&n) {
            ProxyConfig::Manual { url, username, .. } => {
                assert_eq!(url, "http://proxy.test:3128");
                assert_eq!(username, None);
            }
            other => panic!("{other:?}"),
        }
        n.proxy_url = "socks5h://s:1080".into();
        assert!(
            matches!(proxy_config(&n), ProxyConfig::Manual { url, .. } if url == "socks5h://s:1080")
        );
        n.proxy_url.clear();
        assert_eq!(proxy_config(&n), ProxyConfig::None);
        n.proxy_mode = "system".into();
        assert_eq!(proxy_config(&n), ProxyConfig::System);
    }

    #[test]
    fn clipboard_urls_are_offered_for_confirmation() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let m = Manager::new(store);
        let copy = |t: &str| {
            m.clipboard_copied(&crate::clipboard::Copied {
                text: t.into(),
                html: String::new(),
            })
        };
        copy("https://dl.example.test/setup.exe");
        assert!(m.take_pending().is_empty(), "off by default (opt-in)");
        let mut s = m.settings();
        s.clipboard_monitor = true;
        m.set_settings(s).unwrap();
        copy("  https://dl.example.test/setup.exe ");
        let p = m.take_pending();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].add.url, "https://dl.example.test/setup.exe");
        copy("https://dl.example.test/setup.exe");
        assert!(
            m.take_pending().is_empty(),
            "same text twice is offered once"
        );
        for not_offered in ["https://example.test/page.html", "file:///C:/a.zip", ""] {
            copy(not_offered);
        }
        assert!(m.take_pending().is_empty());
        copy("ftp://files.example.test/archive.r01");
        assert_eq!(m.take_pending().len(), 1, "wildcard extension r0?");
        copy("Both parts: https://x.test/a.zip and https://x.test/b.zip.");
        let urls: Vec<_> = m.take_pending().into_iter().map(|p| p.add.url).collect();
        assert_eq!(urls, ["https://x.test/a.zip", "https://x.test/b.zip"]);
    }

    #[test]
    fn wildcard_extensions() {
        assert!(glob("zip", "ZIP"));
        assert!(glob("r0?", "r01"));
        assert!(!glob("r0?", "r012"));
        assert!(glob("*", "anything"));
        assert!(!glob("exe", "msi"));
    }

    #[test]
    fn history_limit() {
        let mk = |id, status, done: Option<i64>| {
            let mut s = DownloadState::new("https://a.test/x", PathBuf::from(r"C:\d"));
            s.id = id;
            s.status = status;
            s.completed_at = done;
            s
        };
        let day = 86_400;
        let now = 100 * day;
        let all = vec![
            mk(1, Status::Completed, Some(now - 10 * day)),
            mk(2, Status::Completed, Some(now - 2 * day)),
            mk(3, Status::Failed, Some(now - 50 * day)),
            mk(4, Status::Paused, None),
        ];
        assert_eq!(expired_history(&all, now, 7), vec![1]);
        assert_eq!(expired_history(&all, now, 1), vec![1, 2]);
    }

    #[test]
    fn url_support() {
        assert!(is_supported_url("https://example.com/a.zip"));
        assert!(is_supported_url("http://example.com/"));
        assert!(is_supported_url("ftp://example.com/pub/a.iso"));
        assert!(!is_supported_url("file:///C:/Windows/win.ini"));
        assert!(!is_supported_url("javascript:alert(1)"));
        assert!(!is_supported_url(""));
    }
}
