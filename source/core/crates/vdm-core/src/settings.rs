//! Settings persistence and automatic categorization.

use std::path::Path;

use vdm_proto::{Category, Settings};
use vdm_store::Store;

const KEY: &str = "settings";

/// Default categories, each in a sub-folder of `base`.
pub fn default_categories(base: &Path) -> Vec<Category> {
    let cat = |name: &str, exts: &[&str]| Category {
        name: name.into(),
        extensions: exts.iter().map(|e| e.to_string()).collect(),
        folder: base.join(name).to_string_lossy().into_owned(),
        sites: Vec::new(),
    };
    vec![
        cat(
            "Compressed",
            &[
                "zip", "rar", "7z", "gz", "tgz", "bz2", "xz", "zst", "tar", "arj", "lzh", "cab",
                "iso", "img",
            ],
        ),
        cat(
            "Documents",
            &[
                "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pps", "odt", "ods", "odp",
                "txt", "rtf", "epub", "csv",
            ],
        ),
        cat(
            "Music",
            &[
                "mp3", "m4a", "aac", "flac", "wav", "ogg", "opus", "wma", "aif", "aiff", "ape",
                "mpa", "ra",
            ],
        ),
        cat(
            "Programs",
            &[
                "exe",
                "msi",
                "msix",
                "msixbundle",
                "appx",
                "appxbundle",
                "msu",
                "apk",
                "dmg",
                "deb",
                "rpm",
                "pkg",
                "bin",
            ],
        ),
        cat(
            "Video",
            &[
                "mp4", "mkv", "webm", "avi", "mov", "wmv", "flv", "m4v", "mpg", "mpeg", "3gp",
                "ts", "m2ts", "ogv", "rm", "rmvb", "asf",
            ],
        ),
        cat(
            "Images",
            &[
                "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "svg", "heic", "avif",
                "ico",
            ],
        ),
    ]
}

pub fn defaults() -> Settings {
    let dl = crate::winutil::downloads_folder();
    Settings {
        default_dir: dl.to_string_lossy().into_owned(),
        categories: default_categories(&dl),
        ..Settings::default()
    }
}

