//! Grabber projects inside vdmcore: saving, crawl threads, adding downloads,
//! scheduled re-runs and link rewriting for offline copies.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use url::Url;
use vdm_engine::sanitize::{safe_join, sanitize_filename};
use vdm_engine::{now_unix, DownloadState, Engine, Fetched, Request, Status};
use vdm_proto::{
    AddRequest, Event, GrabbedFile, GrabberProject, GrabberProjectInfo, GrabberResults, GrabberRun,
    SiteCookie, SiteLogin,
};
use vdm_store::Store;

use super::crawl::{self, Outcome, Progress, Web};
use super::filter::{self, Filters};
use super::{links, session};
use crate::manager::Manager;
use crate::schedule::Due;

struct Job {
    cancel: Arc<AtomicBool>,
    shared: Arc<Mutex<JobState>>,
    download_all: bool,
    /// Progress last sent to clients.
    sent: Progress,
}

#[derive(Default)]
struct JobState {
    progress: Progress,
    done: Option<Result<Outcome, String>>,
}

struct Entry {
    project: GrabberProject,
    run: GrabberRun,
    files: Vec<GrabbedFile>,
    job: Option<Job>,
    /// Downloads were added: run the project's completion actions once they end.
    after_pending: bool,
}

#[derive(Default)]
pub struct Grabber {
    entries: Mutex<BTreeMap<i64, Entry>>,
    /// Re-entrancy guard: `tick` adds downloads, and adding a download ticks.
    ticking: AtomicBool,
    last_minute: Mutex<i64>,
    /// Sign-ins per project; in memory only, gone when vdmcore stops.
    sessions: Mutex<HashMap<i64, Arc<Vec<SiteCookie>>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Default destination: `<Downloads>\Grabber\<project name>`.
fn dest_root(p: &GrabberProject) -> PathBuf {
    if !p.dest_dir.trim().is_empty() {
        return PathBuf::from(p.dest_dir.trim());
    }
    crate::winutil::downloads_folder()
        .join("Grabber")
        .join(sanitize_filename(&p.name))
}

/// Check and tidy a project before saving it.
pub fn validate(mut p: GrabberProject, queues: &[String]) -> Result<GrabberProject, String> {
    p.start_url = p.start_url.trim().to_owned();
    let start = Url::parse(&p.start_url).map_err(|_| "enter a valid start address".to_owned())?;
    Filters::new(&p)?;
    p.name = p.name.trim().to_owned();
    if p.name.is_empty() {
        p.name = start.host_str().unwrap_or("Project").to_owned();
    }
    if !vdm_proto::GRABBER_TEMPLATES.contains(&p.template.as_str()) {
        p.template = "custom".into();
    }
    if !matches!(p.scope.as_str(), "site" | "host" | "list") {
        p.scope = "site".into();
    }
    if p.max_depth > 20 {
        return Err("the link depth can be at most 20".into());
    }
    if p.max_pages == 0 || p.max_pages > 100_000 {
        return Err("the page limit must be between 1 and 100000".into());
    }
    if p.max_files == 0 || p.max_files > 100_000 {
        return Err("the file limit must be between 1 and 100000".into());
    }
    if p.delay_ms > 60_000 {
        return Err("the delay can be at most 60000 ms".into());
    }
    if let (Some(a), Some(b)) = (p.min_size, p.max_size) {
        if a > b {
            return Err("the minimum size is larger than the maximum size".into());
        }
    }
    if p.rerun_hours > 24 * 365 {
        return Err("re-run interval is too long".into());
    }
    let dest = p.dest_dir.trim().to_owned();
    if !dest.is_empty() && !Path::new(&dest).is_absolute() {
        return Err("the destination folder must be a full path (like C:\\Sites)".into());
    }
    p.dest_dir = dest;
    crate::settings::normalize_schedule(&mut p.schedule);
    p.after
        .retain(|a| a.kind != "none" && crate::actions::KINDS.contains(&a.kind.as_str()));
    p.after.truncate(8);
    if !queues.contains(&p.queue_id) {
        p.queue_id = vdm_proto::MAIN_QUEUE.to_owned();
    }
    let clean = |v: Vec<String>| -> Vec<String> {
        v.into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    };
    p.file_types = clean(p.file_types);
    p.include = clean(p.include);
    p.exclude = clean(p.exclude);
    p.domains = clean(p.domains);
    Ok(p)
}

/// The engine, with the site logins from Options for each address.
struct EngineWeb {
    engine: Arc<Engine>,
    logins: Vec<SiteLogin>,
    cookies: Arc<Vec<SiteCookie>>,
}

impl Web for EngineWeb {
    fn fetch(&self, url: &str, max_body: usize) -> Result<Fetched, String> {
        let mut req = Request {
            url: url.to_owned(),
            ..Default::default()
        };
        if let Some((u, p)) = crate::manager::site_login_for(url, &self.logins) {
            req.username = Some(u);
            req.password = Some(p);
        }
        req.cookie = Url::parse(url)
            .ok()
            .and_then(|u| session::cookie_header(&u, &self.cookies, now_unix()));
        self.engine
            .fetch(&req, url, max_body)
            .map_err(|e| e.to_string())
    }

