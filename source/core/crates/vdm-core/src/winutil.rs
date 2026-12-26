//! Small Win32 helpers used by vdmcore.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows_sys::core::PWSTR;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_FILE_NOT_FOUND, HANDLE};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Downloads, SHFileOperationW, SHGetKnownFolderPath, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
};

pub fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wstr(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// # Safety
/// `p` must point to a NUL-terminated UTF-16 string.
unsafe fn from_pwstr(p: *const u16) -> OsString {
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    OsString::from_wide(std::slice::from_raw_parts(p, len))
}

/// String SID of the user running this process (e.g. `S-1-5-21-…`).
pub fn current_user_sid() -> io::Result<String> {
    // SAFETY: standard token query sequence; buffers sized by the first call.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
        CloseHandle(token);
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: PWSTR = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            return Err(io::Error::last_os_error());
        }
        let out = from_pwstr(s).to_string_lossy().into_owned();
        LocalFree(s.cast());
        Ok(out)
    }
}

/// The user's Downloads folder.
pub fn downloads_folder() -> PathBuf {
    // SAFETY: SHGetKnownFolderPath allocates the string; freed with CoTaskMemFree.
    unsafe {
        let mut p: PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut p) == 0
            && !p.is_null()
        {
            let s = from_pwstr(p);
            CoTaskMemFree(p.cast());
            return PathBuf::from(s);
        }
    }
    std::env::var_os("USERPROFILE")
        .map(|h| PathBuf::from(h).join("Downloads"))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Move a file to the Recycle Bin (no UI).
pub fn recycle(path: &Path) -> io::Result<()> {
    let mut from = wide(path.as_os_str());
    from.push(0); // double NUL terminated list
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `op` is fully initialised; `from` outlives the call.
    let rc = unsafe { SHFileOperationW(&mut op) };
    if rc == 0 && op.fAnyOperationsAborted == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "SHFileOperation failed with code {rc}"
        )))
    }
}

/// Delete a file without the Recycle Bin. Like in Explorer, "read-only" does not protect it.
pub fn delete_for_good(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let old = std::fs::metadata(path)?.permissions();
            if !old.readonly() {
                return Err(e);
            }
            let mut writable = old.clone();
            #[allow(clippy::permissions_set_readonly_false)] // Windows: only the attribute
            writable.set_readonly(false);
            std::fs::set_permissions(path, writable)?;
            std::fs::remove_file(path).inspect_err(|_| {
                let _ = std::fs::set_permissions(path, old);
            })
        }
        r => r,
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn open_run_key(access: u32) -> io::Result<HKEY> {
    let path = wstr(RUN_KEY);
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated key path.
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, access, &mut key) };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    Ok(key)
}

/// Add or remove a per-user "run at sign-in" entry. No admin rights needed.
pub fn set_autostart(name: &str, command: Option<&str>) -> io::Result<()> {
    let key = open_run_key(KEY_SET_VALUE)?;
    let n = wstr(name);
    // SAFETY: `key` is open; buffers are NUL-terminated UTF-16.
    let rc = unsafe {
        match command {
            Some(cmd) => {
                let v = wstr(cmd);
                RegSetValueExW(
                    key,
                    n.as_ptr(),
                    0,
                    REG_SZ,
                    v.as_ptr().cast(),
                    (v.len() * 2) as u32,
                )
            }
            None => RegDeleteValueW(key, n.as_ptr()),
        }
    };
    // SAFETY: closing the key opened above.
    unsafe { RegCloseKey(key) };
    match rc {
        0 => Ok(()),
        e if command.is_none() && e == ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

/// Keep the computer from sleeping while `on` (call from one long-lived thread).
pub fn keep_awake(on: bool) {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
    };
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: only changes this thread's execution state.
    unsafe { SetThreadExecutionState(flags) };
}

pub fn autostart_enabled(name: &str) -> bool {
    let Ok(key) = open_run_key(KEY_QUERY_VALUE) else {
        return false;
    };
    let n = wstr(name);
    // SAFETY: query value existence only.
    let rc = unsafe {
        RegQueryValueExW(
            key,
            n.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    // SAFETY: closing the key opened above.
    unsafe { RegCloseKey(key) };
    rc == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sid_and_downloads_folder() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert!(downloads_folder().is_absolute());
    }

    #[test]
    fn recycle_moves_file_away() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("to-recycle.txt");
        std::fs::write(&f, b"x").unwrap();
        recycle(&f).unwrap();
        assert!(!f.exists());
    }

    #[test]
    fn delete_for_good_also_deletes_read_only_files() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("read-only.txt");
        std::fs::write(&f, b"x").unwrap();
        let mut p = std::fs::metadata(&f).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&f, p).unwrap();
        delete_for_good(&f).unwrap();
        assert!(!f.exists());
        assert!(delete_for_good(&f).is_err(), "nothing there");
        assert!(delete_for_good(d.path()).is_err(), "never a folder");
        assert!(d.path().exists());
    }

    #[test]
    fn autostart_round_trip() {
        let name = "VelocityDM-test-autostart";
        set_autostart(name, Some("\"C:\\nothing.exe\" --background")).unwrap();
        assert!(autostart_enabled(name));
        set_autostart(name, None).unwrap();
        assert!(!autostart_enabled(name));
        set_autostart(name, None).unwrap(); // removing twice is fine
    }
}
