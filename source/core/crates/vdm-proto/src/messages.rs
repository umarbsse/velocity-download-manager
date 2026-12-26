//! IPC messages between `vdmcore` and its clients (UI, native-messaging host).
//!
//! JSON, snake_case. Every client→core message is a [`Request`] with an `id`;
//! core answers with a [`Response`] carrying the same `id`, and may push
//! [`Event`]s at any time to clients that sent `subscribe`.
//! The C# mirror lives in `ui/Velocity.Core/Ipc/Messages.cs`; shared fixtures in
//! `docs/ipc-fixtures/` are checked by tests on both sides.

use serde::{Deserialize, Serialize};

use crate::grabber::{GrabberProject, GrabberRun};
use crate::media::{MediaSelection, MediaSettings};

/// Bumped on incompatible changes. Clients send it in `hello`.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    #[serde(flatten)]
    pub body: RequestBody,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RequestBody {
    /// Must be the first message. `token` is read from the token file.
    Hello {
        token: String,
        client: String,
        protocol: u32,
    },
    /// Receive events on this connection from now on.
    Subscribe,
    List,
    Detail {
        download_id: i64,
    },
    Add(AddRequest),
    Pause {
        ids: Vec<i64>,
    },
    Resume {
        ids: Vec<i64>,
    },
    PauseAll,
    ResumeAll,
    /// Remove records; optionally move the files to the Recycle Bin, or with
    /// `permanent` delete them for good.
    Remove {
        ids: Vec<i64>,
        delete_files: bool,
        #[serde(default)]
        permanent: bool,
    },
    /// Restart a download from scratch (e.g. after the remote file changed).
    Restart {
        download_id: i64,
    },
    /// Point an existing download at a new URL (expired links). Core checks
    /// that size and validators still match before continuing.
    RefreshUrl {
        download_id: i64,
        url: String,
    },
    /// Wait for the browser to download the same file again and take its new
    /// address (expired links); `None` stops waiting. A `Changed` event tells
    /// when it arrived.
    CaptureRefresh {
        #[serde(default)]
        download_id: Option<i64>,
    },
    /// Move and/or rename a finished download's file (never overwrites).
    /// Result: the updated `DownloadInfo`.
    MoveDownload {
        download_id: i64,
        /// New folder (absolute); `None` = keep.
        #[serde(default)]
        dest_dir: Option<String>,
        /// New file name; `None` = keep.
        #[serde(default)]
        file_name: Option<String>,
    },
    GetSettings,
    SetSettings {
        // Boxed: the settings are much larger than every other request.
        settings: Box<Settings>,
    },
    /// Ask other UI windows to come to the front (single-instance handoff).
    ShowUi,
    /// A download handed over by the browser. Core either starts it, or (when
    /// the confirm dialog is enabled) parks it and asks the UI to confirm.
    BrowserAdd {
        add: AddRequest,
        /// Ask the user in any case (command line, `vdm:` links).
        #[serde(default)]
        ask: bool,
    },
    /// Browser-integration settings only (what the extension may see).
    GetBrowserConfig,
    /// Downloads waiting for confirmation in the UI; removes them from the queue.
    TakePendingAdds,
    /// Ask the server for a file's name and size without downloading it.
    /// Result: `UrlInfo`.
    ProbeUrl {
        add: AddRequest,
    },
    /// The user's own note about a download (empty = none).
    SetDescription {
        download_id: i64,
        description: String,
    },
    /// What to do when this download completes, also while it runs.
    SetAfter {
        download_id: i64,
        after: AfterDownload,
    },
    /// Names of the Windows dial-up / VPN connections. Result: `Vec<String>`.
    DialupEntries,
    /// Change one download's speed limit (bytes/s; `None` = unlimited), also while running.
    SetSpeedLimit {
        download_id: i64,
        bytes_per_sec: Option<u64>,
    },
    /// Store a password in Windows Credential Manager (`kind` = "proxy", "dialup" or "site";
    /// `key` = host for sites). An empty password deletes it.
    SetSecret {
        kind: String,
        key: String,
        username: String,
        password: String,
    },
    /// Which secrets exist (no passwords are ever returned).
    ListSecrets,
    /// Start or stop a queue (stopping moves its running downloads back to waiting).
    StartQueue {
        queue_id: String,
    },
    StopQueue {
        queue_id: String,
    },
    /// Move downloads to another queue (they keep their status).
    MoveToQueue {
        ids: Vec<i64>,
        queue_id: String,
    },
    /// Reorder within a queue: put `ids` before `before` (or at the end when `None`).
    Reorder {
        ids: Vec<i64>,
        before: Option<i64>,
    },
    /// Current state of every queue.
    QueueStatus,
    /// Read an HLS/DASH manifest (`add.url`, with its headers), or a video
    /// page when `add.media.source` is `site` (through yt-dlp), and list the
    /// qualities, audio and subtitle tracks. Result: `MediaInfo`.
    MediaProbe {
        add: AddRequest,
    },
    /// Site grabber projects with their latest run. Result: `Vec<GrabberProjectInfo>`.
    GrabberList,
    /// Create (`id` 0) or update a project. Result: the saved `GrabberProject`.
    GrabberSave {
        project: GrabberProject,
    },
    GrabberDelete {
        project_id: i64,
    },
    /// Explore the site. With `download_all`, every file found is downloaded
    /// when the crawl ends; otherwise the results wait for `grabber_download`.
    GrabberStart {
        project_id: i64,
        download_all: bool,
    },
    GrabberStop {
        project_id: i64,
    },
    /// Cookies of a sign-in on the site's own page, used for this project until
    /// vdmcore stops (never written to disk with the project). Empty = signed out.
    GrabberSignIn {
        project_id: i64,
        cookies: Vec<crate::grabber::SiteCookie>,
    },
    /// Files found by the latest run. Result: `GrabberResults`.
    GrabberResults {
        project_id: i64,
    },
    /// Download these files (addresses from the results).
    GrabberDownload {
        project_id: i64,
        urls: Vec<String>,
    },
    /// Update state without contacting the server. Result: `UpdateStatus`.
    UpdateStatus,
    /// Read the signed update information from the configured server now.
    /// Result: `UpdateStatus`.
    UpdateCheck,
    /// Download the installer of the available update in the background
    /// (progress and result arrive as `update` events). Result: `UpdateStatus`.
    UpdateDownload,
    /// Verify the downloaded installer again, start it and exit vdmcore.
    UpdateInstall,
    /// yt-dlp path, version and JavaScript runtime. Result: `YtdlpStatus`.
    YtdlpStatus,
    /// Update yt-dlp with its own updater (contacts GitHub; user action only).
    /// Result: `YtdlpStatus`.
    YtdlpUpdate,
    /// Stop all downloads (saving progress) and exit vdmcore.
    Shutdown,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AddRequest {
    pub url: String,
    /// Destination folder; empty = category folder from settings.
    pub dest_dir: Option<String>,
    pub file_name: Option<String>,
    pub connections: Option<u32>,
    pub checksum: Option<String>,
    /// Start now (true) or add paused (false).
    pub start: bool,
    pub referer: Option<String>,
    pub cookie: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Add even if the same address is already in the list. When false, core
    /// answers with an error starting with `duplicate:<id>`.
    pub allow_duplicate: bool,
    /// Page title or other hint from the browser (for display only).
    pub page_title: Option<String>,
    /// Queue to add to (default `main`).
    pub queue_id: Option<String>,
    /// `url` is an HLS/DASH manifest: download these tracks and merge them.
    pub media: Option<MediaSelection>,
    /// What the browser extension read from the open video page (JSON shaped
    /// like yt-dlp's): qualities and, for some sites, stream addresses.
    pub page_media: Option<String>,
    /// Category chosen by the user; empty = by file type and site.
    pub category: Option<String>,
    /// The user's own note about the download.
    pub description: Option<String>,
    /// Proxy for this download only, `scheme://host:port` (the browser's proxy
    /// extension); used only while the user allows it in the options.
    pub proxy: Option<String>,
    /// What to do when it completes ("Options on completion").
    pub after: Option<AfterDownload>,
}

/// A browser download waiting for the user's confirmation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PendingAdd {
    pub pending_id: u64,
    pub add: AddRequest,
}

