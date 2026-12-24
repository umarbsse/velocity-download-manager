//! Site grabber: projects, crawl state and discovered files.

use serde::{Deserialize, Serialize};

use crate::messages::{AfterAction, Schedule};

/// Templates the UI offers; each one only presets the filter fields below.
pub const GRABBER_TEMPLATES: [&str; 6] =
    ["images", "audio", "video", "documents", "site", "custom"];

/// A saved grabber project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrabberProject {
    /// 0 = not saved yet.
    pub id: i64,
    pub name: String,
    /// First page to explore (http/https).
    pub start_url: String,
    /// `images`, `audio`, `video`, `documents`, `site` or `custom` (informational).
    pub template: String,
    /// File extensions to collect (lower-case, no dot; `*`/`?` wildcards). Empty = any file.
    pub file_types: Vec<String>,
    /// Address patterns a file must match (any of them); `*`/`?` wildcards,
    /// or a regular expression prefixed with `re:`. Empty = all.
    pub include: Vec<String>,
    /// Address patterns that exclude a file or page.
    pub exclude: Vec<String>,
    /// Size limits in bytes (checked with a request per file before listing it).
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    /// Link depth from the start page (0 = the start page only).
    pub max_depth: u32,
    pub max_pages: u32,
    pub max_files: u32,
    /// Pause between requests (ms). robots.txt `Crawl-delay` is honoured if larger.
    pub delay_ms: u32,
    /// Obey robots.txt (on by default).
    pub respect_robots: bool,
    /// Which pages are explored: `site` (same site incl. subdomains),
    /// `host` (same host name only) or `list` (`domains`).
    pub scope: String,
    pub domains: Vec<String>,
    /// Collect files linked from explored pages even when they are on other
    /// sites (CDNs); pages on other sites are never explored.
    pub files_from_other_sites: bool,
    /// Also save the explored HTML pages (whole-site copy).
    pub save_pages: bool,
    /// Point links in saved pages at the local copies (offline browsing).
    pub rewrite_links: bool,
    /// Keep the site's folder structure (`<host>/<path>`) under `dest_dir`.
    pub preserve_structure: bool,
    /// Destination folder; empty = `<Downloads>\Grabber\<name>`.
    pub dest_dir: String,
    /// On later runs, download only files that are new or changed on the server.
    pub only_new: bool,
    /// Run again every N hours and download what is new (0 = never).
    pub rerun_hours: u32,
    pub queue_id: String,
    /// When to run by itself (and download everything new), and when to stop.
    pub schedule: Schedule,
    /// Run when the project's downloads are finished.
    pub after: Vec<AfterAction>,
}

impl Default for GrabberProject {
    fn default() -> Self {
        GrabberProject {
            id: 0,
            name: String::new(),
            start_url: String::new(),
            template: "images".into(),
            file_types: Vec::new(),
            include: Vec::new(),
            exclude: Vec::new(),
            min_size: None,
            max_size: None,
            max_depth: 2,
            max_pages: 200,
            max_files: 1000,
            delay_ms: 500,
            respect_robots: true,
            scope: "site".into(),
            domains: Vec::new(),
            files_from_other_sites: true,
            save_pages: false,
            rewrite_links: false,
            preserve_structure: true,
            dest_dir: String::new(),
            only_new: true,
            rerun_hours: 0,
            queue_id: "main".into(),
            schedule: Schedule::default(),
            after: Vec::new(),
        }
    }
}

/// A file (or page) found by a crawl.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrabbedFile {
    pub url: String,
    /// Page the link was found on.
    pub referer: String,
    /// `page` (a saved HTML page) or `file`.
    pub kind: String,
    pub content_type: Option<String>,
    pub size: Option<u64>,
    /// Where it is saved, relative to the project folder.
    pub local_path: String,
    /// `found`, `unchanged` (already downloaded, same on the server), `queued`
    /// (download added), `changed` (re-downloading in place).
    pub status: String,
    pub download_id: Option<i64>,
}

/// A project's latest crawl.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrabberRun {
    pub project_id: i64,
    /// `idle`, `crawling`, `ready` (results to review), `downloading`
    /// (downloads added), `stopped` or `failed`.
    pub state: String,
    pub pages: u32,
    pub files: u32,
    pub errors: u32,
    /// Pages found but not explored yet, the link depth being explored and the
    /// bytes read while exploring (statistics window).
    pub pages_waiting: u32,
    pub depth: u32,
    pub bytes: u64,
    /// Page being explored.
    pub current: Option<String>,
    /// Why it stopped early, or the failure.
    pub message: Option<String>,
    /// Unix seconds.
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrabberProjectInfo {
    pub project: GrabberProject,
    pub run: GrabberRun,
    /// The user signed in on the site's page for this project (until vdmcore stops).
    pub signed_in: bool,
}

/// One browser cookie of a sign-in.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteCookie {
    pub name: String,
    pub value: String,
    /// Host name; with a leading dot also its subdomains.
    pub domain: String,
    pub path: String,
    pub secure: bool,
    /// Unix seconds; `None` = until the session ends.
    pub expires: Option<i64>,
}

/// The value never appears in logs.
impl std::fmt::Debug for SiteCookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SiteCookie({} for {})", self.name, self.domain)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrabberResults {
    pub run: GrabberRun,
    pub files: Vec<GrabbedFile>,
}
