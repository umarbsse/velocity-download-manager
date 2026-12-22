//! Minimal FTP server for tests (passive mode, binary, REST, SIZE, MDTM).
//!
//! File names encode the content: `file-<size>-<seed>.bin`, optionally
//! `file-<size>-<seed>-rate<bytes_per_sec>.bin`. Content is the same
//! deterministic stream as the HTTP server ([`crate::expected_bytes`]) for the
//! server's current *version*; `set_version` simulates a changed remote file.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

#[derive(Debug, Clone, Default)]
pub struct FtpOptions {
    /// Require this user name and password (otherwise any login is accepted).
    pub credentials: Option<(String, String)>,
}

struct State {
    opts: FtpOptions,
    version: AtomicU64,
    log: Mutex<Vec<String>>,
}

pub struct FtpServer {
    addr: SocketAddr,
    state: Arc<State>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct FileSpec {
    size: u64,
    seed: u64,
    rate: Option<u64>,
}

fn parse_name(path: &str) -> Option<FileSpec> {
    let name = path.rsplit('/').next()?.strip_suffix(".bin")?;
    let mut parts = name.split('-');
    if parts.next()? != "file" {
        return None;
    }
    let size = parts.next()?.parse().ok()?;
    let seed = parts.next()?.parse().ok()?;
    let rate = parts
        .next()
        .and_then(|r| r.strip_prefix("rate")?.parse().ok());
    Some(FileSpec { size, seed, rate })
}

fn mdtm(version: u64) -> String {
    // 2026-01-01 plus one day per version.
    let day = 1 + version % 28;
    format!("202601{day:02}000000")
}

impl FtpServer {
    pub fn start(opts: FtpOptions) -> std::io::Result<FtpServer> {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        std_listener.set_nonblocking(true)?;
        let addr = std_listener.local_addr()?;
        let state = Arc::new(State {
            opts,
            version: AtomicU64::new(0),
            log: Mutex::new(Vec::new()),
        });
        let st = state.clone();
        let (tx, mut rx) = oneshot::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("vdm-ftp".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(async move {
                    let Ok(listener) = TcpListener::from_std(std_listener) else {
                        return;
                    };
                    loop {
                        tokio::select! {
                            r = listener.accept() => {
                                if let Ok((sock, _)) = r {
                                    tokio::spawn(session(sock, st.clone()));
                                }
                            }
                            _ = &mut rx => break,
                        }
                    }
                });
            })?;
        Ok(FtpServer {
            addr,
            state,
            shutdown: Some(tx),
            thread: Some(thread),
        })
    }

    pub fn url(&self, path: &str) -> String {
        format!("ftp://{}{}", self.addr, path)
    }

    pub fn url_with_login(&self, user: &str, pass: &str, path: &str) -> String {
        format!("ftp://{user}:{pass}@{}{}", self.addr, path)
    }

    /// Change the content and modification time of every file.
    pub fn set_version(&self, v: u64) {
        self.state.version.store(v, Ordering::SeqCst);
    }

