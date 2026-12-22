//! Shared limits: speed (token bucket), connections per host, and a
//! "network changed" signal that cuts retry back-off short.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Token-bucket rate limiter. Rate 0 = unlimited. The rate can change at any time.
#[derive(Debug)]
pub struct RateLimiter {
    rate: AtomicU64,
    state: Mutex<(f64, Instant)>,
}

impl RateLimiter {
    pub fn new(bytes_per_sec: u64) -> Self {
        RateLimiter {
            rate: AtomicU64::new(bytes_per_sec),
            state: Mutex::new((0.0, Instant::now())),
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }

    pub fn set_rate(&self, bytes_per_sec: u64) {
        self.rate.store(bytes_per_sec, Ordering::Relaxed);
    }

    /// Account for `n` received bytes, sleeping as long as needed to stay at the
    /// rate. Returns early when `stop()` becomes true or the limit is removed.
    pub fn consume(&self, n: u64, stop: &dyn Fn() -> bool) {
        let rate = self.rate();
        if rate == 0 || n == 0 {
            return;
        }
        let wait = {
            let mut g = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            let burst = (rate as f64 * 0.25).max(16.0 * 1024.0);
            let refill = now.duration_since(g.1).as_secs_f64() * rate as f64;
            g.0 = (g.0 + refill).min(burst) - n as f64;
            g.1 = now;
            if g.0 < 0.0 {
                Duration::from_secs_f64(-g.0 / rate as f64)
            } else {
                Duration::ZERO
            }
        };
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if stop() || self.rate() == 0 {
                return;
            }
            std::thread::sleep((until - Instant::now()).min(Duration::from_millis(50)));
        }
    }
}

/// Limits simultaneous connections per host across all downloads. 0 = unlimited.
#[derive(Debug)]
pub struct HostLimiter {
    max: AtomicU32,
    /// Hosts with their own maximum: `example.com` (also subdomains) or
    /// `*.example.com` (only subdomains).
    rules: Mutex<Vec<(String, u32)>>,
    counts: Mutex<HashMap<String, u32>>,
    cv: Condvar,
}

/// One connection slot; released on drop.
pub struct HostSlot {
    limiter: Arc<HostLimiter>,
    host: String,
}

impl Drop for HostSlot {
    fn drop(&mut self) {
        let mut g = self
            .limiter
            .counts
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(c) = g.get_mut(&self.host) {
            *c = c.saturating_sub(1);
            if *c == 0 {
                g.remove(&self.host);
            }
        }
        drop(g);
        self.limiter.cv.notify_all();
    }
}

impl HostLimiter {
    pub fn new(max_per_host: u32) -> Arc<Self> {
        Arc::new(HostLimiter {
            max: AtomicU32::new(max_per_host),
            rules: Mutex::new(Vec::new()),
            counts: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
        })
    }

    pub fn set_max(&self, max_per_host: u32) {
        self.max.store(max_per_host, Ordering::Relaxed);
        self.cv.notify_all();
    }

    pub fn set_rules(&self, rules: Vec<(String, u32)>) {
        *self.rules.lock().unwrap_or_else(|p| p.into_inner()) = rules;
        self.cv.notify_all();
    }

    /// Maximum for `host`: its own rule, else the general maximum (0 = none).
    pub fn max_for(&self, host: &str) -> u32 {
        self.rules
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(p, _)| host_matches(host, p))
            .map(|(_, n)| *n)
            .unwrap_or_else(|| self.max.load(Ordering::Relaxed))
    }

    /// Connections currently open to `host`.
    pub fn active(&self, host: &str) -> u32 {
        self.counts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(host)
            .copied()
            .unwrap_or(0)
    }

    /// Wait for a free slot. `None` if `stop()` became true while waiting.
    pub fn acquire(self: &Arc<Self>, host: &str, stop: &dyn Fn() -> bool) -> Option<HostSlot> {
        let mut g = self.counts.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if stop() {
                return None;
            }
            let max = self.max_for(host);
            let c = g.entry(host.to_owned()).or_insert(0);
            if max == 0 || *c < max {
                *c += 1;
                return Some(HostSlot {
                    limiter: self.clone(),
                    host: host.to_owned(),
                });
            }
            g = self
                .cv
                .wait_timeout(g, Duration::from_millis(100))
                .map(|r| r.0)
                .unwrap_or_else(|p| p.into_inner().0);
        }
    }
}

/// Limits shared by every download of one engine (and kept across engine rebuilds).
#[derive(Debug)]
pub struct Limits {
    pub global: RateLimiter,
    pub hosts: Arc<HostLimiter>,
}

