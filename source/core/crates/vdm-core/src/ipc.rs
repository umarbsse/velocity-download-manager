//! Named-pipe IPC server.
//!
//! Security:
//! - The pipe's DACL grants access only to the current user's SID
//!   (`D:P(A;;GA;;;<SID>)`), and remote (network) clients are rejected.
//! - The first message must be `hello` with the session token from the token
//!   file (compared in constant time) and a matching protocol version.
//! - Client frames are limited to 1 MB.

use std::ffi::c_void;
use std::io;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc, watch};
use vdm_proto::{Request, RequestBody, Response, ServerMessage, PROTOCOL_VERSION};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

use crate::manager::{FileFate, Manager};

/// Largest frame accepted from a client.
pub const MAX_CLIENT_FRAME: usize = 1024 * 1024;

/// Security attributes restricting the pipe to the current user.
pub struct PipeSecurity {
    sd: PSECURITY_DESCRIPTOR,
    sa: SECURITY_ATTRIBUTES,
}

// SAFETY: the descriptor is immutable after creation and freed only in Drop.
unsafe impl Send for PipeSecurity {}
unsafe impl Sync for PipeSecurity {}

impl PipeSecurity {
    pub fn current_user_only() -> io::Result<PipeSecurity> {
        let sid = crate::winutil::current_user_sid()?;
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: NUL-terminated SDDL; `sd` receives a LocalAlloc'd descriptor.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        Ok(PipeSecurity { sd, sa })
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(self.sd) };
    }
}

/// Create one pipe instance. `first` fails with ERROR_ACCESS_DENIED (5) if
/// another vdmcore already owns the name: that is the single-instance check.
/// Must be called inside a Tokio runtime.
pub fn create_server(name: &str, first: bool, sec: &PipeSecurity) -> io::Result<NamedPipeServer> {
    let mut opts = ServerOptions::new();
    opts.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `sec.sa` is a valid SECURITY_ATTRIBUTES for the duration of the call.
    unsafe {
        opts.create_with_security_attributes_raw(
            name,
            &sec.sa as *const SECURITY_ATTRIBUTES as *mut c_void,
        )
    }
}

pub fn is_already_running(e: &io::Error) -> bool {
    e.raw_os_error() == Some(5)
}

/// 32 random bytes as hex.
pub fn new_token() -> io::Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub async fn read_frame<R: AsyncRead + Unpin>(
    r: &mut R,
    max: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    match r.read_exact(&mut header).await {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(header) as usize;
    if len > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame of {len} bytes exceeds {max}"),
        ));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(Some(buf))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, payload: &[u8]) -> io::Result<()> {
    if payload.len() > vdm_proto::MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    w.write_all(&(payload.len() as u32).to_le_bytes()).await?;
    w.write_all(payload).await?;
    w.flush().await
}

/// Ask a running vdmcore (this user's) to stop, saving download progress.
/// `Ok(false)`: none was running. Used by `vdmcore --shutdown` (installer).
pub fn request_shutdown(pipe: &str, token: &str) -> io::Result<bool> {
    use std::io::{Read, Write};
    let mut f = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(pipe)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut call = |v: serde_json::Value| -> io::Result<serde_json::Value> {
        let body = serde_json::to_vec(&v).map_err(io::Error::other)?;
        f.write_all(&(body.len() as u32).to_le_bytes())?;
        f.write_all(&body)?;
        let mut len = [0u8; 4];
        f.read_exact(&mut len)?;
        let n = u32::from_le_bytes(len) as usize;
        if n > MAX_CLIENT_FRAME {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "reply too large",
            ));
        }
        let mut buf = vec![0u8; n];
        f.read_exact(&mut buf)?;
        serde_json::from_slice(&buf).map_err(io::Error::other)
    };
    let hello = call(serde_json::json!({"id": 1, "type": "hello", "token": token,
        "client": "shutdown", "protocol": PROTOCOL_VERSION}))?;
    if hello["ok"] != true {
        return Err(io::Error::other(format!(
            "not accepted: {}",
            hello["error"]
        )));
    }
    call(serde_json::json!({"id": 2, "type": "shutdown"}))?;
    Ok(true)
}

