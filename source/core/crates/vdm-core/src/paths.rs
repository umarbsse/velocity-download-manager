//! Locations of vdmcore's files. All overridable by environment variables so
//! tests can run isolated instances.

use std::path::PathBuf;

/// `VDM_DATA_DIR`, else `%LOCALAPPDATA%\Velocity`.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("VDM_DATA_DIR") {
        return PathBuf::from(d);
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Velocity")
}

pub fn db_path() -> PathBuf {
    data_dir().join("velocity.db")
}

/// File holding the IPC token for this session (rewritten at each start).
pub fn token_path() -> PathBuf {
    data_dir().join("ipc.token")
}

pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}

/// `VDM_PIPE_NAME`, else `\\.\pipe\vdm-<user SID>`.
pub fn pipe_name() -> std::io::Result<String> {
    if let Ok(n) = std::env::var("VDM_PIPE_NAME") {
        // Accept both `\\.\pipe\name` and a bare `name`.
        return Ok(if n.starts_with(r"\\.\pipe\") {
            n
        } else {
            format!(r"\\.\pipe\{n}")
        });
    }
    Ok(format!(
        r"\\.\pipe\vdm-{}",
        crate::winutil::current_user_sid()?
    ))
}

/// The desktop UI next to this executable, or `VDM_UI_PATH`.
pub fn ui_exe() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("VDM_UI_PATH") {
        return Some(PathBuf::from(p));
    }
    let p = std::env::current_exe().ok()?.parent()?.join("Velocity.exe");
    p.exists().then_some(p)
}