/// Browser-integration settings, also sent to the extension.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserSettings {
    /// Catch browser downloads at all.
    pub enabled: bool,
    /// File extensions to catch (lower-case, no dot; `*`/`?` wildcards).
    pub extensions: Vec<String>,
    /// Sites whose downloads are never caught.
    pub excluded_sites: Vec<String>,
    /// If not empty, only these sites are caught.
    pub included_sites: Vec<String>,
    /// Skip files smaller than this (KB); 0 = no minimum.
    pub min_size_kb: u64,
    /// Show the add dialog before starting a caught download.
    pub confirm_dialog: bool,
    /// Send the browser's cookies for the download's site (needed for downloads
    /// behind a sign-in). Off until the user opts in.
    pub send_cookies: bool,
    /// Key held while clicking a link that keeps the download in the browser:
    /// `alt`, `ctrl`, `shift` or empty (none).
    pub bypass_key: String,
    /// Key held while clicking a link that always hands it to Velocity.
    pub force_key: String,
    /// Browser context-menu items the user turned off: `link`, `media`,
    /// `selection`, `all`.
    pub hidden_menus: Vec<String>,
    /// Show a "Download" button when several links are selected on a page.
    pub selection_button: bool,
    /// Download through the proxy a browser extension (VPN) has set. Off until
    /// the user opts in.
    pub use_browser_proxy: bool,
}

