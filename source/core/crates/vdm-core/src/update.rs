//! Update checks (user-enabled only) and installer download.
//!
//! Nothing is contacted until the user sets an update address in Options and
//! clicks "Check now" or turns on the weekly check. The information downloaded
//! is verified with `vdm-update` (Ed25519 signature by a key built into this
//! program, product, channel, expiry, no rollback). The installer is downloaded
//! into the data folder and started only after its size and SHA-256 match the
//! signed entry, checked again right before it starts.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use vdm_proto::{Event, UpdateOffer, UpdateStatus};
use vdm_update::{Checks, Manifest, VerifyingKey};

use crate::manager::Manager;

const STATE_KEY: &str = "update_state";
pub const WEEK_SECS: i64 = 7 * 24 * 3600;
/// After a failed automatic check, wait this long before trying again.
pub const RETRY_SECS: i64 = 24 * 3600;
/// Inno Setup switches; /LAUNCH (ours) reopens Velocity after a silent upgrade.
const INSTALLER_ARGS: &[&str] = &["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/LAUNCH"];

pub const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};

/// Public keys this build trusts: `VDM_UPDATE_PUBKEY` at compile time, and in
/// debug builds also at run time (tests). Release builds ignore the run-time
/// variable so the trusted key cannot be swapped from outside.
pub fn trusted_keys() -> Vec<VerifyingKey> {
    let mut out = Vec::new();
    if let Some(k) = option_env!("VDM_UPDATE_PUBKEY") {
        match vdm_update::public_keys_from_list(k) {
            Ok(v) => out.extend(v),
            Err(e) => crate::log!("built-in update key is invalid: {e}"),
        }
    }
    if cfg!(debug_assertions) {
        if let Ok(k) = std::env::var("VDM_UPDATE_PUBKEY") {
            if let Ok(v) = vdm_update::public_keys_from_list(&k) {
                out.extend(v);
            }
        }
    }
    out
}

/// Persisted between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    checked_at: i64,
    /// `published_at` of the newest manifest accepted (rollback protection).
    min_published: i64,
    /// The verified manifest of an available update.
    manifest: Option<Manifest>,
    /// Version already announced in a notification.
    notified: String,
}

struct Inner {
    saved: Saved,
    state: String,
    error: Option<String>,
    downloaded: u64,
    installer: Option<PathBuf>,
    last_attempt: i64,
}