/// Accept clients until `shutdown` becomes true.
pub async fn serve(
    first: NamedPipeServer,
    name: String,
    sec: Arc<PipeSecurity>,
    token: Arc<String>,
    manager: Arc<Manager>,
    shutdown_tx: watch::Sender<bool>,
) -> io::Result<()> {
    let mut shutdown_rx = shutdown_tx.subscribe();
    let mut server = first;
    loop {
        tokio::select! {
            res = server.connect() => {
                res?;
                let client = server;
                server = create_server(&name, false, &sec)?;
                tokio::spawn(handle_client(client, token.clone(), manager.clone(), shutdown_tx.clone()));
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() { break; }
            }
        }
    }
    Ok(())
}

async fn handle_client(
    pipe: NamedPipeServer,
    token: Arc<String>,
    manager: Arc<Manager>,
    shutdown: watch::Sender<bool>,
) {
    let (mut rd, mut wr) = tokio::io::split(pipe);
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMessage>();
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            let Ok(bytes) = serde_json::to_vec(&m) else {
                continue;
            };
            if write_frame(&mut wr, &bytes).await.is_err() {
                break;
            }
        }
    });
    let respond = |tx: &mpsc::UnboundedSender<ServerMessage>, r: Response| {
        let _ = tx.send(ServerMessage::Response(r));
    };

    // Authentication.
    let mut client_name = String::new();
    let authed = match read_frame(&mut rd, MAX_CLIENT_FRAME).await {
        Ok(Some(f)) => match serde_json::from_slice::<Request>(&f) {
            Ok(Request {
                id,
                body:
                    RequestBody::Hello {
                        token: t,
                        protocol,
                        client,
                    },
            }) => {
                client_name = client;
                if !ct_eq(t.as_bytes(), token.as_bytes()) {
                    respond(&tx, Response::err(id, "invalid token"));
                    false
                } else if protocol != PROTOCOL_VERSION {
                    respond(
                        &tx,
                        Response::err(
                            id,
                            format!("protocol {protocol} not supported (need {PROTOCOL_VERSION})"),
                        ),
                    );
                    false
                } else {
                    respond(
                        &tx,
                        Response::ok(
                            id,
                            serde_json::json!({ "version": env!("CARGO_PKG_VERSION"), "protocol": PROTOCOL_VERSION }),
                        ),
                    );
                    true
                }
            }
            Ok(r) => {
                respond(&tx, Response::err(r.id, "hello required"));
                false
            }
            Err(_) => {
                respond(&tx, Response::err(0, "hello required"));
                false
            }
        },
        _ => false,
    };

    let mut is_ui_subscriber = false;
    if authed {
        loop {
            let frame = match read_frame(&mut rd, MAX_CLIENT_FRAME).await {
                Ok(Some(f)) => f,
                _ => break, // EOF, I/O error or oversized frame: drop the client
            };
            let req = match serde_json::from_slice::<Request>(&frame) {
                Ok(r) => r,
                Err(e) => {
                    let id = serde_json::from_slice::<serde_json::Value>(&frame)
                        .ok()
                        .and_then(|v| v.get("id")?.as_u64())
                        .unwrap_or(0);
                    respond(&tx, Response::err(id, format!("invalid request: {e}")));
                    continue;
                }
            };
            match req.body {
                RequestBody::Hello { .. } => {
                    respond(&tx, Response::err(req.id, "already authenticated"))
                }
                RequestBody::Subscribe => {
                    if client_name == "ui" && !is_ui_subscriber {
                        is_ui_subscriber = true;
                        manager.ui_attached();
                    }
                    let mut events = manager.subscribe();
                    let etx = tx.clone();
                    tokio::spawn(async move {
                        while let Some(e) = events.recv().await {
                            if etx.send(ServerMessage::Event(e)).is_err() {
                                break;
                            }
                        }
                    });
                    respond(&tx, Response::ok(req.id, serde_json::Value::Null));
                }
                RequestBody::Shutdown => {
                    respond(&tx, Response::ok(req.id, serde_json::Value::Null));
                    let _ = shutdown.send(true);
                }
                RequestBody::UpdateInstall => {
                    let m = manager.clone();
                    let r = tokio::task::spawn_blocking(move || m.updater().install(&m))
                        .await
                        .unwrap_or_else(|e| Err(format!("internal error: {e}")));
                    match r {
                        Ok(mut child) => {
                            respond(&tx, Response::ok(req.id, serde_json::Value::Null));
                            // The installer closes vdmcore when it replaces its files.
                            // Exit now only if it finished without doing so; stay when
                            // the user refused it.
                            let (m, shutdown) = (manager.clone(), shutdown.clone());
                            tokio::task::spawn_blocking(move || match child.wait() {
                                Ok(s) if s.success() => {
                                    let _ = shutdown.send(true);
                                }
                                r => m
                                    .updater()
                                    .install_failed(&m, r.ok().and_then(|s| s.code())),
                            });
                        }
                        Err(e) => respond(&tx, Response::err(req.id, e)),
                    }
                }
                body => {
                    let m = manager.clone();
                    let id = req.id;
                    let r = tokio::task::spawn_blocking(move || dispatch(&m, id, body))
                        .await
                        .unwrap_or_else(|e| Response::err(id, format!("internal error: {e}")));
                    respond(&tx, r);
                }
            }
        }
    }
    if is_ui_subscriber {
        manager.ui_detached();
    }
    drop(tx);
    let _ = writer.await;
}

