//! Blocking client for vdmcore's named pipe (one request at a time).

use std::fs::{File, OpenOptions};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::CoreApi;

const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

pub struct CoreClient {
    pipe: File,
    next_id: u64,
    version: Option<String>,
}

fn core_exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("VDM_CORE_PATH") {
        return Some(PathBuf::from(p));
    }
    let p = std::env::current_exe().ok()?.parent()?.join("vdmcore.exe");
    p.exists().then_some(p)
}

/// Start vdmcore outside the browser's job object if possible, so closing the
/// browser does not stop downloads.
fn start_core() -> Result<(), String> {
    let exe = core_exe().ok_or("vdmcore.exe not found next to the browser bridge")?;
    let try_spawn = |flags: u32| {
        std::process::Command::new(&exe)
            .arg("--background")
            .creation_flags(flags)
            .spawn()
    };
    try_spawn(CREATE_BREAKAWAY_FROM_JOB | DETACHED_PROCESS)
        .or_else(|_| try_spawn(DETACHED_PROCESS))
        .map(|_| ())
        .map_err(|e| format!("could not start the Velocity service: {e}"))
}

impl CoreClient {
    pub fn connect() -> Result<CoreClient, String> {
        let name = vdm_core::paths::pipe_name().map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut started = false;
        loop {
            match OpenOptions::new().read(true).write(true).open(&name) {
                Ok(pipe) => {
                    let mut c = CoreClient {
                        pipe,
                        next_id: 1,
                        version: None,
                    };
                    match c.hello() {
                        Ok(()) => return Ok(c),
                        // A crashed core can leave a stale token for a moment.
                        Err(e) if e == "invalid token" && Instant::now() < deadline => {}
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => {
                    let missing = e.kind() == std::io::ErrorKind::NotFound;
                    if missing && !started {
                        start_core()?;
                        started = true;
                    }
                    // ERROR_PIPE_BUSY (231): all instances busy, retry shortly.
                    if !missing && e.raw_os_error() != Some(231) {
                        return Err(format!("cannot connect to the Velocity service: {e}"));
                    }
                }
            }
            if Instant::now() > deadline {
                return Err("the Velocity service did not respond".into());
            }
            std::thread::sleep(Duration::from_millis(150));
        }
    }

    fn hello(&mut self) -> Result<(), String> {
        let token = std::fs::read_to_string(vdm_core::paths::token_path()).unwrap_or_default();
        let r = self.call(json!({"type": "hello", "token": token.trim(), "client": "nmhost", "protocol": vdm_proto::PROTOCOL_VERSION}))?;
        self.version = r.get("version").and_then(Value::as_str).map(str::to_owned);
        Ok(())
    }
}

impl CoreApi for CoreClient {
    fn call(&mut self, mut body: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        body["id"] = json!(id);
        let bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        vdm_proto::write_frame(&mut self.pipe, &bytes)
            .map_err(|e| format!("service connection failed: {e}"))?;
        loop {
            let frame = vdm_proto::read_frame(&mut self.pipe)
                .map_err(|e| format!("service connection failed: {e}"))?
                .ok_or("the Velocity service closed the connection")?;
            let v: Value = serde_json::from_slice(&frame).map_err(|e| e.to_string())?;
            if v["type"] == "response" && v["id"] == id {
                return if v["ok"] == true {
                    Ok(v.get("result").cloned().unwrap_or(Value::Null))
                } else {
                    Err(v["error"].as_str().unwrap_or("error").to_owned())
                };
            }
        }
    }

    fn version(&self) -> Option<String> {
        self.version.clone()
    }
}