    fn signed_in(&self) -> bool {
        !self.cookies.is_empty()
    }
}

impl Grabber {
    fn session(&self, id: i64) -> Arc<Vec<SiteCookie>> {
        lock(&self.sessions).get(&id).cloned().unwrap_or_default()
    }

    /// Use these cookies for the project from now on; none = signed out.
    pub fn sign_in(&self, id: i64, cookies: Vec<SiteCookie>) -> Result<(), String> {
        if !lock(&self.entries).contains_key(&id) {
            return Err("no such project".into());
        }
        let cookies = session::clean(cookies);
        let mut s = lock(&self.sessions);
        if cookies.is_empty() {
            s.remove(&id);
        } else {
            crate::log!(
                "grabber project {id}: signed in ({} cookies)",
                cookies.len()
            );
            s.insert(id, Arc::new(cookies));
        }
        Ok(())
    }

    pub fn load(store: &Store) -> Grabber {
        let g = Grabber::default();
        let rows = store.grabber_list().unwrap_or_else(|e| {
            crate::log!("could not read grabber projects: {e}");
            Vec::new()
        });
        let mut entries = lock(&g.entries);
        for row in rows {
            let Ok(mut project) = serde_json::from_str::<GrabberProject>(&row.project) else {
                crate::log!("grabber project {} is unreadable; skipped", row.id);
                continue;
            };
            project.id = row.id;
            let mut run: GrabberRun = row
                .run
                .as_deref()
                .and_then(|r| serde_json::from_str(r).ok())
                .unwrap_or_default();
            run.project_id = row.id;
            if run.state.is_empty() {
                run.state = "idle".into();
            }
            if run.state == "crawling" {
                run.state = "stopped".into();
                run.message = Some("Interrupted (Velocity was closed)".into());
            }
            let files = row
                .files
                .as_deref()
                .and_then(|f| serde_json::from_str(f).ok())
                .unwrap_or_default();
            entries.insert(
                row.id,
                Entry {
                    project,
                    run,
                    files,
                    job: None,
                    after_pending: false,
                },
            );
        }
        drop(entries);
        g
    }

    pub fn list(&self) -> Vec<GrabberProjectInfo> {
        let signed: Vec<i64> = lock(&self.sessions).keys().copied().collect();
        lock(&self.entries)
            .values()
            .map(|e| GrabberProjectInfo {
                project: e.project.clone(),
                run: e.run.clone(),
                signed_in: signed.contains(&e.project.id),
            })
            .collect()
    }