impl Limits {
    pub fn new(global_bytes_per_sec: u64, max_per_host: u32) -> Arc<Self> {
        Arc::new(Limits {
            global: RateLimiter::new(global_bytes_per_sec),
            hosts: HostLimiter::new(max_per_host),
        })
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            global: RateLimiter::new(0),
            hosts: HostLimiter::new(0),
        }
    }
}

static NETWORK_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Signal that network connectivity changed (e.g. Wi-Fi reconnected): waiting
/// retries are attempted immediately.
pub fn network_changed() {
    NETWORK_EPOCH.fetch_add(1, Ordering::SeqCst);
}

pub fn network_epoch() -> u64 {
    NETWORK_EPOCH.load(Ordering::SeqCst)
}

/// `example.com` matches the host and its subdomains; `*.example.com` only subdomains.
pub fn host_matches(host: &str, pattern: &str) -> bool {
    let p = pattern.trim().to_ascii_lowercase();
    if p.is_empty() {
        return false;
    }
    match p.strip_prefix("*.") {
        Some(suffix) => host.ends_with(&format!(".{suffix}")),
        None => host == p || host.ends_with(&format!(".{p}")),
    }
}

/// Host part of a URL (lower-case), used as the per-host limit key.
pub fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn rate_limiter_holds_rate() {
        let rl = RateLimiter::new(1_000_000);
        let t = Instant::now();
        for _ in 0..20 {
            rl.consume(100_000, &|| false); // 2 MB at 1 MB/s ≈ 2 s minus the initial burst
        }
        let s = t.elapsed().as_secs_f64();
        assert!((1.6..2.6).contains(&s), "took {s:.2}s");
    }

    #[test]
    fn hosts_with_their_own_limit() {
        let h = HostLimiter::new(8);
        h.set_rules(vec![("slow.test".into(), 1), ("*.cdn.test".into(), 2)]);
        assert_eq!(h.max_for("slow.test"), 1);
        assert_eq!(h.max_for("dl.slow.test"), 1);
        assert_eq!(h.max_for("cdn.test"), 8);
        assert_eq!(h.max_for("a.cdn.test"), 2);
        let _one = h.acquire("slow.test", &|| false).unwrap();
        let t = Instant::now();
        let stop = move || t.elapsed() > Duration::from_millis(250);
        assert!(h.acquire("slow.test", &stop).is_none());
    }

    #[test]
    fn unlimited_and_live_changes() {
        let rl = RateLimiter::new(0);
        let t = Instant::now();
        rl.consume(1 << 30, &|| false);
        assert!(t.elapsed() < Duration::from_millis(50));
        rl.set_rate(1000);
        let stop = AtomicBool::new(false);
        let rl = Arc::new(rl);
        let r2 = rl.clone();
        let h = std::thread::spawn(move || {
            let t = Instant::now();
            r2.consume(1_000_000, &|| false); // would take ~1000 s
            t.elapsed()
        });
        std::thread::sleep(Duration::from_millis(200));
        rl.set_rate(0); // lifting the limit wakes the sleeper
        assert!(h.join().unwrap() < Duration::from_secs(2));
        // Stop also interrupts.
        rl.set_rate(1000);
        stop.store(true, Ordering::SeqCst);
        let t = Instant::now();
        rl.consume(1_000_000, &|| stop.load(Ordering::SeqCst));
        assert!(t.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn host_limiter_blocks_until_release() {
        let hl = HostLimiter::new(2);
        let a = hl.acquire("h", &|| false).unwrap();
        let _b = hl.acquire("h", &|| false).unwrap();
        let _other = hl.acquire("x", &|| false).unwrap();
        assert_eq!(hl.active("h"), 2);
        let hl2 = hl.clone();
        let waiter = std::thread::spawn(move || {
            let t = Instant::now();
            let _c = hl2.acquire("h", &|| false).unwrap();
            t.elapsed()
        });
        std::thread::sleep(Duration::from_millis(300));
        drop(a);
        assert!(waiter.join().unwrap() >= Duration::from_millis(250));
        // A stopped waiter gives up.
        let stop = AtomicBool::new(true);
        let _c = hl.acquire("h", &|| false).unwrap();
        assert!(hl.acquire("h", &|| stop.load(Ordering::SeqCst)).is_none());
    }

    #[test]
    fn host_parsing() {
        assert_eq!(host_of("https://Example.COM:8443/x"), "example.com");
        assert_eq!(host_of("ftp://user@ftp.test/p"), "ftp.test");
        assert_eq!(host_of("nonsense"), "");
    }
}
