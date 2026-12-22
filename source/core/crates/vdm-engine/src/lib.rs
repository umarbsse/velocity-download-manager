//! Velocity Download Manager download engine.
//!
//! Module map (see `docs/ARCHITECTURE.md`):
//! - [`download`]: coordinator + per-connection workers (libcurl), resume, completion
//! - [`segment`]: dynamic segmentation table (work stealing)
//! - [`headers`]: response-head parsing, Content-Disposition, filename choice
//! - [`fsutil`]: sparse files, free space, never-overwrite moves
//! - [`checksum`]: MD5 / SHA-1 / SHA-256 verification
//! - [`persist`]: storage trait implemented by `vdm-store`
//! - [`sanitize`]: filename sanitizing and path-traversal protection. Every path
//!   derived from remote input must go through this module.

pub mod checksum;
pub mod download;
pub mod error;
pub mod fsutil;
pub mod headers;
pub mod limits;
pub mod media;
pub mod persist;
pub mod proxy;
pub mod sanitize;
pub mod segment;
pub mod types;

pub use download::{DownloadHandle, Engine, EngineConfig, Fetched, IpMode, Progress};
pub use error::DownloadError;
pub use limits::{network_changed, Limits};
pub use persist::{MemPersist, Persist};
pub use proxy::ProxyConfig;
pub use types::*;
