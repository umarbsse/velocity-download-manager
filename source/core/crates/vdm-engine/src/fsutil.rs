//! Windows file-system helpers.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, MoveFileExW, MOVEFILE_COPY_ALLOWED, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
use windows_sys::Win32::System::IO::DeviceIoControl;

fn wide(p: &OsStr) -> Vec<u16> {
    p.encode_wide().chain(std::iter::once(0)).collect()
}

/// Mark a file sparse so `set_len` on a large file does not force NTFS to
/// zero-fill gaps when segments are written out of order. Returns `Ok(false)`
/// on file systems without sparse support (FAT32/exFAT).
pub fn set_sparse(f: &File) -> io::Result<bool> {
    let mut returned = 0u32;
    // SAFETY: valid file handle owned by `f`; no in/out buffers.
    let ok = unsafe {
        DeviceIoControl(
            f.as_raw_handle() as HANDLE,
            FSCTL_SET_SPARSE,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        Ok(true)
    } else {
        let e = io::Error::last_os_error();
        // ERROR_INVALID_FUNCTION (1) / ERROR_NOT_SUPPORTED (50): FS has no sparse files.
        if matches!(e.raw_os_error(), Some(1 | 50)) {
            Ok(false)
        } else {
            Err(e)
        }
    }
}

/// Bytes available to the current user on the volume containing `dir`.
pub fn free_space(dir: &Path) -> io::Result<u64> {
    let w = wide(dir.as_os_str());
    let mut avail = 0u64;
    // SAFETY: `w` is NUL-terminated; out pointers are valid.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            w.as_ptr(),
            &mut avail,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        Ok(avail)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Move `from` to `to` without ever replacing an existing file. Works across
/// volumes (copy + delete, write-through).
pub fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: both NUL-terminated.
    let ok = unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Move `from` over `to`, replacing it (used when synchronizing a changed file).
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    let (a, b) = (wide(from.as_os_str()), wide(to.as_os_str()));
    // SAFETY: both NUL-terminated.
    let ok = unsafe {
        MoveFileExW(
            a.as_ptr(),
            b.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn is_exists_error(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::AlreadyExists
        || matches!(e.raw_os_error(), Some(c) if c == ERROR_ALREADY_EXISTS as i32 || c == ERROR_FILE_EXISTS as i32)
}

/// `name.ext` → `name (n).ext` for n = 2, 3, …
pub fn numbered_name(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{} ({n}){}", &name[..i], &name[i..]),
        _ => format!("{name} ({n})"),
    }
}

/// Move the finished temp file into `dir` as `name`, choosing `name (2)` etc.
/// if a file already exists. Never overwrites. Returns the final path.
pub fn finalize_into(temp: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    for n in 1..10_000u32 {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            numbered_name(name, n)
        };
        let to = dir.join(&candidate);
        if to.exists() {
            continue;
        }
        match move_no_replace(temp, &to) {
            Ok(()) => return Ok(to),
            Err(e) if is_exists_error(&e) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free file name",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_names() {
        assert_eq!(numbered_name("a.zip", 2), "a (2).zip");
        assert_eq!(numbered_name("a.tar.gz", 3), "a.tar (3).gz");
        assert_eq!(numbered_name("README", 2), "README (2)");
        assert_eq!(numbered_name(".hidden", 2), ".hidden (2)");
    }

    #[test]
    fn finalize_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("f.bin"), b"old").unwrap();
        std::fs::write(d.path().join("f (2).bin"), b"old2").unwrap();
        let tmp = d.path().join("x.vdmpart");
        std::fs::write(&tmp, b"new").unwrap();
        let got = finalize_into(&tmp, d.path(), "f.bin").unwrap();
        assert_eq!(got, d.path().join("f (3).bin"));
        assert_eq!(std::fs::read(&got).unwrap(), b"new");
        assert_eq!(std::fs::read(d.path().join("f.bin")).unwrap(), b"old");
        assert!(!tmp.exists());
    }

    #[test]
    fn sparse_and_free_space_work_on_temp_volume() {
        let d = tempfile::tempdir().unwrap();
        let f = File::create(d.path().join("s")).unwrap();
        let _sparse = set_sparse(&f).unwrap();
        f.set_len(10 * 1024 * 1024 * 1024).unwrap(); // 10 GiB, instant if sparse
        assert!(free_space(d.path()).unwrap() > 0);
    }
}
