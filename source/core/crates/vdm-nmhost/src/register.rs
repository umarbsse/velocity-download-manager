//! Per-user registration of the native messaging host (HKCU, no admin rights).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW,
    RegQueryInfoKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};

use crate::{DEV_CHROMIUM_ID, FIREFOX_ID, HOST_NAME};

/// Browser registry locations (relative to `base`, normally `Software`).
/// Opera and Vivaldi read Google Chrome's key.
pub const CHROMIUM_KEYS: &[&str] = &[
    r"Google\Chrome\NativeMessagingHosts",
    r"Microsoft\Edge\NativeMessagingHosts",
    r"Chromium\NativeMessagingHosts",
    r"BraveSoftware\Brave-Browser\NativeMessagingHosts",
];
pub const FIREFOX_KEY: &str = r"Mozilla\NativeMessagingHosts";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set_default_value(path: &str, value: &str) -> Result<(), String> {
    let p = w(path);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated strings; `key` closed below.
    unsafe {
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            p.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("cannot create HKCU\\{path}: error {rc}"));
        }
        let v = w(value);
        let rc = RegSetValueExW(
            key,
            std::ptr::null(),
            0,
            REG_SZ,
            v.as_ptr().cast(),
            (v.len() * 2) as u32,
        );
        RegCloseKey(key);
        if rc != ERROR_SUCCESS {
            return Err(format!("cannot write HKCU\\{path}: error {rc}"));
        }
    }
    Ok(())
}

fn get_default_value(path: &str) -> Option<String> {
    let p = w(path);
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: buffer and size describe a valid writable region.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            p.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn delete_tree(path: &str) -> Result<(), String> {
    let p = w(path);
    // SAFETY: valid NUL-terminated path.
    let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, p.as_ptr()) };
    if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(format!("cannot delete HKCU\\{path}: error {rc}"))
    }
}

/// Delete `path` only if it has no subkeys and no values.
fn delete_if_empty(path: &str) -> bool {
    let p = w(path);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: open/query/close on HKCU with valid buffers.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, p.as_ptr(), 0, KEY_QUERY_VALUE, &mut key)
            != ERROR_SUCCESS
        {
            return false;
        }
        let (mut subkeys, mut values) = (0u32, 0u32);
        let rc = RegQueryInfoKeyW(
            key,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            &mut subkeys,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut values,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        RegCloseKey(key);
        rc == ERROR_SUCCESS
            && subkeys == 0
            && values == 0
            && RegDeleteKeyW(HKEY_CURRENT_USER, p.as_ptr()) == ERROR_SUCCESS
    }
}

/// After removing our entry, remove parent keys we leave empty (never `base`).
fn prune_empty_parents(base: &str, rel: &str) {
    let parts: Vec<&str> = rel.split('\\').collect();
    for n in (1..=parts.len()).rev() {
        if !delete_if_empty(&format!(r"{base}\{}", parts[..n].join("\\"))) {
            break;
        }
    }
}

pub fn manifest_dir() -> PathBuf {
    vdm_core::paths::data_dir().join("nmhost")
}

pub fn chromium_manifest(host_exe: &Path, extra_ids: &[String]) -> Value {
    let mut ids: Vec<String> = vec![DEV_CHROMIUM_ID.to_owned()];
    for id in extra_ids {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    json!({
        "name": HOST_NAME,
        "description": "Velocity Download Manager browser integration",
        "path": host_exe.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": ids.iter().map(|i| format!("chrome-extension://{i}/")).collect::<Vec<_>>(),
    })
}

pub fn firefox_manifest(host_exe: &Path) -> Value {
    json!({
        "name": HOST_NAME,
        "description": "Velocity Download Manager browser integration",
        "path": host_exe.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": [FIREFOX_ID],
    })
}

/// Chromium IDs allowed by the registered manifest (development ID included).
pub fn registered_chromium_ids() -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(manifest_dir().join("chromium.json")) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    v["allowed_origins"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|o| {
                    o.as_str()?
                        .strip_prefix("chrome-extension://")
                        .map(|s| s.trim_end_matches('/').to_owned())
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Name of a browser key in `status` and `--only`, e.g. `Google\\Chrome`.
fn key_name(k: &str) -> String {
    k.split('\\').take(2).collect::<Vec<_>>().join("\\")
}

/// The keys named in `only` (all when empty).
fn selected(only: &[String]) -> Result<Vec<&'static str>, String> {
    let all: Vec<&'static str> = CHROMIUM_KEYS.iter().copied().chain([FIREFOX_KEY]).collect();
    if let Some(bad) = only
        .iter()
        .find(|o| !all.iter().any(|k| key_name(k) == **o))
    {
        return Err(format!("unknown browser: {bad}"));
    }
    Ok(all
        .into_iter()
        .filter(|k| only.is_empty() || only.contains(&key_name(k)))
        .collect())
}

/// Write manifests and registry entries for the browsers in `only` (all when
/// empty). `host_exe` is the (possibly wrapper) program browsers should start.
pub fn register(
    base: &str,
    host_exe: &Path,
    extra_ids: &[String],
    only: &[String],
) -> Result<Vec<String>, String> {
    let keys = selected(only)?;
    let valid = |id: &String| id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b));
    if let Some(bad) = extra_ids.iter().find(|i| !valid(i)) {
        return Err(format!("not a Chromium extension ID: {bad}"));
    }
    let dir = manifest_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let chromium = dir.join("chromium.json");
    let firefox = dir.join("firefox.json");
    let pretty = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_default();
    std::fs::write(&chromium, pretty(&chromium_manifest(host_exe, extra_ids)))
        .map_err(|e| e.to_string())?;
    std::fs::write(&firefox, pretty(&firefox_manifest(host_exe))).map_err(|e| e.to_string())?;
    let mut done = Vec::new();
    for k in keys {
        let path = format!(r"{base}\{k}\{HOST_NAME}");
        let manifest = if k == FIREFOX_KEY {
            &firefox
        } else {
            &chromium
        };
        set_default_value(&path, &manifest.to_string_lossy())?;
        done.push(path);
    }
    Ok(done)
}

/// Remove the entries of the browsers in `only` (all, with the manifests, when empty).
pub fn unregister(base: &str, only: &[String]) -> Result<(), String> {
    for k in selected(only)? {
        delete_tree(&format!(r"{base}\{k}\{HOST_NAME}"))?;
        prune_empty_parents(base, k);
    }
    if !only.is_empty() {
        return Ok(());
    }
    let dir = manifest_dir();
    let _ = std::fs::remove_file(dir.join("chromium.json"));
    let _ = std::fs::remove_file(dir.join("firefox.json"));
    Ok(())
}

/// Which browser keys point at our manifests.
pub fn status(base: &str) -> Value {
    let dir = manifest_dir();
    let mut out = serde_json::Map::new();
    for k in CHROMIUM_KEYS.iter().chain(std::iter::once(&FIREFOX_KEY)) {
        let v = get_default_value(&format!(r"{base}\{k}\{HOST_NAME}"));
        let ok = v
            .as_deref()
            .is_some_and(|p| Path::new(p).starts_with(&dir) && Path::new(p).exists());
        out.insert(key_name(k), json!(ok));
    }
    Value::Object(out)
}
