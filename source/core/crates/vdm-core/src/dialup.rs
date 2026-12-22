//! Dial-up / VPN connections of Windows (RAS): list them, and connect the one
//! chosen in Options → Dial Up / VPN before downloads start.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vdm_proto::DialupSettings;
use windows_sys::Win32::NetworkManagement::Rras::{
    RasDialW, RasEnumConnectionsW, RasEnumEntriesW, RasGetErrorStringW, RasHangUpW, HRASCONN,
    RASCONNW, RASDIALPARAMSW, RASENTRYNAMEW,
};

const ERROR_BUFFER_TOO_SMALL: u32 = 603;

fn text(w: &[u16]) -> String {
    let n = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// Copy `s` into a fixed, NUL-terminated field; false when it does not fit.
fn put(field: &mut [u16], s: &str) -> bool {
    let w: Vec<u16> = s.encode_utf16().collect();
    if w.len() >= field.len() || w.contains(&0) {
        return false;
    }
    field[..w.len()].copy_from_slice(&w);
    field[w.len()] = 0;
    true
}

fn error_text(rc: u32) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: the buffer and its length in characters.
    let ok = unsafe { RasGetErrorStringW(rc, buf.as_mut_ptr(), buf.len() as u32) } == 0;
    let t = text(&buf).trim().to_owned();
    if ok && !t.is_empty() {
        t
    } else {
        format!("error {rc}")
    }
}

/// Names of the user's dial-up / VPN connections.
pub fn entries() -> Result<Vec<String>, String> {
    let mut count = 16usize;
    loop {
        // SAFETY: plain-data structs; the first element's size field is set per
        // the API contract, and the byte count matches the allocation.
        let (rc, buf, n, cb) = unsafe {
            let mut buf: Vec<RASENTRYNAMEW> = vec![std::mem::zeroed(); count];
            for e in buf.iter_mut() {
                e.dwSize = std::mem::size_of::<RASENTRYNAMEW>() as u32;
            }
            let mut cb = (count * std::mem::size_of::<RASENTRYNAMEW>()) as u32;
            let mut n = 0u32;
            let rc = RasEnumEntriesW(
                std::ptr::null(),
                std::ptr::null(),
                buf.as_mut_ptr(),
                &mut cb,
                &mut n,
            );
            (rc, buf, n, cb)
        };
        if rc == ERROR_BUFFER_TOO_SMALL && count < 4096 {
            count = (cb as usize / std::mem::size_of::<RASENTRYNAMEW>()).max(count * 2);
            continue;
        }
        if rc != 0 {
            return Err(error_text(rc));
        }
        let mut v: Vec<String> = buf
            .iter()
            .take(n as usize)
            .map(|e| text(&{ e.szEntryName }))
            .collect();
        v.sort();
        v.dedup();
        return Ok(v);
    }
}

fn is_connected(entry: &str) -> bool {
    // SAFETY: as in `entries`.
    unsafe {
        let mut conns: Vec<RASCONNW> = vec![std::mem::zeroed(); 32];
        for c in conns.iter_mut() {
            c.dwSize = std::mem::size_of::<RASCONNW>() as u32;
        }
        let mut cb = (conns.len() * std::mem::size_of::<RASCONNW>()) as u32;
        let mut n = 0u32;
        RasEnumConnectionsW(conns.as_mut_ptr(), &mut cb, &mut n) == 0
            && conns
                .iter()
                .take(n as usize)
                .any(|c| text(&{ c.szEntryName }).eq_ignore_ascii_case(entry))
    }
}