    /// Commands received so far, e.g. `REST 1048576`.
    pub fn commands(&self) -> Vec<String> {
        self.state.log.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

impl Drop for FtpServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn session(sock: TcpStream, st: Arc<State>) {
    let (r, mut w) = sock.into_split();
    let mut lines = BufReader::new(r).lines();
    if w.write_all(b"220 vdm-testserver FTP ready\r\n")
        .await
        .is_err()
    {
        return;
    }
    let mut user = String::new();
    let mut logged_in = false;
    let mut rest = 0u64;
    let mut passive: Option<TcpListener> = None;
    while let Ok(Some(line)) = lines.next_line().await {
        let (cmd, arg) = match line.split_once(' ') {
            Some((c, a)) => (c.to_ascii_uppercase(), a.trim().to_owned()),
            None => (line.trim().to_ascii_uppercase(), String::new()),
        };
        if let Ok(mut l) = st.log.lock() {
            l.push(if cmd == "PASS" {
                "PASS ***".into()
            } else {
                format!("{cmd} {arg}").trim().to_owned()
            });
        }
        let reply: String = match cmd.as_str() {
            "USER" => {
                user = arg;
                "331 Password required".into()
            }
            "PASS" => match &st.opts.credentials {
                Some((u, p)) if *u != user || *p != arg => "530 Login incorrect".into(),
                _ => {
                    logged_in = true;
                    "230 Logged in".into()
                }
            },
            "QUIT" => {
                let _ = w.write_all(b"221 Bye\r\n").await;
                return;
            }
            "SYST" => "215 UNIX Type: L8".into(),
            "FEAT" => "211-Features:\r\n SIZE\r\n MDTM\r\n REST STREAM\r\n EPSV\r\n211 End".into(),
            "AUTH" => "502 TLS not supported".into(),
            _ if !logged_in => "530 Not logged in".into(),
            "PWD" => "257 \"/\" is the current directory".into(),
            "CWD" | "TYPE" | "OPTS" | "NOOP" | "MODE" | "STRU" | "PBSZ" | "PROT" => "200 OK".into(),
            "EPSV" | "PASV" => match TcpListener::bind("127.0.0.1:0").await {
                Ok(l) => {
                    let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
                    passive = Some(l);
                    if cmd == "EPSV" {
                        format!("229 Entering Extended Passive Mode (|||{port}|)")
                    } else {
                        format!(
                            "227 Entering Passive Mode (127,0,0,1,{},{})",
                            port / 256,
                            port % 256
                        )
                    }
                }
                Err(_) => "425 Cannot open data connection".into(),
            },
            "SIZE" => match parse_name(&arg) {
                Some(f) => format!("213 {}", f.size),
                None => "550 File not found".into(),
            },
            "MDTM" => match parse_name(&arg) {
                Some(_) => format!("213 {}", mdtm(st.version.load(Ordering::SeqCst))),
                None => "550 File not found".into(),
            },
            "REST" => match arg.parse::<u64>() {
                Ok(n) => {
                    rest = n;
                    format!("350 Restarting at {n}")
                }
                Err(_) => "501 Bad offset".into(),
            },
            "RETR" => {
                let Some(f) = parse_name(&arg) else {
                    send(&mut w, "550 File not found").await;
                    continue;
                };
                let Some(listener) = passive.take() else {
                    send(&mut w, "425 Use EPSV or PASV first").await;
                    continue;
                };
                send(&mut w, "150 Opening BINARY mode data connection").await;
                let start = std::mem::take(&mut rest).min(f.size);
                let version = st.version.load(Ordering::SeqCst);
                let ok =
                    match tokio::time::timeout(Duration::from_secs(10), listener.accept()).await {
                        Ok(Ok((data, _))) => stream_file(data, &f, version, start).await,
                        _ => false,
                    };
                if ok {
                    "226 Transfer complete".into()
                } else {
                    "426 Connection closed; transfer aborted".into()
                }
            }
            "ABOR" => "226 Abort successful".into(),
            _ => "502 Command not implemented".into(),
        };
        if !send(&mut w, &reply).await {
            return;
        }
    }
}

async fn send(w: &mut tokio::net::tcp::OwnedWriteHalf, line: &str) -> bool {
    w.write_all(format!("{line}\r\n").as_bytes()).await.is_ok()
}

async fn stream_file(mut data: TcpStream, f: &FileSpec, version: u64, start: u64) -> bool {
    let mut pos = start;
    let begun = Instant::now();
    let mut sent = 0u64;
    while pos < f.size {
        let mut n = ((f.size - pos) as usize).min(64 * 1024);
        if let Some(rate) = f.rate {
            n = n.min((rate / 20).max(1) as usize);
            let due = Duration::from_secs_f64(sent as f64 / rate as f64);
            if due > begun.elapsed() {
                tokio::time::sleep(due - begun.elapsed()).await;
            }
        }
        let chunk = crate::expected_bytes(f.seed, version, pos, n);
        if data.write_all(&chunk).await.is_err() {
            return false;
        }
        pos += n as u64;
        sent += n as u64;
    }
    data.shutdown().await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_parsing() {
        let f = parse_name("/pub/file-1000-7.bin").unwrap();
        assert_eq!((f.size, f.seed, f.rate), (1000, 7, None));
        assert_eq!(parse_name("file-5-1-rate200.bin").unwrap().rate, Some(200));
        assert!(parse_name("/missing.bin").is_none());
        assert!(parse_name("/file-x-1.bin").is_none());
        assert_eq!(mdtm(0), "20260101000000");
        assert_eq!(mdtm(1), "20260102000000");
    }
}
