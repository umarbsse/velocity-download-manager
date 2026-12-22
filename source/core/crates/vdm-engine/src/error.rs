use serde::{Deserialize, Serialize};

/// Why a download stopped without completing. Serializable so it can be stored
/// and shown after a restart.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum DownloadError {
    #[error("server returned HTTP {0}")]
    HttpStatus(u32),
    #[error("the file on the server changed since the download started")]
    RemoteChanged,
    #[error("the server no longer accepts resuming this file")]
    RangeNotHonored,
    #[error("network error: {0}")]
    Network(String),
    #[error("TLS certificate verification failed: {0}")]
    Certificate(String),
    #[error("not enough disk space: {needed} bytes needed, {available} available")]
    InsufficientSpace { needed: u64, available: u64 },
    #[error("the disk is full")]
    DiskFull,
    #[error("file system error: {0}")]
    Io(String),
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("could not save download progress: {0}")]
    Persist(String),
    #[error("invalid download: {0}")]
    Invalid(String),
    #[error("invalid server response: {0}")]
    Protocol(String),
    #[error("gave up after repeated errors; last error: {0}")]
    RetriesExhausted(String),
    #[error("the file does not exist on the server")]
    RemoteNotFound,
    #[error("the server refused the user name or password")]
    AuthFailed,
    #[error("this stream is protected by DRM and cannot be downloaded")]
    DrmProtected,
    #[error("live streams are not supported (the stream has no end)")]
    LiveStream,
    #[error("FFmpeg is needed to merge or convert this media but was not found")]
    FfmpegMissing,
    #[error("merging the media failed: {0}")]
    MergeFailed(String),
    #[error("the video page could not be read: {0}")]
    SiteFailed(String),
}

impl DownloadError {
    /// Errors worth retrying after a delay on the same connection.
    pub fn is_transient(&self) -> bool {
        match self {
            DownloadError::Network(_) => true,
            DownloadError::HttpStatus(c) => matches!(c, 408 | 425 | 429 | 500 | 502 | 503 | 504),
            _ => false,
        }
    }

    /// Server signals it does not want another connection from us.
    pub fn is_connection_limit(&self) -> bool {
        matches!(self, DownloadError::HttpStatus(429 | 503))
    }

    pub(crate) fn from_io(e: &std::io::Error) -> Self {
        // ERROR_DISK_FULL (112), ERROR_HANDLE_DISK_FULL (39).
        if e.kind() == std::io::ErrorKind::StorageFull || matches!(e.raw_os_error(), Some(112 | 39))
        {
            DownloadError::DiskFull
        } else {
            DownloadError::Io(e.to_string())
        }
    }

    pub(crate) fn from_curl(e: &curl::Error) -> Self {
        if e.is_peer_failed_verification() || e.is_ssl_cacert() || e.is_ssl_cacert_badfile() {
            DownloadError::Certificate(e.description().to_owned())
        } else if e.code() == 78 {
            // CURLE_REMOTE_FILE_NOT_FOUND (FTP 550, file:// missing)
            DownloadError::RemoteNotFound
        } else if e.is_login_denied() || e.code() == 9 {
            // CURLE_LOGIN_DENIED / CURLE_REMOTE_ACCESS_DENIED
            DownloadError::AuthFailed
        } else if e.is_range_error() || e.code() == 36 {
            // Server refused REST/Range (CURLE_RANGE_ERROR / CURLE_BAD_DOWNLOAD_RESUME)
            DownloadError::RangeNotHonored
        } else if e.is_url_malformed() || e.is_unsupported_protocol() {
            DownloadError::Invalid(e.description().to_owned())
        } else {
            DownloadError::Network(match e.extra_description() {
                Some(x) => format!("{} ({x})", e.description()),
                None => e.description().to_owned(),
            })
        }
    }
}
