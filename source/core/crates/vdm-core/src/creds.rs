//! Passwords in Windows Credential Manager (generic credentials, per user).
//! Nothing secret is ever written to the settings database or logs.

use std::io;

use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW, CREDENTIALW,
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};

/// All Velocity credentials start with this prefix.
pub const PREFIX: &str = "VelocityDM/";

pub fn proxy_target() -> String {
    format!("{PREFIX}proxy")
}

pub fn dialup_target() -> String {
    format!("{PREFIX}dialup")
}

pub fn site_target(host: &str) -> String {
    format!("{PREFIX}site/{}", host.trim().to_ascii_lowercase())
}

pub fn download_target(id: i64) -> String {
    format!("{PREFIX}download/{id}")
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// # Safety
/// `p` is null or a NUL-terminated UTF-16 string.
unsafe fn from_w(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub fn write(target: &str, username: &str, password: &str) -> io::Result<()> {
    let t = w(target);
    let u = w(username);
    let blob: Vec<u16> = password.encode_utf16().collect();
    let cred = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: t.as_ptr() as *mut u16,
        Comment: std::ptr::null_mut(),
        LastWritten: FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        },
        CredentialBlobSize: (blob.len() * 2) as u32,
        CredentialBlob: blob.as_ptr() as *mut u8,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: std::ptr::null_mut(),
        UserName: u.as_ptr() as *mut u16,
    };
    // SAFETY: all pointers are valid for the duration of the call.
    if unsafe { CredWriteW(&cred, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `(username, password)` or `None` if not stored.
pub fn read(target: &str) -> Option<(String, String)> {
    let t = w(target);
    let mut p: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: CredReadW allocates `p`, freed with CredFree.
    unsafe {
        if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 {
            return None;
        }
        let c = &*p;
        let user = from_w(c.UserName);
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        let pass = String::from_utf16_lossy(&units);
        CredFree(p.cast());
        Some((user, pass))
    }
}

pub fn delete(target: &str) -> io::Result<()> {
    let t = w(target);
    // SAFETY: valid NUL-terminated target.
    if unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            return Ok(());
        }
        return Err(e);
    }
    Ok(())
}

/// Target names of all stored Velocity credentials.
pub fn list() -> Vec<String> {
    let filter = w(&format!("{PREFIX}*"));
    let mut count = 0u32;
    let mut arr: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: CredEnumerateW allocates `arr`, freed with CredFree.
    unsafe {
        if CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut arr) == 0 {
            return Vec::new();
        }
        let out = (0..count as usize)
            .map(|i| from_w((**arr.add(i)).TargetName))
            .collect();
        CredFree(arr.cast());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_read_list_delete() {
        let target = format!("{PREFIX}test/{}", std::process::id());
        write(&target, "alice", "pä55 wörd").unwrap();
        assert_eq!(read(&target), Some(("alice".into(), "pä55 wörd".into())));
        assert!(list().contains(&target));
        write(&target, "alice", "new").unwrap();
        assert_eq!(read(&target).unwrap().1, "new");
        delete(&target).unwrap();
        assert_eq!(read(&target), None);
        delete(&target).unwrap(); // deleting twice is fine
    }

    #[test]
    fn target_names() {
        assert_eq!(site_target(" Example.COM "), "VelocityDM/site/example.com");
        assert_eq!(download_target(7), "VelocityDM/download/7");
    }
}