pub struct Updater {
    inner: Mutex<Inner>,
    busy: Arc<AtomicBool>,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Whether the weekly check should run now.
pub fn auto_check_due(
    enabled: bool,
    url: &str,
    checked_at: i64,
    last_attempt: i64,
    now: i64,
) -> bool {
    enabled
        && !url.trim().is_empty()
        && now - checked_at >= WEEK_SECS
        && now - last_attempt >= RETRY_SECS
}

fn updates_dir() -> PathBuf {
    crate::paths::data_dir().join("updates")
}

impl Updater {
    pub fn load(store: &vdm_store::Store) -> Updater {
        let saved: Saved = store
            .get_setting(STATE_KEY)
            .ok()
            .flatten()
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        let current = env!("CARGO_PKG_VERSION");
        // An update that is now installed (or older) is no longer offered.
        let saved = Saved {
            manifest: saved
                .manifest
                .clone()
                .filter(|m| is_newer(&m.version, current)),
            ..saved
        };
        let state = if saved.manifest.is_some() {
            "available"
        } else {
            "idle"
        };
        Updater {
            inner: Mutex::new(Inner {
                saved,
                state: state.into(),
                error: None,
                downloaded: 0,
                installer: None,
                last_attempt: 0,
            }),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn status(&self) -> UpdateStatus {
        let g = self.lock();
        UpdateStatus {
            current_version: env!("CARGO_PKG_VERSION").into(),
            key_configured: !trusted_keys().is_empty(),
            state: g.state.clone(),
            checked_at: g.saved.checked_at,
            latest: g.saved.manifest.as_ref().map(|m| UpdateOffer {
                version: m.version.clone(),
                published_at: m.published_at,
                notes: m.notes.clone(),
                notes_url: m.notes_url.clone(),
                size: m.installer.size,
            }),
            error: g.error.clone(),
            downloaded: g.downloaded,
        }
    }

    fn persist(&self, m: &Manager, saved: &Saved) {
        if let Ok(j) = serde_json::to_string(saved) {
            let _ = m.store().set_setting(STATE_KEY, &j);
        }
    }

    fn fail(&self, m: &Manager, msg: String) -> UpdateStatus {
        {
            let mut g = self.lock();
            g.state = "failed".into();
            g.error = Some(msg.clone());
        }
        crate::log!("update: {msg}");
        let s = self.status();
        m.emit(Event::Update { status: s.clone() });
        s
    }

    /// Read and verify the update information now (blocking).
    pub fn check(&self, m: &Manager) -> UpdateStatus {
        if self.busy.swap(true, Ordering::SeqCst) {
            return self.status();
        }
        let s = self.check_inner(m);
        self.busy.store(false, Ordering::SeqCst);
        s
    }

    fn check_inner(&self, m: &Manager) -> UpdateStatus {
        let cfg = m.settings().updates;
        let url = cfg.url.trim().to_owned();
        self.lock().last_attempt = now();
        if url.is_empty() {
            return self.fail(m, "No update address is set in Options → Updates.".into());
        }
        if !vdm_update::allowed_url(&url) {
            return self.fail(m, "The update address must start with https://.".into());
        }
        let keys = trusted_keys();
        if keys.is_empty() {
            return self.fail(
                m,
                "This build has no update key, so it cannot verify updates. Install new versions manually.".into(),
            );
        }
        {
            let mut g = self.lock();
            g.state = "checking".into();
            g.error = None;
        }
        m.emit(Event::Update {
            status: self.status(),
        });
        let fetched = match m.engine().fetch(
            &vdm_engine::Request::default(),
            &url,
            vdm_update::MAX_ENVELOPE + 1,
        ) {
            Ok(f) => f,
            Err(e) => return self.fail(m, format!("Could not reach the update server: {e}")),
        };
        if fetched.status != 200 {
            return self.fail(
                m,
                format!("The update server answered with status {}.", fetched.status),
            );
        }
        if fetched.truncated {
            return self.fail(m, vdm_update::UpdateError::TooLarge.to_string());
        }
        let min_published = self.lock().saved.min_published;
        let current = env!("CARGO_PKG_VERSION");
        let checks = Checks {
            now: now(),
            channel: &cfg.channel,
            current_version: current,
            arch: ARCH,
            min_published,
        };
        let v = match vdm_update::verify(&fetched.body, &keys, &checks) {
            Ok(v) => v,
            Err(e) => return self.fail(m, format!("Update rejected: {e}")),
        };
        let (saved, announce) = {
            let mut g = self.lock();
            g.saved.checked_at = now();
            g.saved.min_published = v.manifest.published_at;
            g.error = None;
            let mut announce = None;
            if v.newer {
                if g.saved.notified != v.manifest.version {
                    g.saved.notified = v.manifest.version.clone();
                    announce = Some(v.manifest.version.clone());
                }
                let same = g
                    .saved
                    .manifest
                    .as_ref()
                    .is_some_and(|old| old.installer == v.manifest.installer);
                if !same {
                    g.installer = None;
                    g.downloaded = 0;
                }
                g.state = if g.installer.is_some() {
                    "ready"
                } else {
                    "available"
                }
                .into();
                g.saved.manifest = Some(v.manifest);
            } else {
                g.saved.manifest = None;
                g.installer = None;
                g.state = "up_to_date".into();
            }
            (g.saved.clone(), announce)
        };
        self.persist(m, &saved);
        let s = self.status();
        crate::log!("update check: {}", s.state);
        m.emit(Event::Update { status: s.clone() });
        if let Some(v) = announce {
            m.notify_user(
                crate::i18n::t("update_title"),
                &crate::i18n::f("update_body", &[&v]),
            );
        }
        s
    }

    /// Download the offered installer on a background thread.
    pub fn download(self: &Arc<Self>, m: &Arc<Manager>) -> Result<UpdateStatus, String> {
        let manifest = self
            .lock()
            .saved
            .manifest
            .clone()
            .ok_or("No update is available. Check for updates first.")?;
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("An update check or download is already running.".into());
        }
        {
            let mut g = self.lock();
            g.state = "downloading".into();
            g.error = None;
            g.downloaded = 0;
        }
        let me = self.clone();
        let mgr = m.clone();
        std::thread::Builder::new()
            .name("vdm-update".into())
            .spawn(move || {
                let r = me.download_inner(&mgr, &manifest);
                match r {
                    Ok(p) => {
                        {
                            let mut g = me.lock();
                            g.installer = Some(p);
                            g.downloaded = manifest.installer.size;
                            g.state = "ready".into();
                        }
                        crate::log!("update {} downloaded and verified", manifest.version);
                        mgr.emit(Event::Update {
                            status: me.status(),
                        });
                    }
                    Err(e) => {
                        me.fail(&mgr, e);
                    }
                }
                me.busy.store(false, Ordering::SeqCst);
            })
            .map_err(|e| {
                self.busy.store(false, Ordering::SeqCst);
                e.to_string()
            })?;
        let s = self.status();
        m.emit(Event::Update { status: s.clone() });
        Ok(s)
    }

    fn download_inner(&self, m: &Manager, man: &Manifest) -> Result<PathBuf, String> {
        let i = &man.installer;
        let f = m
            .engine()
            .fetch(&vdm_engine::Request::default(), &i.url, i.size as usize + 1)
            .map_err(|e| format!("Could not download the installer: {e}"))?;
        if f.status != 200 {
            return Err(format!(
                "The update server answered with status {}.",
                f.status
            ));
        }
        if f.truncated || f.body.len() as u64 != i.size {
            return Err(vdm_update::UpdateError::Mismatch.to_string());
        }
        let dir = updates_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Remove older installers; keep only the one being downloaded.
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let name = vdm_engine::sanitize::sanitize_filename(&format!(
            "Velocity-{}-setup-{}.exe",
            man.version, i.arch
        ));
        let part = dir.join(format!("{name}.part"));
        let dest = dir.join(&name);
        std::fs::write(&part, &f.body).map_err(|e| e.to_string())?;
        if let Err(e) = vdm_update::verify_file(&part, i) {
            let _ = std::fs::remove_file(&part);
            return Err(e.to_string());
        }
        std::fs::rename(&part, &dest).map_err(|e| e.to_string())?;
        Ok(dest)
    }

    /// Verify the installer again and start it. The caller exits vdmcore.
    pub fn install(&self) -> Result<(), String> {
        let (path, manifest) = {
            let g = self.lock();
            match (&g.installer, &g.saved.manifest) {
                (Some(p), Some(m)) if g.state == "ready" => (p.clone(), m.clone()),
                _ => return Err("The update has not been downloaded yet.".into()),
            }
        };
        // The file sits in the user's data folder: check it again right
        // before starting it.
        if let Err(e) = vdm_update::verify_file(&path, &manifest.installer) {
            let mut g = self.lock();
            g.installer = None;
            g.state = "available".into();
            let _ = std::fs::remove_file(&path);
            return Err(e.to_string());
        }
        crate::log!("starting update installer {}", manifest.version);
        std::process::Command::new(&path)
            .args(INSTALLER_ARGS)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not start the installer: {e}"))
    }

    /// Called about once a minute: start the weekly check when it is due.
    pub fn tick(self: &Arc<Self>, m: &Arc<Manager>) {
        let cfg = m.settings().updates;
        let (checked_at, last_attempt) = {
            let g = self.lock();
            (g.saved.checked_at, g.last_attempt)
        };
        if !auto_check_due(cfg.auto_check, &cfg.url, checked_at, last_attempt, now())
            || trusted_keys().is_empty()
            || self.busy.load(Ordering::SeqCst)
        {
            return;
        }
        self.lock().last_attempt = now();
        let me = self.clone();
        let mgr = m.clone();
        let _ = std::thread::Builder::new()
            .name("vdm-update-check".into())
            .spawn(move || {
                me.check(&mgr);
            });
    }
}

fn is_newer(v: &str, current: &str) -> bool {
    match (
        vdm_update::Version::parse(v),
        vdm_update::Version::parse(current),
    ) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekly_check_schedule() {
        let now = 10 * WEEK_SECS;
        assert!(!auto_check_due(false, "https://x", 0, 0, now), "off");
        assert!(!auto_check_due(true, " ", 0, 0, now), "no address");
        assert!(
            auto_check_due(true, "https://x", 0, 0, now),
            "never checked"
        );
        assert!(!auto_check_due(
            true,
            "https://x",
            now - WEEK_SECS + 60,
            0,
            now
        ));
        assert!(auto_check_due(true, "https://x", now - WEEK_SECS, 0, now));
        assert!(
            !auto_check_due(true, "https://x", 0, now - 3600, now),
            "a failed attempt waits a day"
        );
    }

    #[test]
    fn newer_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("junk", "0.1.0"));
    }
}