/// Clamp values into safe ranges and fill required fields.
pub fn normalize(mut s: Settings) -> Settings {
    s.max_parallel = s.max_parallel.clamp(1, 32);
    s.default_connections = s.default_connections.clamp(1, 32);
    s.connect_timeout_secs = s.connect_timeout_secs.clamp(5, 300);
    s.max_retries = s.max_retries.min(1000);
    if !matches!(s.theme.as_str(), "system" | "light" | "dark") {
        s.theme = "system".into();
    }
    // Languages the user added (files in the data folder) have other codes;
    // vdmcore's own few texts are then English.
    if !crate::i18n::valid_code(&s.language) {
        s.language = String::new();
    }
    s.media.container = s.media.container.trim().to_ascii_lowercase();
    if !vdm_proto::MEDIA_CONTAINERS.contains(&s.media.container.as_str())
        || matches!(s.media.container.as_str(), "m4a" | "mp3")
    {
        s.media.container = "mp4".into();
    }
    let mut types = std::mem::take(&mut s.media.panel_types);
    types.iter_mut().for_each(|t| t.make_ascii_lowercase());
    types.retain(|t| matches!(t.as_str(), "mp4" | "mkv" | "webm" | "ts"));
    let mut seen = std::collections::HashSet::new();
    types.retain(|t| seen.insert(t.clone()));
    s.media.panel_types = types;
    s.media.panel_hidden = std::mem::take(&mut s.media.panel_hidden)
        .iter()
        .map(|t| t.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|t| !t.is_empty() && t.len() <= 16)
        .take(100)
        .collect();
    s.media.ffmpeg_path = s.media.ffmpeg_path.trim().to_owned();
    if s.default_dir.trim().is_empty() || !Path::new(&s.default_dir).is_absolute() {
        s.default_dir = crate::winutil::downloads_folder()
            .to_string_lossy()
            .into_owned();
    }
    if s.temp_dir
        .as_deref()
        .is_some_and(|t| t.trim().is_empty() || !Path::new(t).is_absolute())
    {
        s.temp_dir = None;
    }
    for c in &mut s.categories {
        c.name = c.name.trim().to_owned();
        c.extensions = c
            .extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        c.sites = c
            .sites
            .iter()
            .map(|h| {
                let h = h.trim().to_ascii_lowercase();
                let h = h.split_once("://").map(|(_, r)| r.to_owned()).unwrap_or(h);
                h.split(['/', ':']).next().unwrap_or("").to_owned()
            })
            .filter(|h| !h.is_empty() && h.len() <= 253)
            .collect();
    }
    s.categories
        .retain(|c| !c.name.is_empty() && Path::new(&c.folder).is_absolute());
    let clean = |v: &mut Vec<String>, lower: bool| {
        *v = v
            .iter()
            .map(|e| {
                let t = e.trim().trim_start_matches('.');
                if lower {
                    t.to_ascii_lowercase()
                } else {
                    t.to_owned()
                }
            })
            .filter(|e| !e.is_empty())
            .collect();
        v.dedup();
    };
    clean(&mut s.browser.extensions, true);
    clean(&mut s.browser.excluded_sites, true);
    clean(&mut s.browser.included_sites, true);
    let n = &mut s.network;
    n.global_speed_limit_kbps = n.global_speed_limit_kbps.min(10_000_000);
    n.max_connections_per_host = n.max_connections_per_host.min(64);
    if !matches!(n.proxy_mode.as_str(), "none" | "system" | "manual") {
        n.proxy_mode = "system".into();
    }
    n.proxy_url = n.proxy_url.trim().to_owned();
    n.proxy_username = n.proxy_username.trim().to_owned();
    clean(&mut n.proxy_bypass, true);
    for l in &mut n.site_logins {
        l.host = l.host.trim().to_ascii_lowercase();
        l.username = l.username.trim().to_owned();
    }
    n.site_logins.retain(|l| !l.host.is_empty());
    for l in &mut n.host_limits {
        let h = l.host.trim().to_ascii_lowercase();
        let h = h.split_once("://").map(|(_, r)| r.to_owned()).unwrap_or(h);
        l.host = h.split(['/', ':']).next().unwrap_or("").to_owned();
        l.connections = l.connections.clamp(1, 32);
    }
    n.host_limits.retain(|l| !l.host.is_empty());
    for k in [&mut s.browser.bypass_key, &mut s.browser.force_key] {
        if !matches!(k.as_str(), "" | "alt" | "ctrl" | "shift") {
            k.clear();
        }
    }
    if s.browser.force_key == s.browser.bypass_key {
        s.browser.force_key.clear();
    }
    s.browser
        .hidden_menus
        .retain(|m| matches!(m.as_str(), "link" | "media" | "selection" | "all"));
    if s.duplicate_action != "add" {
        s.duplicate_action = "ask".into();
    }
    // One header line only.
    s.user_agent = s
        .user_agent
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect::<String>()
        .trim()
        .to_owned();
    s.dialup.entry = s.dialup.entry.trim().to_owned();
    s.dialup.username = s.dialup.username.trim().to_owned();
    s.dialup.attempts = s.dialup.attempts.min(1000);
    s.dialup.interval_secs = s.dialup.interval_secs.clamp(1, 3600);
    normalize_queues(&mut s);
    s.quota.hours = s.quota.hours.clamp(1, 24 * 31);
    s.quota.megabytes = s.quota.megabytes.max(1);
    s.updates.url = s.updates.url.trim().to_owned();
    s.scan.program = s.scan.program.trim().to_owned();
    if s.updates.channel != "stable" {
        s.updates.channel = "stable".into();
    }
    s
}

