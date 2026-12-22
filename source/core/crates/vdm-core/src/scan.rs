//! Virus scan of finished downloads (off by default).
//!
//! Runs the program the user chose (or Microsoft Defender's command-line
//! scanner) with an argument vector; `{file}` in the arguments is replaced by
//! the downloaded file's path (appended when no argument contains it). Exit
//! code 0 means clean; anything else is reported on the download and in a
//! notification. The program must be given by absolute path: no PATH search.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const TIMEOUT: Duration = Duration::from_secs(600);

/// Arguments for Microsoft Defender (`MpCmdRun.exe`): scan one file, report only.
pub const DEFENDER_ARGS: &[&str] = &[
    "-Scan",
    "-ScanType",
    "3",
    "-File",
    "{file}",
    "-DisableRemediation",
];

/// Defender's scanner: the newest platform version under
/// `%ProgramData%\Microsoft\Windows Defender\Platform\<version>\`, else
/// `%ProgramFiles%\Windows Defender\MpCmdRun.exe`.
pub fn defender_path() -> Option<PathBuf> {
    if let Some(pd) = std::env::var_os("ProgramData") {
        let platform = PathBuf::from(pd).join(r"Microsoft\Windows Defender\Platform");
        let mut found: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(&platform)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let exe = e.path().join("MpCmdRun.exe");
                let name = e.file_name().to_string_lossy().into_owned();
                let ver: Vec<u64> = name
                    .split(|c: char| !c.is_ascii_digit())
                    .filter_map(|p| p.parse().ok())
                    .collect();
                exe.is_file().then_some((ver, exe))
            })
            .collect();
        found.sort();
        if let Some((_, p)) = found.pop() {
            return Some(p);
        }
    }
    let base = std::env::var_os("ProgramFiles")?;
    let p = PathBuf::from(base)
        .join("Windows Defender")
        .join("MpCmdRun.exe");
    p.is_file().then_some(p)
}

/// The program and arguments to run for these settings, if usable.
pub fn command_for(s: &vdm_proto::ScanSettings) -> Result<(PathBuf, Vec<String>), String> {
    if s.program.trim().is_empty() {
        let p =
            defender_path().ok_or("Microsoft Defender was not found; choose a scanner program")?;
        return Ok((p, DEFENDER_ARGS.iter().map(|a| a.to_string()).collect()));
    }
    let p = PathBuf::from(s.program.trim());
    if !p.is_absolute() {
        return Err("the scanner program must be a full path".into());
    }
    if !p.is_file() {
        return Err(format!(
            "the scanner program {} does not exist",
            p.display()
        ));
    }
    Ok((p, s.args.clone()))
}

/// Replace `{file}` in each argument; append the path if no argument has it.
pub fn build_args(args: &[String], file: &Path) -> Vec<OsString> {
    let f = file.as_os_str().to_string_lossy();
    let mut used = false;
    let mut out: Vec<OsString> = args
        .iter()
        .map(|a| {
            if a.contains("{file}") {
                used = true;
                OsString::from(a.replace("{file}", &f))
            } else {
                OsString::from(a)
            }
        })
        .collect();
    if !used {
        out.push(file.as_os_str().to_owned());
    }
    out
}

/// Result of one scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Clean,
    /// The scanner exited with this non-zero code.
    Flagged(i32),
    /// The scanner could not run or did not finish.
    Error(String),
}

pub fn scan(program: &Path, args: &[String], file: &Path, timeout: Duration) -> Outcome {
    let mut cmd = Command::new(program);
    cmd.args(build_args(args, file))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Outcome::Error(format!("could not start the scanner: {e}")),
    };
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                return match st.code() {
                    Some(0) => Outcome::Clean,
                    Some(c) => Outcome::Flagged(c),
                    None => Outcome::Error("the scanner was terminated".into()),
                }
            }
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(100)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Error("the scanner did not finish in time".into());
            }
            Err(e) => return Outcome::Error(e.to_string()),
        }
    }
}

/// Text shown on the download for an outcome (`None` when clean).
pub fn note_for(o: &Outcome) -> Option<String> {
    match o {
        Outcome::Clean => None,
        Outcome::Flagged(c) => Some(crate::i18n::f("scan_flagged", &[&c.to_string()])),
        Outcome::Error(e) => Some(crate::i18n::f("scan_failed", &[e])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_placeholder() {
        let f = Path::new(r"C:\D\a b.exe");
        let a = build_args(&["-x".into(), "--file={file}".into()], f);
        assert_eq!(
            a,
            vec![OsString::from("-x"), OsString::from(r"--file=C:\D\a b.exe")]
        );
        let a = build_args(&["/scan".into()], f);
        assert_eq!(
            a,
            vec![OsString::from("/scan"), OsString::from(r"C:\D\a b.exe")]
        );
    }

    #[test]
    fn program_must_be_absolute_and_exist() {
        let s = vdm_proto::ScanSettings {
            enabled: true,
            program: "scanner.exe".into(),
            args: vec![],
        };
        assert!(command_for(&s).unwrap_err().contains("full path"));
        let s = vdm_proto::ScanSettings {
            enabled: true,
            program: r"C:\does\not\exist.exe".into(),
            args: vec![],
        };
        assert!(command_for(&s).unwrap_err().contains("does not exist"));
    }
}