/// Connect `entry` and wait for the result.
fn connect(entry: &str, username: &str, password: &str) -> Result<(), String> {
    // SAFETY: a zeroed plain-data struct with its size set; without a
    // notifier RasDialW returns only when connected or failed.
    unsafe {
        let mut p: RASDIALPARAMSW = std::mem::zeroed();
        p.dwSize = std::mem::size_of::<RASDIALPARAMSW>() as u32;
        let (mut name, mut user, mut pass) = (p.szEntryName, p.szUserName, p.szPassword);
        if !put(&mut name, entry) || !put(&mut user, username) || !put(&mut pass, password) {
            return Err("name, user name or password too long".into());
        }
        (p.szEntryName, p.szUserName, p.szPassword) = (name, user, pass);
        let mut h: HRASCONN = std::mem::zeroed();
        let rc = RasDialW(
            std::ptr::null(),
            std::ptr::null(),
            &p,
            0,
            std::ptr::null(),
            &mut h,
        );
        if rc == 0 {
            return Ok(());
        }
        if h != std::mem::zeroed() {
            RasHangUpW(h); // a failed attempt still holds the port
        }
        Err(error_text(rc))
    }
}

#[derive(Default)]
struct Flags {
    busy: AtomicBool,
    /// Gave up: wait for the user (resume, start queue, new settings).
    failed: AtomicBool,
}

/// Connects in the background, one attempt series at a time.
#[derive(Default)]
pub struct Dialer {
    flags: Arc<Flags>,
    /// Last answer of `connected`, asked often.
    cache: Mutex<Option<(Instant, String, bool)>>,
}

impl Dialer {
    pub fn connected(&self, entry: &str) -> bool {
        let mut c = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((t, e, ok)) = c.as_ref() {
            if e == entry && t.elapsed() < Duration::from_secs(3) {
                return *ok;
            }
        }
        let ok = is_connected(entry);
        *c = Some((Instant::now(), entry.to_owned(), ok));
        ok
    }

    /// Allow new attempts after giving up.
    pub fn retry(&self) {
        self.flags.failed.store(false, Ordering::SeqCst);
        *self.cache.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Start connecting unless that is already under way or has been given up.
    pub fn dial(
        &self,
        cfg: DialupSettings,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        if self.flags.failed.load(Ordering::SeqCst) || self.flags.busy.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let flags = self.flags.clone();
        let spawned = std::thread::Builder::new()
            .name("vdm-dial".into())
            .spawn(move || {
                let password = crate::creds::read(&crate::creds::dialup_target())
                    .map(|(_, p)| p)
                    .unwrap_or_default();
                let mut n = 0;
                let result = loop {
                    n += 1;
                    match connect(&cfg.entry, &cfg.username, &password) {
                        Ok(()) => break Ok(()),
                        Err(e) if cfg.attempts != 0 && n >= cfg.attempts => break Err(e),
                        Err(_) => std::thread::sleep(Duration::from_secs(u64::from(
                            cfg.interval_secs.max(1),
                        ))),
                    }
                };
                flags.failed.store(result.is_err(), Ordering::SeqCst);
                flags.busy.store(false, Ordering::SeqCst);
                done(result);
            });
        if spawned.is_err() {
            self.flags.busy.store(false, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_connections_and_reports_a_missing_one() {
        entries().unwrap();
        let name = "Velocity test connection that does not exist";
        assert!(!is_connected(name));
        assert!(!connect(name, "u", "p").unwrap_err().is_empty());
        assert!(connect(&"x".repeat(300), "", "").is_err());
    }

    #[test]
    fn gives_up_after_the_attempts_until_retried() {
        let d = Dialer::default();
        let cfg = DialupSettings {
            enabled: true,
            entry: "Velocity test connection that does not exist".into(),
            attempts: 1,
            ..Default::default()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let t2 = tx.clone();
        d.dial(cfg.clone(), move |r| tx.send(r.is_err()).unwrap());
        assert!(rx.recv_timeout(Duration::from_secs(20)).unwrap());
        d.dial(cfg.clone(), move |_| t2.send(true).unwrap());
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        d.retry();
        let (tx, rx) = std::sync::mpsc::channel();
        d.dial(cfg, move |r| tx.send(r.is_err()).unwrap());
        assert!(rx.recv_timeout(Duration::from_secs(20)).unwrap());
    }
}