pub const DEFAULT_CAPTURE_EXTENSIONS: &[&str] = &[
    "7z",
    "ace",
    "arj",
    "bz2",
    "cab",
    "gz",
    "gzip",
    "img",
    "iso",
    "lzh",
    "lzma",
    "r0?",
    "r1?",
    "rar",
    "tar",
    "tgz",
    "txz",
    "xz",
    "z",
    "zip",
    "zst",
    "apk",
    "appx",
    "appxbundle",
    "bin",
    "deb",
    "dmg",
    "exe",
    "msi",
    "msix",
    "msixbundle",
    "msu",
    "pkg",
    "rpm",
    "aac",
    "aif",
    "aiff",
    "ape",
    "flac",
    "m4a",
    "mp3",
    "mpa",
    "ogg",
    "opus",
    "ra",
    "wav",
    "wma",
    "3g2",
    "3gp",
    "asf",
    "avi",
    "flv",
    "m2ts",
    "m4v",
    "mkv",
    "mov",
    "mp4",
    "mpe",
    "mpeg",
    "mpg",
    "ogv",
    "qt",
    "rm",
    "rmvb",
    "ts",
    "webm",
    "wmv",
    "pdf",
    "pps",
    "ppt",
    "pptx",
    "doc",
    "docx",
    "xls",
    "xlsx",
    "epub",
    "djvu",
    "tif",
    "tiff",
];