/// Values in range; an invalid schedule is switched off rather than guessed.
pub fn normalize_schedule(sc: &mut vdm_proto::Schedule) {
    sc.start_time = sc.start_time.trim().to_owned();
    sc.stop_time = sc.stop_time.trim().to_owned();
    sc.days.retain(|d| *d < 7);
    sc.days.sort_unstable();
    sc.days.dedup();
    let date_ok = sc.date.is_empty()
        || (sc.date.len() == 10 && sc.date.as_bytes()[4] == b'-' && sc.date.as_bytes()[7] == b'-');
    if !crate::schedule::valid_hhmm(&sc.start_time)
        || !crate::schedule::valid_hhmm(&sc.stop_time)
        || !date_ok
    {
        sc.enabled = false;
    }
}

/// Queues: Main always exists (first), ids are unique, values in range,
/// invalid schedules are switched off rather than guessed.
fn normalize_queues(s: &mut Settings) {
    use vdm_proto::{QueueConfig, MAIN_QUEUE};
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<QueueConfig> = Vec::new();
    for mut q in std::mem::take(&mut s.queues) {
        q.name = q.name.trim().to_owned();
        if q.id.trim().is_empty() {
            let base: String = q
                .name
                .to_ascii_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            q.id = if base.is_empty() {
                "queue".into()
            } else {
                base
            };
        }
        let mut id = q.id.trim().to_owned();
        let mut n = 2;
        while seen.contains(&id) {
            id = format!("{}-{n}", q.id.trim());
            n += 1;
        }
        q.id = id;
        seen.insert(q.id.clone());
        if q.name.is_empty() {
            q.name = q.id.clone();
        }
        q.max_parallel = q.max_parallel.min(32);
        q.sync_minutes = q.sync_minutes.min(7 * 24 * 60);
        q.max_retries = q.max_retries.map(|n| n.min(1000));
        normalize_schedule(&mut q.schedule);
        if !crate::actions::KINDS.contains(&q.after.kind.as_str()) {
            q.after.kind = "none".into();
        }
        q.after_more
            .retain(|a| a.kind != "none" && crate::actions::KINDS.contains(&a.kind.as_str()));
        q.after_more.truncate(8);
        out.push(q);
    }
    if !out.iter().any(|q| q.id == MAIN_QUEUE) {
        out.insert(
            0,
            QueueConfig {
                id: MAIN_QUEUE.into(),
                name: "Main".into(),
                ..Default::default()
            },
        );
    }
    s.queues = out;
}

pub fn load(store: &Store) -> Settings {
    match store.get_setting(KEY) {
        Ok(Some(json)) => match serde_json::from_str::<Settings>(&json) {
            Ok(s) => normalize(s),
            Err(e) => {
                crate::log!("settings unreadable ({e}); using defaults");
                defaults()
            }
        },
        _ => defaults(),
    }
}

pub fn save(store: &Store, s: &Settings) -> Result<(), String> {
    let json = serde_json::to_string(s).map_err(|e| e.to_string())?;
    store.set_setting(KEY, &json).map_err(|e| e.to_string())
}

/// Category whose extension list contains the file's extension.
fn site_matches(host: &str, pattern: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(suffix) => host.ends_with(&format!(".{suffix}")),
        None => host == pattern || host.ends_with(&format!(".{pattern}")),
    }
}

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()?
        .host_str()
        .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
}

/// Category for a download: a category listing its site (the address or the
/// page it came from) first, then the file type.
pub fn categorize_download<'a>(
    url: &str,
    referer: Option<&str>,
    file_name: &str,
    cats: &'a [Category],
) -> Option<&'a Category> {
    let hosts: Vec<String> = [Some(url), referer]
        .into_iter()
        .flatten()
        .filter_map(host_of)
        .collect();
    cats.iter()
        .find(|c| {
            c.sites
                .iter()
                .any(|p| hosts.iter().any(|h| site_matches(h, p)))
        })
        .or_else(|| categorize(file_name, cats))
}