    pub fn save(&self, m: &Manager, p: GrabberProject) -> Result<GrabberProject, String> {
        let queues: Vec<String> = m.settings().queues.iter().map(|q| q.id.clone()).collect();
        let mut p = validate(p, &queues)?;
        let json = |p: &GrabberProject| serde_json::to_string(p).map_err(|e| e.to_string());
        let mut entries = lock(&self.entries);
        if p.id == 0 {
            p.id = m
                .store()
                .grabber_insert(&json(&p)?)
                .map_err(|e| e.to_string())?;
            m.store()
                .grabber_update(p.id, &json(&p)?)
                .map_err(|e| e.to_string())?;
            entries.insert(
                p.id,
                Entry {
                    project: p.clone(),
                    run: GrabberRun {
                        project_id: p.id,
                        state: "idle".into(),
                        ..Default::default()
                    },
                    files: Vec::new(),
                    job: None,
                    after_pending: false,
                },
            );
        } else {
            let e = entries.get_mut(&p.id).ok_or("no such project")?;
            m.store()
                .grabber_update(p.id, &json(&p)?)
                .map_err(|e| e.to_string())?;
            e.project = p.clone();
        }
        Ok(p)
    }

    pub fn delete(&self, m: &Manager, id: i64) -> Result<(), String> {
        let mut entries = lock(&self.entries);
        let e = entries.remove(&id).ok_or("no such project")?;
        lock(&self.sessions).remove(&id);
        if let Some(j) = e.job {
            j.cancel.store(true, Ordering::SeqCst);
        }
        m.store().grabber_delete(id).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn results(&self, id: i64) -> Result<GrabberResults, String> {
        let entries = lock(&self.entries);
        let e = entries.get(&id).ok_or("no such project")?;
        Ok(GrabberResults {
            run: e.run.clone(),
            files: e.files.clone(),
        })
    }

    pub fn stop(&self, id: i64) -> Result<(), String> {
        let entries = lock(&self.entries);
        let e = entries.get(&id).ok_or("no such project")?;
        if let Some(j) = &e.job {
            j.cancel.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        for e in lock(&self.entries).values() {
            if let Some(j) = &e.job {
                j.cancel.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn start(&self, m: &Manager, id: i64, download_all: bool) -> Result<(), String> {
        let mut entries = lock(&self.entries);
        let e = entries.get_mut(&id).ok_or("no such project")?;
        if e.job.is_some() {
            return Err("this project is already running".into());
        }
        let project = e.project.clone();
        Filters::new(&project)?;
        let previous: HashMap<String, GrabbedFile> = e
            .files
            .iter()
            .filter(|f| f.download_id.is_some())
            .map(|f| (f.url.clone(), f.clone()))
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(JobState::default()));
        let web = EngineWeb {
            engine: m.engine(),
            logins: m.settings().network.site_logins.clone(),
            cookies: self.session(id),
        };
        let store = m.store().clone();
        let (c, sh) = (cancel.clone(), shared.clone());
        std::thread::Builder::new()
            .name(format!("vdm-grabber-{id}"))
            .spawn(move || {
                let mut report = |p: &Progress| lock(&sh).progress = p.clone();
                let mut result = crawl::crawl(&project, &web, &c, &mut report);
                if let Ok(o) = &mut result {
                    mark_known(o, &previous, &project, &store, &web.engine, &c);
                }
                lock(&sh).done = Some(result);
            })
            .map_err(|e| format!("could not start the grabber: {e}"))?;
        e.run = GrabberRun {
            project_id: id,
            state: "crawling".into(),
            started_at: Some(now_unix()),
            ..Default::default()
        };
        e.after_pending = false;
        e.job = Some(Job {
            cancel,
            shared,
            download_all,
            sent: Progress::default(),
        });
        let run = e.run.clone();
        drop(entries);
        crate::log!("grabber project {id} started");
        m.emit(Event::Grabber { run });
        Ok(())
    }

    /// Progress events, finished crawls, scheduled re-runs. Called by the manager tick.
    pub fn tick(&self, m: &Manager) {
        if self.ticking.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut events = Vec::new();
        let mut finished = Vec::new();
        {
            let mut entries = lock(&self.entries);
            for (id, e) in entries.iter_mut() {
                let Some(job) = e.job.as_mut() else {
                    continue;
                };
                let mut st = lock(&job.shared);
                if let Some(done) = st.done.take() {
                    drop(st);
                    let download_all = job.download_all;
                    e.job = None;
                    e.run.current = None;
                    e.run.pages_waiting = 0;
                    e.run.finished_at = Some(now_unix());
                    match done {
                        Ok(o) => {
                            e.run.pages = o.progress.pages;
                            e.run.files = o.files.len() as u32;
                            e.run.errors = o.progress.errors;
                            e.run.depth = o.progress.depth;
                            e.run.bytes = o.progress.bytes;
                            e.run.message = o.message;
                            e.run.state = if o.stopped { "stopped" } else { "ready" }.into();
                            e.files = o.files;
                        }
                        Err(msg) => {
                            e.run.state = "failed".into();
                            e.run.message = Some(msg);
                        }
                    }
                    persist(m.store(), e);
                    crate::log!("grabber project {id} finished: {} files", e.files.len());
                    events.push(e.run.clone());
                    if download_all && e.run.state == "ready" {
                        finished.push(*id);
                    }
                } else if st.progress != job.sent {
                    job.sent = st.progress.clone();
                    e.run.pages = st.progress.pages;
                    e.run.files = st.progress.files;
                    e.run.errors = st.progress.errors;
                    e.run.pages_waiting = st.progress.waiting;
                    e.run.depth = st.progress.depth;
                    e.run.bytes = st.progress.bytes;
                    e.run.current = st.progress.current.clone();
                    events.push(e.run.clone());
                }
            }
        }
        for run in events {
            m.emit(Event::Grabber { run });
        }
        for id in finished {
            // Scheduled or "download everything" runs: new and changed files only.
            let urls: Vec<String> = self
                .results(id)
                .map(|r| {
                    r.files
                        .into_iter()
                        .filter(|f| f.status != "unchanged" && f.status != "queued")
                        .map(|f| f.url)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(e) = self.download(m, id, &urls) {
                crate::log!("grabber project {id}: could not add downloads: {e}");
            }
        }
        self.schedule(m);
        self.finish(m);
        self.ticking.store(false, Ordering::SeqCst);
    }

    /// Completion actions of projects whose downloads have all ended.
    fn finish(&self, m: &Manager) {
        let ended: Vec<(GrabberProject, Vec<i64>)> = {
            let mut entries = lock(&self.entries);
            entries
                .values_mut()
                .filter(|e| e.after_pending && e.job.is_none())
                .filter_map(|e| {
                    let ids = queued_ids(&e.files);
                    if ids.iter().any(|d| m.is_busy(*d)) {
                        return None;
                    }
                    e.after_pending = false;
                    (!e.project.after.is_empty()).then(|| (e.project.clone(), ids))
                })
                .collect()
        };
        for (p, ids) in ended {
            // The user paused some of them: the project is not finished, and
            // the computer must not shut down.
            if ids
                .iter()
                .any(|d| matches!(m.store().load(*d), Ok(Some(st)) if st.status == Status::Paused))
            {
                continue;
            }
            crate::log!("grabber project {} finished its downloads", p.id);
            let done = crate::i18n::f("queue_done", &[&p.name]);
            for a in &p.after {
                m.perform(a, &done);
            }
        }
    }

    /// Stop exploring and pause the project's downloads (stop time).
    fn stop_all(&self, m: &Manager, id: i64) {
        let ids = {
            let mut entries = lock(&self.entries);
            let Some(e) = entries.get_mut(&id) else {
                return;
            };
            if let Some(j) = e.job.as_mut() {
                j.cancel.store(true, Ordering::SeqCst);
                j.download_all = false;
            }
            e.after_pending = false;
            queued_ids(&e.files)
        };
        let busy: Vec<i64> = ids.into_iter().filter(|d| m.is_busy(*d)).collect();
        m.pause(&busy);
    }

    fn schedule(&self, m: &Manager) {
        let now = now_unix();
        {
            let mut last = lock(&self.last_minute);
            if now / 60 == *last {
                return;
            }
            *last = now / 60;
        }
        let due: Vec<i64> = lock(&self.entries)
            .values()
            .filter(|e| e.job.is_none() && rerun_due(&e.project, &e.run, now))
            .map(|e| e.project.id)
            .collect();
        let local = crate::schedule::local_now();
        let timed: Vec<(i64, Due)> = lock(&self.entries)
            .values()
            .flat_map(|e| {
                crate::schedule::due(&e.project.schedule, &local)
                    .into_iter()
                    .map(|d| (e.project.id, d))
            })
            .collect();
        for (id, d) in timed {
            crate::log!("grabber project {id}: schedule: {d:?}");
            match d {
                Due::Stop => self.stop_all(m, id),
                Due::Start => {
                    if let Err(e) = self.start(m, id, true) {
                        crate::log!("grabber project {id}: scheduled start failed: {e}");
                    }
                }
            }
        }
        for id in due {
            crate::log!("grabber project {id}: scheduled re-run");
            if let Err(e) = self.start(m, id, true) {
                crate::log!("grabber project {id}: scheduled re-run failed: {e}");
            }
        }
    }

    /// Add downloads for these result addresses (re-downloads in place when
    /// a file was downloaded before).
    pub fn download(&self, m: &Manager, id: i64, urls: &[String]) -> Result<u32, String> {
        let (project, files) = {
            let entries = lock(&self.entries);
            let e = entries.get(&id).ok_or("no such project")?;
            if e.job.is_some() {
                return Err("wait until the crawl has finished".into());
            }
            (e.project.clone(), e.files.clone())
        };
        let root = dest_root(&project);
        if !root.is_absolute() {
            return Err("the destination folder must be a full path".into());
        }
        let wanted: std::collections::HashSet<&str> = urls.iter().map(String::as_str).collect();
        // Mark the chosen files first: a saved page may finish downloading while
        // the rest are still being added, and its links must already map to them.
        {
            let mut entries = lock(&self.entries);
            if let Some(e) = entries.get_mut(&id) {
                for f in e
                    .files
                    .iter_mut()
                    .filter(|f| wanted.contains(f.url.as_str()))
                {
                    f.status = "queued".into();
                }
            }
        }
        let mut updates: HashMap<String, (Option<i64>, String)> = HashMap::new();
        let mut added = 0u32;
        let mut first_error = None;
        let cookies = self.session(id);
        let now = now_unix();
        for f in files.iter().filter(|f| wanted.contains(f.url.as_str())) {
            let cookie = Url::parse(&f.url)
                .ok()
                .and_then(|u| session::cookie_header(&u, &cookies, now));
            if let Some(did) = f.download_id {
                if cookie.is_some() {
                    m.set_cookie(did, cookie.clone());
                }
                match m.redownload_in_place(did) {
                    Ok(true) => {
                        updates.insert(f.url.clone(), (Some(did), "queued".into()));
                        added += 1;
                        continue;
                    }
                    Ok(false) => {
                        // Already waiting or running.
                        updates.insert(f.url.clone(), (Some(did), "queued".into()));
                        continue;
                    }
                    // The old download was removed: add it again.
                    Err(_) => {}
                }
            }
            let target = match safe_join(&root, &f.local_path) {
                Ok(t) => t,
                Err(e) => {
                    crate::log!(
                        "grabber: unsafe path for {}: {e}",
                        crate::log::redact(&f.url)
                    );
                    continue;
                }
            };
            let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
                continue;
            };
            let req = AddRequest {
                url: f.url.clone(),
                dest_dir: Some(dir.to_string_lossy().into_owned()),
                file_name: Some(name.to_string_lossy().into_owned()),
                start: true,
                referer: (!f.referer.is_empty()).then(|| f.referer.clone()),
                allow_duplicate: true,
                queue_id: Some(project.queue_id.clone()),
                cookie,
                ..Default::default()
            };
            match m.add(req) {
                Ok(info) => {
                    updates.insert(f.url.clone(), (Some(info.id), "queued".into()));
                    added += 1;
                }
                Err(e) => {
                    updates.insert(f.url.clone(), (f.download_id, "found".into()));
                    first_error.get_or_insert(e);
                }
            }
        }
        let run = {
            let mut entries = lock(&self.entries);
            let e = entries.get_mut(&id).ok_or("no such project")?;
            for f in e.files.iter_mut() {
                if let Some((did, status)) = updates.remove(&f.url) {
                    f.download_id = did;
                    f.status = status;
                }
            }
            if added > 0 || !urls.is_empty() {
                e.run.state = "downloading".into();
            }
            e.after_pending = true;
            persist(m.store(), e);
            e.run.clone()
        };
        m.emit(Event::Grabber { run });
        match (added, first_error) {
            (0, Some(e)) => Err(e),
            _ => Ok(added),
        }
    }

    /// A download finished: if it is a saved page of a project that rewrites
    /// links, point its links at the local copies.
    pub fn on_complete(&self, st: &DownloadState) {
        let Some(path) = st.final_path.clone() else {
            return;
        };
        let job = {
            let entries = lock(&self.entries);
            entries.values().find_map(|e| {
                if !e.project.rewrite_links {
                    return None;
                }
                // Matched by address and folder, not by download id: the page can
                // complete before its id is recorded in the results.
                let page = e.files.iter().find(|f| {
                    f.kind == "page"
                        && (f.download_id == Some(st.id)
                            || (f.url == st.request.url && path.starts_with(dest_root(&e.project))))
                })?;
                let map: HashMap<String, String> = e
                    .files
                    .iter()
                    .filter(|f| f.download_id.is_some() || f.status == "queued")
                    .filter_map(|f| {
                        Url::parse(&f.url)
                            .ok()
                            .map(|u| (filter::normalize(&u), f.local_path.clone()))
                    })
                    .collect();
                Some((page.url.clone(), page.local_path.clone(), map))
            })
        };
        let Some((page_url, page_local, map)) = job else {
            return;
        };
        if let Err(e) = rewrite_page(&path, &page_url, &page_local, &map) {
            crate::log!("could not rewrite links in {}: {e}", path.display());
        }
    }
}

/// Downloads of this project that were added by its latest run.
fn queued_ids(files: &[GrabbedFile]) -> Vec<i64> {
    files
        .iter()
        .filter(|f| f.status == "queued")
        .filter_map(|f| f.download_id)
        .collect()
}

/// Is a scheduled re-run due? Only projects that ran before (and finished)
/// are re-run, `rerun_hours` after the end of the previous run.
pub fn rerun_due(p: &GrabberProject, run: &GrabberRun, now: i64) -> bool {
    p.rerun_hours > 0
        && run.state != "crawling"
        && run
            .finished_at
            .is_some_and(|t| now - t >= i64::from(p.rerun_hours) * 3600)
}

/// Rewrite links in a saved page so they point at the local copies.
pub fn rewrite_page(
    path: &Path,
    page_url: &str,
    page_local: &str,
    map: &HashMap<String, String>,
) -> std::io::Result<()> {
    let page = Url::parse(page_url).map_err(|e| std::io::Error::other(e.to_string()))?;
    let html = std::fs::read(path)?;
    let f = |u: &Url| {
        map.get(&filter::normalize(u))
            .map(|to| filter::relative_link(page_local, to))
    };
    let (_, out) = links::process(&html, &page, Some(&f));
    if out.is_empty() || out == html {
        return Ok(());
    }
    let tmp = path.with_extension("rewrite.tmp");
    std::fs::write(&tmp, &out)?;
    vdm_engine::fsutil::replace_file(&tmp, path)
}

fn persist(store: &Store, e: &Entry) {
    let run = serde_json::to_string(&e.run).unwrap_or_default();
    let files = serde_json::to_string(&e.files).unwrap_or_else(|_| "[]".into());
    if let Err(err) = store.grabber_save_run(e.project.id, &run, &files) {
        crate::log!("could not save grabber project {}: {err}", e.project.id);
    }
}

/// Carry earlier downloads over to the new results; with "only new", check
/// whether each downloaded file changed on the server.
fn mark_known(
    o: &mut Outcome,
    previous: &HashMap<String, GrabbedFile>,
    p: &GrabberProject,
    store: &Store,
    engine: &Engine,
    cancel: &AtomicBool,
) {
    for f in o.files.iter_mut() {
        let Some(prev) = previous.get(&f.url) else {
            continue;
        };
        let Some(did) = prev.download_id else {
            continue;
        };
        let Ok(Some(st)) = store.load(did) else {
            continue;
        };
        f.download_id = Some(did);
        if st.status != Status::Completed {
            f.status = "queued".into();
            continue;
        }
        if !st.final_path.as_deref().is_some_and(Path::exists) {
            // Deleted locally: download again.
            continue;
        }
        if !p.only_new || cancel.load(Ordering::SeqCst) {
            continue;
        }
        std::thread::sleep(Duration::from_millis(u64::from(p.delay_ms)));
        f.status = match engine.check_remote(&st) {
            Ok(false) => "unchanged",
            Ok(true) => "changed",
            Err(_) => "found",
        }
        .into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rerun_schedule() {
        let mut p = GrabberProject {
            rerun_hours: 6,
            ..Default::default()
        };
        let mut run = GrabberRun {
            state: "downloading".into(),
            finished_at: Some(1_000_000),
            ..Default::default()
        };
        assert!(!rerun_due(&p, &run, 1_000_000 + 6 * 3600 - 1));
        assert!(rerun_due(&p, &run, 1_000_000 + 6 * 3600));
        run.finished_at = None;
        assert!(!rerun_due(&p, &run, i64::MAX / 2), "never ran");
        run.finished_at = Some(0);
        p.rerun_hours = 0;
        assert!(!rerun_due(&p, &run, 1_000_000_000), "off");
    }

    #[test]
    fn validation() {
        let q = vec!["main".to_owned()];
        let p = validate(
            GrabberProject {
                start_url: " https://www.example.test/x ".into(),
                template: "weird".into(),
                queue_id: "gone".into(),
                file_types: vec![" jpg ".into(), "".into()],
                ..Default::default()
            },
            &q,
        )
        .unwrap();
        assert_eq!(p.name, "www.example.test");
        assert_eq!(p.template, "custom");
        assert_eq!(p.queue_id, "main");
        assert_eq!(p.file_types, ["jpg"]);
        let bad = |f: &dyn Fn(&mut GrabberProject)| {
            let mut p = GrabberProject {
                start_url: "https://x.test/".into(),
                ..Default::default()
            };
            f(&mut p);
            validate(p, &q).is_err()
        };
        assert!(bad(&|p| p.start_url = "not a url".into()));
        assert!(bad(&|p| p.max_pages = 0));
        assert!(bad(&|p| p.max_depth = 21));
        assert!(bad(&|p| p.dest_dir = "relative\\dir".into()));
        assert!(bad(&|p| {
            p.min_size = Some(10);
            p.max_size = Some(5);
        }));
    }
}