/// Handle a request that may block (store access, waiting on downloads).
pub fn dispatch(m: &Manager, id: u64, body: RequestBody) -> Response {
    let unit = serde_json::Value::Null;
    match body {
        RequestBody::List => match m.list() {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::Detail { download_id } => match m.detail(download_id) {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::Add(a) => match m.add(a) {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::Pause { ids } => {
            m.pause(&ids);
            Response::ok(id, unit)
        }
        RequestBody::Resume { ids } => {
            m.resume(&ids);
            Response::ok(id, unit)
        }
        RequestBody::PauseAll => {
            m.pause_all();
            Response::ok(id, unit)
        }
        RequestBody::ResumeAll => {
            m.resume_all();
            Response::ok(id, unit)
        }
        RequestBody::Remove {
            ids,
            delete_files,
            permanent,
        } => match m.remove(&ids, FileFate::new(delete_files, permanent)) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::Restart { download_id } => match m.restart(download_id) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::MoveDownload {
            download_id,
            dest_dir,
            file_name,
        } => match m.move_download(download_id, dest_dir, file_name) {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::RefreshUrl { download_id, url } => match m.refresh_url(download_id, url) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::CaptureRefresh { download_id } => match m.capture_refresh(download_id) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GetSettings => Response::ok(id, m.settings()),
        RequestBody::SetSettings { settings } => match m.set_settings(*settings) {
            Ok(s) => Response::ok(id, s),
            Err(e) => Response::err(id, e),
        },
        RequestBody::BrowserAdd { add, ask } => match m.browser_add(add, ask) {
            Ok(Some(info)) => {
                Response::ok(id, serde_json::json!({ "started": true, "download": info }))
            }
            Ok(None) => Response::ok(
                id,
                serde_json::json!({ "started": false, "awaiting_confirmation": true }),
            ),
            Err(e) => Response::err(id, e),
        },
        RequestBody::MediaProbe { add } => match m.media_probe(add) {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GetBrowserConfig => {
            // Browser settings plus the one media option the extension needs.
            let mut v = serde_json::to_value(m.browser_settings()).unwrap_or_default();
            let media = m.settings().media;
            v["show_media_panel"] = serde_json::Value::Bool(media.show_panel);
            v["media_min_kb"] = serde_json::json!(media.panel_min_kb);
            v["media_audio_entries"] = serde_json::Value::Bool(media.panel_audio);
            v["media_types"] = serde_json::json!(media.panel_types);
            v["media_hidden"] = serde_json::json!(media.panel_hidden);
            Response::ok(id, v)
        }
        RequestBody::TakePendingAdds => Response::ok(id, m.take_pending()),
        RequestBody::ProbeUrl { add } => match m.probe_url(add) {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::SetDescription {
            download_id,
            description,
        } => match m.set_description(download_id, description) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::SetAfter { download_id, after } => match m.set_after(download_id, after) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::DialupEntries => match crate::dialup::entries() {
            Ok(v) => Response::ok(id, v),
            Err(e) => Response::err(id, e),
        },
        RequestBody::SetSpeedLimit {
            download_id,
            bytes_per_sec,
        } => match m.set_speed_limit(download_id, bytes_per_sec) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::SetSecret {
            kind,
            key,
            username,
            password,
        } => match m.set_secret(&kind, &key, &username, &password) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::ListSecrets => Response::ok(id, m.list_secrets()),
        RequestBody::StartQueue { queue_id } => match m.start_queue(&queue_id) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::StopQueue { queue_id } => {
            m.stop_queue(&queue_id);
            Response::ok(id, unit)
        }
        RequestBody::MoveToQueue { ids, queue_id } => match m.move_to_queue(&ids, &queue_id) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::Reorder { ids, before } => match m.reorder(&ids, before) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::QueueStatus => Response::ok(id, m.queue_statuses()),
        RequestBody::GrabberList => Response::ok(id, m.grabber().list()),
        RequestBody::GrabberSave { project } => match m.grabber().save(m, project) {
            Ok(p) => Response::ok(id, p),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GrabberDelete { project_id } => match m.grabber().delete(m, project_id) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GrabberStart {
            project_id,
            download_all,
        } => match m.grabber().start(m, project_id, download_all) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GrabberStop { project_id } => match m.grabber().stop(project_id) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GrabberSignIn {
            project_id,
            cookies,
        } => match m.grabber().sign_in(project_id, cookies) {
            Ok(()) => Response::ok(id, unit),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GrabberResults { project_id } => match m.grabber().results(project_id) {
            Ok(r) => Response::ok(id, r),
            Err(e) => Response::err(id, e),
        },
        RequestBody::GrabberDownload { project_id, urls } => {
            match m.grabber().download(m, project_id, &urls) {
                Ok(n) => Response::ok(id, n),
                Err(e) => Response::err(id, e),
            }
        }
        RequestBody::YtdlpStatus => {
            Response::ok(id, crate::ytdlp::status(&m.settings().media.ytdlp_path))
        }
        RequestBody::YtdlpUpdate => {
            let path = m.settings().media.ytdlp_path;
            match crate::ytdlp::find(&path)
                .ok_or_else(|| "yt-dlp was not found".to_string())
                .and_then(|exe| crate::ytdlp::update(&exe))
            {
                Ok(_) => {
                    m.clear_site_cache();
                    Response::ok(id, crate::ytdlp::status(&path))
                }
                Err(e) => Response::err(id, e),
            }
        }
        RequestBody::UpdateStatus => Response::ok(id, m.updater().status()),
        RequestBody::UpdateCheck => Response::ok(id, m.updater().check(m)),
        RequestBody::UpdateDownload => match m.self_arc() {
            Some(arc) => match m.updater().download(&arc) {
                Ok(s) => Response::ok(id, s),
                Err(e) => Response::err(id, e),
            },
            None => Response::err(id, "shutting down"),
        },
        RequestBody::ShowUi => {
            m.show_ui();
            Response::ok(id, unit)
        }
        RequestBody::Hello { .. }
        | RequestBody::Subscribe
        | RequestBody::Shutdown
        | RequestBody::UpdateInstall => Response::err(id, "not allowed here"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_compare() {
        let a = new_token().unwrap();
        let b = new_token().unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(ct_eq(a.as_bytes(), a.as_bytes()));
        assert!(!ct_eq(a.as_bytes(), b.as_bytes()));
        assert!(!ct_eq(b"abc", b"ab"));
    }
}