pub fn categorize<'a>(file_name: &str, cats: &'a [Category]) -> Option<&'a Category> {
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())?;
    cats.iter().find(|c| c.extensions.contains(&ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categorization() {
        let cats = default_categories(Path::new(r"C:\D"));
        assert_eq!(categorize("a.ZIP", &cats).unwrap().name, "Compressed");
        assert_eq!(categorize("movie.mkv", &cats).unwrap().name, "Video");
        assert_eq!(
            categorize("setup.exe", &cats).unwrap().folder,
            r"C:\D\Programs"
        );
        assert!(categorize("README", &cats).is_none());
        assert!(categorize("x.unknownext", &cats).is_none());

        let mut cats = cats;
        cats[0].sites = vec!["mirror.example.test".into()];
        cats[1].sites = vec!["*.cdn.test".into()];
        let by = |url: &str, referer: Option<&str>, name: &str| {
            categorize_download(url, referer, name, &cats).map(|c| c.name.clone())
        };
        let (c0, c1) = (cats[0].name.clone(), cats[1].name.clone());
        assert_eq!(
            by("https://dl.mirror.example.test/x.mkv", None, "x.mkv"),
            Some(c0.clone())
        );
        assert_eq!(
            by(
                "https://files.test/x.mkv",
                Some("https://mirror.example.test/p"),
                "x.mkv"
            ),
            Some(c0)
        );
        assert_eq!(by("https://a.cdn.test/readme", None, "readme"), Some(c1));
        assert_eq!(
            by("https://cdn.test/a.zip", None, "a.zip").as_deref(),
            Some("Compressed")
        );
        assert_eq!(
            by("https://other.test/a.mkv", None, "a.mkv").as_deref(),
            Some("Video")
        );
    }

    #[test]
    fn normalize_clamps_and_cleans() {
        let s = normalize(Settings {
            max_parallel: 0,
            default_connections: 99,
            theme: "neon".into(),
            default_dir: "relative".into(),
            temp_dir: Some("".into()),
            categories: vec![
                Category {
                    name: " X ".into(),
                    extensions: vec![".ZIP".into(), "".into()],
                    folder: r"C:\X".into(),
                    sites: vec![" HTTPS://Videos.Example.TEST/path ".into(), "".into()],
                },
                Category {
                    name: "Bad".into(),
                    extensions: vec![],
                    folder: "rel".into(),
                    sites: vec![],
                },
            ],
            ..Settings::default()
        });
        assert_eq!(s.max_parallel, 1);
        assert_eq!(s.default_connections, 32);
        assert_eq!(s.theme, "system");
        assert!(Path::new(&s.default_dir).is_absolute());
        assert_eq!(s.temp_dir, None);
        assert_eq!(s.categories.len(), 1);
        assert_eq!(s.categories[0].name, "X");
        assert_eq!(s.categories[0].extensions, vec!["zip"]);
        assert_eq!(s.categories[0].sites, vec!["videos.example.test"]);
    }

    #[test]
    fn queues_are_normalized() {
        use vdm_proto::{QueueConfig, Schedule};
        let s = normalize(Settings {
            queues: vec![
                QueueConfig {
                    id: "".into(),
                    name: " Night ".into(),
                    max_parallel: 99,
                    ..Default::default()
                },
                QueueConfig {
                    id: "night".into(),
                    name: "".into(),
                    ..Default::default()
                },
                QueueConfig {
                    id: "bad".into(),
                    name: "Bad".into(),
                    schedule: Schedule {
                        enabled: true,
                        start_time: "25:00".into(),
                        ..Default::default()
                    },
                    after: vdm_proto::AfterAction {
                        kind: "format".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ],
            ..Settings::default()
        });
        assert_eq!(s.queues[0].id, "main", "main is added first");
        assert_eq!(s.queues[1].id, "night");
        assert_eq!(s.queues[1].name, "Night");
        assert_eq!(s.queues[1].max_parallel, 32);
        assert_eq!(s.queues[2].id, "night-2");
        assert!(!s.queues[3].schedule.enabled);
        assert_eq!(s.queues[3].after.kind, "none");
    }

    #[test]
    fn load_and_save_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let mut s = load(&store);
        assert!(!s.categories.is_empty());
        s.max_parallel = 7;
        save(&store, &s).unwrap();
        assert_eq!(load(&store).max_parallel, 7);
    }
}