impl Default for BrowserSettings {
    fn default() -> Self {
        BrowserSettings {
            enabled: true,
            extensions: DEFAULT_CAPTURE_EXTENSIONS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            excluded_sites: Vec::new(),
            included_sites: Vec::new(),
            min_size_kb: 0,
            confirm_dialog: true,
            send_cookies: false,
            bypass_key: "alt".into(),
            force_key: String::new(),
            hidden_menus: Vec::new(),
            selection_button: true,
            use_browser_proxy: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(id: u64, result: impl Serialize) -> Response {
        match serde_json::to_value(result) {
            Ok(v) => Response {
                id,
                ok: true,
                result: Some(v),
                error: None,
            },
            Err(e) => Response::err(id, format!("serialization failed: {e}")),
        }
    }
    pub fn err(id: u64, msg: impl Into<String>) -> Response {
        Response {
            id,
            ok: false,
            result: None,
            error: Some(msg.into()),
        }
    }
}

// Created and serialized immediately; boxing `Settings` would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Periodic live numbers for running downloads (about twice a second).
    Progress {
        items: Vec<ProgressItem>,
    },
    /// A download was added or its state changed.
    Changed {
        download: DownloadInfo,
    },
    Removed {
        ids: Vec<i64>,
    },
    SettingsChanged {
        settings: Settings,
    },
    ShowUi,
    /// A browser download waits for confirmation (`TakePendingAdds` to fetch it).
    PendingAdd,
    /// Queue states changed (started, stopped, counts).
    Queues {
        queues: Vec<QueueStatus>,
    },
    /// A grabber run progressed or changed state.
    Grabber {
        run: GrabberRun,
    },
    /// Update check or installer download progressed or finished.
    Update {
        status: UpdateStatus,
    },
    /// vdmcore is exiting.
    Shutdown,
}

// Created and serialized immediately; boxing the event would only add an allocation.
#[allow(clippy::large_enum_variant)]
/// Anything core sends: a response or an event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Response(Response),
    Event(Event),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DownloadInfo {
    pub id: i64,
    pub url: String,
    pub file_name: Option<String>,
    pub dest_dir: String,
    pub final_path: Option<String>,
    pub category: String,
    /// queued | downloading | paused | completed | failed
    pub status: String,
    pub error: Option<String>,
    pub total: Option<u64>,
    pub downloaded: u64,
    /// Bytes per second (moving average); 0 when not running.
    pub speed: u64,
    pub connections: u32,
    pub max_connections: u32,
    pub resumable: bool,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    /// Per-download speed limit in bytes/s.
    #[serde(default)]
    pub speed_limit: Option<u64>,
    #[serde(default)]
    pub queue_id: String,
    /// Order within the queue (lower first).
    #[serde(default)]
    pub position: i64,
    /// A streaming-media download (HLS/DASH).
    #[serde(default)]
    pub media: bool,
    /// Informational note (e.g. audio/video length mismatch).
    #[serde(default)]
    pub note: Option<String>,
    /// Web page the download came from (its Referer), if known.
    #[serde(default)]
    pub referer: Option<String>,
    /// The user's own note about the download.
    #[serde(default)]
    pub description: String,
    /// Unix seconds when the download was last started.
    #[serde(default)]
    pub last_try_at: Option<i64>,
    #[serde(default)]
    pub after: AfterDownload,
}

/// What happens when one download completes ("Options on completion").
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AfterDownload {
    /// Do not show the "download complete" window for this download.
    pub hide_dialog: bool,
    /// Actions, in order; ignored unless `hide_dialog` is set.
    pub actions: Vec<AfterAction>,
}

/// What the server says about an address (`ProbeUrl`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UrlInfo {
    pub file_name: String,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    /// Category the file would be put in (empty = none matches).
    pub category: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProgressItem {
    pub id: i64,
    pub status: String,
    /// Known once the server has answered (may differ from the URL's name).
    #[serde(default)]
    pub file_name: Option<String>,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed: u64,
    pub connections: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SegmentInfo {
    pub start: u64,
    /// `null` when the length is unknown.
    pub end: Option<u64>,
    pub pos: u64,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DownloadDetail {
    pub info: DownloadInfo,
    pub segments: Vec<SegmentInfo>,
    pub final_url: Option<String>,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub checksum: Option<String>,
    pub referer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    /// Lower-case extensions without dots.
    pub extensions: Vec<String>,
    /// Absolute folder.
    pub folder: String,
    /// Sites whose downloads go to this category whatever their type
    /// (`example.com` also matches subdomains; `*.example.com` only subdomains).
    #[serde(default)]
    pub sites: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Downloads running at the same time.
    pub max_parallel: u32,
    /// Default connections per download (1-32).
    pub default_connections: u32,
    /// Folder for files that match no category.
    pub default_dir: String,
    /// Folder for `.vdmpart` files; `None` = next to the final file.
    pub temp_dir: Option<String>,
    pub categories: Vec<Category>,
    pub notify_on_complete: bool,
    /// Open the download window when the user starts a download (UI only).
    pub show_progress_window: bool,
    /// Open the download window minimized (UI only).
    pub progress_minimized: bool,
    /// Show the "download complete" window for downloads the user started (UI only).
    pub show_complete_dialog: bool,
    /// An address that is already in the list: `ask` or `add` (again) (UI only).
    pub duplicate_action: String,
    /// User-Agent for downloads added by hand; empty = Velocity's own.
    pub user_agent: String,
    /// Double-click on a download: `open` (the file when finished, else its
    /// window), `properties` (its window) or `folder` (UI only).
    pub double_click: String,
    /// Remove finished downloads from the list after this many days (0 = keep).
    /// Only the list entry is removed, never the file.
    pub history_days: u32,
    /// Write Mark of the Web (Zone.Identifier) on downloaded files.
    pub mark_of_the_web: bool,
    pub connect_timeout_secs: u32,
    pub max_retries: u32,
    /// system | light | dark (applied by the UI).
    pub theme: String,
    /// Display language (`de`, `pt-BR`, …); empty = the Windows language.
    /// Used by the UI and for vdmcore's tray menu and notifications.
    pub language: String,
    /// Start vdmcore when the user signs in to Windows.
    pub start_with_windows: bool,
    pub browser: BrowserSettings,
    pub network: NetworkSettings,
    pub queues: Vec<QueueConfig>,
    pub quota: QuotaSettings,
    /// Offer to download links copied to the clipboard (opt-in).
    pub clipboard_monitor: bool,
    /// Keep the computer awake while downloads run.
    pub prevent_sleep: bool,
    pub media: MediaSettings,
    pub updates: UpdateSettings,
    pub scan: ScanSettings,
    pub sounds: SoundSettings,
    pub dialup: DialupSettings,
}

/// A sound file played for an event.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundEvent {
    pub enabled: bool,
    /// Full path of a WAV file.
    pub file: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSettings {
    pub complete: SoundEvent,
    pub failed: SoundEvent,
    pub queue_started: SoundEvent,
    pub queue_finished: SoundEvent,
}

/// Connect a Windows dial-up / VPN connection before downloading (off by
/// default). The password lives in Credential Manager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DialupSettings {
    pub enabled: bool,
    /// Name of the Windows connection.
    pub entry: String,
    pub username: String,
    /// Tries before giving up; 0 = keep trying.
    pub attempts: u32,
    /// Seconds between tries.
    pub interval_secs: u32,
}

impl Default for DialupSettings {
    fn default() -> Self {
        DialupSettings {
            enabled: false,
            entry: String::new(),
            username: String::new(),
            attempts: 3,
            interval_secs: 30,
        }
    }
}

/// Virus scan of finished downloads (off by default).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanSettings {
    pub enabled: bool,
    /// Full path of the scanner; empty = Microsoft Defender (`MpCmdRun.exe`).
    pub program: String,
    /// Arguments; `{file}` is replaced by the file's path (appended if absent).
    pub args: Vec<String>,
}

/// Update checks. Nothing is contacted unless the user clicks "Check now" or
/// turns on the weekly check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check once a week in the background.
    pub auto_check: bool,
    /// Address of the signed update information (HTTPS); empty = the project's releases on GitHub.
    pub url: String,
    pub channel: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings {
            auto_check: false,
            url: String::new(),
            channel: "stable".into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateStatus {
    pub current_version: String,
    /// This build trusts at least one update key (otherwise checks are impossible).
    pub key_configured: bool,
    /// idle | checking | available | up_to_date | downloading | ready | installing | failed
    pub state: String,
    /// Unix seconds of the last completed check (0 = never).
    pub checked_at: i64,
    pub latest: Option<UpdateOffer>,
    pub error: Option<String>,
    /// Bytes of the installer downloaded so far.
    pub downloaded: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateOffer {
    pub version: String,
    pub published_at: i64,
    pub notes: String,
    pub notes_url: Option<String>,
    pub size: u64,
}

pub const MAIN_QUEUE: &str = "main";
pub const SYNC_QUEUE: &str = "sync";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueConfig {
    pub id: String,
    pub name: String,
    /// Downloads at the same time in this queue; 0 = only the global limit applies.
    pub max_parallel: u32,
    pub schedule: Schedule,
    /// What to do when the queue has finished all its downloads.
    pub after: AfterAction,
    /// Further actions, run after `after`.
    pub after_more: Vec<AfterAction>,
    /// Start this queue whenever vdmcore starts.
    pub start_at_launch: bool,
    /// Re-check finished files every N minutes and download changed ones again; 0 = off.
    pub sync_minutes: u32,
    /// Retries after a connection error; `None` = the number in the options.
    pub max_retries: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub enabled: bool,
    /// Local time `HH:MM` to start the queue; empty = no start time.
    pub start_time: String,
    /// Local time `HH:MM` to stop the queue; empty = run until done.
    pub stop_time: String,
    /// Days of the week (0 = Sunday … 6 = Saturday); empty = every day.
    pub days: Vec<u8>,
    /// `YYYY-MM-DD` for a one-time schedule; empty = repeat.
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AfterAction {
    /// none | notify | sound | run | exit | hangup | sleep | hibernate | shutdown
    pub kind: String,
    /// Program for `run` (full path) and its arguments.
    pub program: String,
    pub args: Vec<String>,
}

impl Default for AfterAction {
    fn default() -> Self {
        AfterAction {
            kind: "none".into(),
            program: String::new(),
            args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuotaSettings {
    pub enabled: bool,
    /// At most this many MB …
    pub megabytes: u64,
    /// … per this many hours (sliding window).
    pub hours: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct QueueStatus {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub downloading: u32,
    pub waiting: u32,
    /// Downloads are held back because the download quota is used up.
    pub quota_reached: bool,
}

pub fn default_queues() -> Vec<QueueConfig> {
    vec![
        QueueConfig {
            id: MAIN_QUEUE.into(),
            name: "Main".into(),
            ..Default::default()
        },
        QueueConfig {
            id: SYNC_QUEUE.into(),
            name: "Synchronization".into(),
            sync_minutes: 60,
            ..Default::default()
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    /// Total download speed limit in KB/s; 0 = unlimited.
    pub global_speed_limit_kbps: u64,
    /// Connections per server across all downloads; 0 = unlimited.
    pub max_connections_per_host: u32,
    /// none | system | manual
    pub proxy_mode: String,
    /// e.g. `http://proxy:8080`, `socks5h://proxy:1080` (manual mode).
    pub proxy_url: String,
    /// User name for the proxy; the password lives in Credential Manager.
    pub proxy_username: String,
    /// Hosts that bypass the manual proxy (`*.corp.example`, `<local>`).
    pub proxy_bypass: Vec<String>,
    /// Saved logins; passwords live in Credential Manager.
    pub site_logins: Vec<SiteLogin>,
    /// Servers with their own connection limit instead of `max_connections_per_host`.
    pub host_limits: Vec<HostLimit>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostLimit {
    /// `example.com` (also subdomains) or `*.example.com`.
    pub host: String,
    /// At most this many connections (1-32).
    pub connections: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SiteLogin {
    /// `example.com` (also subdomains) or `*.example.com`.
    pub host: String,
    pub username: String,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        NetworkSettings {
            global_speed_limit_kbps: 0,
            max_connections_per_host: 16,
            proxy_mode: "system".into(),
            proxy_url: String::new(),
            proxy_username: String::new(),
            proxy_bypass: vec!["<local>".into()],
            site_logins: Vec::new(),
            host_limits: Vec::new(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_parallel: 4,
            default_connections: 8,
            default_dir: String::new(),
            temp_dir: None,
            categories: Vec::new(),
            notify_on_complete: true,
            show_progress_window: true,
            progress_minimized: false,
            show_complete_dialog: true,
            duplicate_action: "ask".into(),
            user_agent: String::new(),
            double_click: "open".into(),
            history_days: 0,
            mark_of_the_web: true,
            connect_timeout_secs: 30,
            max_retries: 20,
            theme: "system".into(),
            language: String::new(),
            start_with_windows: false,
            browser: BrowserSettings::default(),
            network: NetworkSettings::default(),
            queues: default_queues(),
            quota: QuotaSettings {
                enabled: false,
                megabytes: 1024,
                hours: 1,
            },
            clipboard_monitor: false,
            prevent_sleep: true,
            media: MediaSettings::default(),
            updates: UpdateSettings::default(),
            scan: ScanSettings::default(),
            sounds: SoundSettings::default(),
            dialup: DialupSettings::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_wire_format() {
        let r = Request {
            id: 7,
            body: RequestBody::Pause { ids: vec![1, 2] },
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(j, r#"{"id":7,"type":"pause","ids":[1,2]}"#);
        assert_eq!(serde_json::from_str::<Request>(&j).unwrap(), r);
        let r: Request = serde_json::from_str(r#"{"id":1,"type":"pause_all"}"#).unwrap();
        assert_eq!(r.body, RequestBody::PauseAll);
        let r: Request =
            serde_json::from_str(r#"{"id":2,"type":"add","url":"http://x/y","start":true}"#)
                .unwrap();
        match r.body {
            RequestBody::Add(a) => {
                assert_eq!(a.url, "http://x/y");
                assert!(a.start);
                assert_eq!(a.connections, None);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unknown_request_type_is_rejected() {
        assert!(serde_json::from_str::<Request>(r#"{"id":1,"type":"format_disk"}"#).is_err());
    }

    #[test]
    fn server_message_wire_format() {
        let m = ServerMessage::Response(Response::ok(3, vec![1, 2]));
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"type":"response","id":3,"ok":true,"result":[1,2]}"#
        );
        let m = ServerMessage::Event(Event::Removed { ids: vec![4] });
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"type":"event","event":"removed","ids":[4]}"#
        );
    }

    #[test]
    fn settings_fill_missing_fields_with_defaults() {
        let s: Settings = serde_json::from_str(r#"{"max_parallel":2}"#).unwrap();
        assert_eq!(s.max_parallel, 2);
        assert_eq!(s.default_connections, 8);
        assert!(s.mark_of_the_web);
    }
}
