//! Persistent download state shared by the engine and the store.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::DownloadError;

/// Sentinel `end` for a segment whose length is unknown (chunked responses).
pub const UNKNOWN_END: u64 = u64::MAX;

/// A byte range `[start, end)` of the file; bytes `[start, pos)` are on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub pos: u64,
}

impl Segment {
    pub fn remaining(&self) -> u64 {
        self.end.saturating_sub(self.pos)
    }
    pub fn is_done(&self) -> bool {
        self.pos >= self.end
    }
}

/// What to send to the server. Passwords are not stored here; they come from the
/// Windows Credential Manager at run time (M4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub url: String,
    /// Extra request headers (name, value). `Range`/`If-Range` are always set by the engine.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub cookie: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    /// Proxy for this download only (`scheme://host:port`), instead of the
    /// one in the settings: the browser's proxy extension uses it.
    #[serde(default)]
    pub proxy: Option<String>,
    /// Never persisted.
    #[serde(skip)]
    pub password: Option<String>,
}

/// Server validators used to detect a changed remote file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

impl Validators {
    /// Value for `If-Range`: a strong ETag, else Last-Modified.
    pub fn if_range(&self) -> Option<&str> {
        match &self.etag {
            Some(e) if !e.starts_with("W/") => Some(e),
            _ => self.last_modified.as_deref(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.etag.is_none() && self.last_modified.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChecksumAlgo {
    Md5,
    Sha1,
    Sha256,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checksum {
    pub algo: ChecksumAlgo,
    /// Lower-case hex.
    pub hex: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Queued,
    Downloading,
    Paused,
    Completed,
    Failed,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Downloading => "downloading",
            Status::Paused => "paused",
            Status::Completed => "completed",
            Status::Failed => "failed",
        }
    }
    pub fn parse(s: &str) -> Option<Status> {
        Some(match s {
            "queued" => Status::Queued,
            "downloading" => Status::Downloading,
            "paused" => Status::Paused,
            "completed" => Status::Completed,
            "failed" => Status::Failed,
            _ => return None,
        })
    }
}

/// Everything needed to resume a download after a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadState {
    /// Assigned by the store; 0 before insertion.
    pub id: i64,
    pub request: Request,
    /// URL after redirects, used by additional connections.
    pub final_url: Option<String>,
    /// Trusted, user-chosen destination folder.
    pub dest_dir: PathBuf,
    /// Folder for the `.vdmpart` file; `None` = `dest_dir` (instant rename on completion).
    pub temp_dir: Option<PathBuf>,
    /// Sanitized file name. Set by the user, or derived from the response.
    pub file_name: Option<String>,
    /// True if the user chose `file_name` (the server's suggestion is then ignored).
    pub user_file_name: bool,
    pub temp_path: Option<PathBuf>,
    pub final_path: Option<PathBuf>,
    pub total_size: Option<u64>,
    /// Server honoured a range request.
    pub resumable: bool,
    pub validators: Validators,
    pub content_type: Option<String>,
    pub segments: Vec<Segment>,
    pub status: Status,
    pub error: Option<DownloadError>,
    pub max_connections: u32,
    pub checksum: Option<Checksum>,
    /// Unix seconds.
    pub created_at: i64,
    pub completed_at: Option<i64>,
    /// Category name assigned by vdmcore (empty = none).
    #[serde(default)]
    pub category: String,
    /// The user chose `dest_dir` explicitly (vdmcore will not move the file).
    #[serde(default)]
    pub dest_explicit: bool,
    /// Per-download speed limit in bytes/second (`None` = unlimited).
    #[serde(default)]
    pub speed_limit: Option<u64>,
    /// Queue this download belongs to.
    #[serde(default = "default_queue")]
    pub queue_id: String,
    /// Order within the queue (lower first).
    #[serde(default)]
    pub position: i64,
    /// When set, the finished file replaces this existing file (synchronization)
    /// instead of getting a numbered name.
    #[serde(default)]
    pub replace_path: Option<PathBuf>,
    /// Streaming media (HLS/DASH) to download instead of a single file.
    #[serde(default)]
    pub media: Option<crate::media::MediaState>,
    /// Informational note shown with a completed download (e.g. sync warning).
    #[serde(default)]
    pub note: Option<String>,
    /// The user's own note about the download.
    #[serde(default)]
    pub description: String,
    /// Unix seconds when the download was last started.
    #[serde(default)]
    pub last_try_at: Option<i64>,
    /// What vdmcore does when this download completes.
    #[serde(default)]
    pub after: vdm_proto::AfterDownload,
}

fn default_queue() -> String {
    "main".into()
}

impl DownloadState {
    pub fn new(url: impl Into<String>, dest_dir: impl Into<PathBuf>) -> Self {
        DownloadState {
            id: 0,
            request: Request {
                url: url.into(),
                ..Default::default()
            },
            final_url: None,
            dest_dir: dest_dir.into(),
            temp_dir: None,
            file_name: None,
            user_file_name: false,
            temp_path: None,
            final_path: None,
            total_size: None,
            resumable: false,
            validators: Validators::default(),
            content_type: None,
            segments: Vec::new(),
            status: Status::Queued,
            error: None,
            max_connections: 8,
            checksum: None,
            created_at: now_unix(),
            completed_at: None,
            category: String::new(),
            dest_explicit: false,
            speed_limit: None,
            queue_id: default_queue(),
            position: 0,
            replace_path: None,
            media: None,
            note: None,
            description: String::new(),
            last_try_at: None,
            after: Default::default(),
        }
    }

    /// Bytes safely on disk according to the segment table.
    pub fn downloaded(&self) -> u64 {
        if let Some(m) = &self.media {
            return match (self.status, self.total_size) {
                (Status::Completed, Some(t)) => t,
                _ => m.bytes(),
            };
        }
        self.segments.iter().map(|s| s.pos - s.start).sum()
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
