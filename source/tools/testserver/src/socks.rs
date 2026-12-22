//! Minimal SOCKS5 proxy for tests (CONNECT only, optional user/password).
//!
//! Domain names are resolved by the proxy (as with `socks5h://`); `map` lets a
//! test send made-up names like `files.test` to a local server.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

pub struct Socks5Server {
    addr: SocketAddr,
    log: Arc<Mutex<Vec<String>>>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Config {
    credentials: Option<(String, String)>,
    map: HashMap<String, SocketAddr>,
}

impl Socks5Server {
    pub fn start(
        credentials: Option<(String, String)>,
        map: HashMap<String, SocketAddr>,
    ) -> std::io::Result<Socks5Server> {
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        std_listener.set_nonblocking(true)?;
        let addr = std_listener.local_addr()?;
        let log = Arc::new(Mutex::new(Vec::new()));
        let cfg = Arc::new(Config { credentials, map });
        let (tx, mut rx) = oneshot::channel::<()>();
        let l2 = log.clone();
        let thread = std::thread::Builder::new()
            .name("vdm-socks".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else { return };
                loop {
                    tokio::select! {
                        r = listener.accept() => {
                            if let Ok((sock, _)) = r {
                                let (cfg, log) = (cfg.clone(), l2.clone());
                                tokio::spawn(async move { let _ = session(sock, cfg, log).await; });
                            }
                        }
                        _ = &mut rx => break,
                    }
                }
            });
            })?;
        Ok(Socks5Server {
            addr,
            log,
            shutdown: Some(tx),
            thread: Some(thread),
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// `host:port` targets requested through the proxy.
    pub fn targets(&self) -> Vec<String> {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }
}

impl Drop for Socks5Server {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

async fn session(
    mut c: TcpStream,
    cfg: Arc<Config>,
    log: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
    let mut hdr = [0u8; 2];
    c.read_exact(&mut hdr).await?;
    if hdr[0] != 5 {
        return Ok(());
    }
    let mut methods = vec![0u8; hdr[1] as usize];
    c.read_exact(&mut methods).await?;
    let want = if cfg.credentials.is_some() { 2 } else { 0 };
    if !methods.contains(&want) {
        c.write_all(&[5, 0xFF]).await?;
        return Ok(());
    }
    c.write_all(&[5, want]).await?;
    if let Some((u, p)) = &cfg.credentials {
        let mut v = [0u8; 2];
        c.read_exact(&mut v).await?;
        let mut user = vec![0u8; v[1] as usize];
        c.read_exact(&mut user).await?;
        let mut plen = [0u8; 1];
        c.read_exact(&mut plen).await?;
        let mut pass = vec![0u8; plen[0] as usize];
        c.read_exact(&mut pass).await?;
        let ok = user == u.as_bytes() && pass == p.as_bytes();
        c.write_all(&[1, if ok { 0 } else { 1 }]).await?;
        if !ok {
            return Ok(());
        }
    }
    let mut req = [0u8; 4];
    c.read_exact(&mut req).await?;
    if req[1] != 1 {
        c.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Ok(());
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            c.read_exact(&mut len).await?;
            let mut name = vec![0u8; len[0] as usize];
            c.read_exact(&mut name).await?;
            String::from_utf8_lossy(&name).into_owned()
        }
        4 => {
            let mut a = [0u8; 16];
            c.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => return Ok(()),
    };
    let mut port = [0u8; 2];
    c.read_exact(&mut port).await?;
    let port = u16::from_be_bytes(port);
    if let Ok(mut l) = log.lock() {
        l.push(format!("{host}:{port}"));
    }
    let target = match cfg.map.get(&host) {
        Some(a) => TcpStream::connect(a).await,
        None => TcpStream::connect((host.as_str(), port)).await,
    };
    let Ok(mut t) = target else {
        c.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Ok(());
    };
    c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    let _ = tokio::io::copy_bidirectional(&mut c, &mut t).await;
    Ok(())
}
