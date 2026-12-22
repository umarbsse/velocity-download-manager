//! Actions after a queue finishes: notify, sound, run a program, exit, hang up
//! a dial-up/VPN (RAS) connection, sleep, hibernate, shut down.
//!
//! Disruptive actions are off by default (each queue opts in). Shutdown gives a
//! 60-second warning that the user can cancel (`shutdown /a`).
//!
//! For tests, `VDM_TEST_ACTIONS_LOG=<file>` records hang up / sleep /
//! hibernate / shutdown in that file instead of performing them.

use std::io::Write;
use std::path::Path;

use vdm_proto::AfterAction;
use windows_sys::Win32::NetworkManagement::Rras::{RasEnumConnectionsW, RasHangUpW, RASCONNW};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::Power::SetSuspendState;
use windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;

pub const KINDS: &[&str] = &[
    "none",
    "notify",
    "sound",
    "run",
    "exit",
    "hangup",
    "sleep",
    "hibernate",
    "shutdown",
];

/// Actions that end the session or the network connection.
pub fn is_disruptive(kind: &str) -> bool {
    matches!(kind, "exit" | "hangup" | "sleep" | "hibernate" | "shutdown")
}

fn test_log(kind: &str) -> bool {
    let Some(path) = std::env::var_os("VDM_TEST_ACTIONS_LOG") else {
        return false;
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{kind}");
    }
    true
}

/// Hang up every active RAS (dial-up / VPN) connection. Returns how many.
fn hang_up_all() -> Result<usize, String> {
    // SAFETY: RASCONNW array sized and initialised per the API contract.
    unsafe {
        let mut conns: Vec<RASCONNW> = vec![std::mem::zeroed(); 16];
        for c in conns.iter_mut() {
            c.dwSize = std::mem::size_of::<RASCONNW>() as u32;
        }
        let mut cb = (conns.len() * std::mem::size_of::<RASCONNW>()) as u32;
        let mut n = 0u32;
        let rc = RasEnumConnectionsW(conns.as_mut_ptr(), &mut cb, &mut n);
        if rc != 0 {
            return Err(format!("RasEnumConnections failed ({rc})"));
        }
        for c in conns.iter().take(n as usize) {
            RasHangUpW(c.hrasconn);
        }
        Ok(n as usize)
    }
}

fn system_exe(name: &str) -> std::path::PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into());
    root.join("System32").join(name)
}

/// `force` among the arguments also closes programs that do not close themselves.
fn shutdown_args(a: &AfterAction) -> Vec<String> {
    let mut v: Vec<String> = vec!["/s".into()];
    if a.args.iter().any(|x| x == "force") {
        v.push("/f".into());
    }
    v.extend(["/t", "60", "/c", crate::i18n::t("shutdown_comment")].map(String::from));
    v
}

/// Perform `a`; `done` says what finished. `notify(title, body)` shows a notification; `exit()` stops Velocity.
pub fn perform(
    a: &AfterAction,
    done: &str,
    notify: &dyn Fn(&str, &str),
    exit: &dyn Fn(),
) -> Result<(), String> {
    match a.kind.as_str() {
        "none" | "" => Ok(()),
        "notify" => {
            notify(crate::i18n::t("downloads_finished"), done);
            Ok(())
        }
        "sound" => {
            // SAFETY: plays the system "asterisk" sound.
            unsafe { MessageBeep(MB_ICONASTERISK) };
            Ok(())
        }
        "run" => {
            let prog = Path::new(a.program.trim());
            if !prog.is_absolute() || !prog.exists() {
                return Err(format!("program not found: {}", a.program));
            }
            // Argument vector, never a shell.
            std::process::Command::new(prog)
                .args(&a.args)
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        "exit" => {
            notify(crate::i18n::t("closing"), done);
            exit();
            Ok(())
        }
        "hangup" => {
            if test_log("hangup") {
                return Ok(());
            }
            hang_up_all().map(|n| {
                notify(
                    crate::i18n::t("disconnected"),
                    &crate::i18n::f("disconnected_body", &[done, &n.to_string()]),
                )
            })
        }
        "sleep" | "hibernate" => {
            if test_log(&a.kind) {
                return Ok(());
            }
            // SAFETY: requests a normal (not forced) sleep/hibernate.
            let ok = unsafe { SetSuspendState(a.kind == "hibernate", false, false) };
            if ok {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error().to_string())
            }
        }
        "shutdown" => {
            let force = a.args.iter().any(|x| x == "force");
            if test_log(if force { "shutdown-force" } else { "shutdown" }) {
                return Ok(());
            }
            notify(
                crate::i18n::t("shutdown_title"),
                &crate::i18n::f("shutdown_body", &[done]),
            );
            std::process::Command::new(system_exe("shutdown.exe"))
                .args(shutdown_args(a))
                .spawn()
                .map(|_| ())
                .map_err(|e| e.to_string())
        }
        other => Err(format!("unknown action \"{other}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn act(kind: &str) -> AfterAction {
        AfterAction {
            kind: kind.into(),
            ..Default::default()
        }
    }

    #[test]
    fn notify_exit_and_validation() {
        let notes = RefCell::new(Vec::new());
        let exited = RefCell::new(false);
        let notify = |t: &str, _: &str| notes.borrow_mut().push(t.to_owned());
        let exit = || *exited.borrow_mut() = true;
        perform(&act("none"), "Main", &notify, &exit).unwrap();
        perform(&act("notify"), "Main", &notify, &exit).unwrap();
        perform(&act("sound"), "Main", &notify, &exit).unwrap();
        perform(&act("exit"), "Main", &notify, &exit).unwrap();
        assert!(*exited.borrow());
        assert_eq!(notes.borrow().len(), 2);
        assert!(perform(&act("format-disk"), "Main", &notify, &exit).is_err());
        let bad = AfterAction {
            kind: "run".into(),
            program: "relative.exe".into(),
            args: vec![],
        };
        assert!(perform(&bad, "Main", &notify, &exit).is_err());
    }

    #[test]
    fn run_program_uses_argument_vector() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("ran");
        // Each argument is passed separately (no shell string is built).
        let run = AfterAction {
            kind: "run".into(),
            program: system_exe("cmd.exe").to_string_lossy().into_owned(),
            args: vec![
                "/d".into(),
                "/c".into(),
                "mkdir".into(),
                marker.to_string_lossy().into_owned(),
            ],
        };
        perform(&run, "Main", &|_, _| {}, &|| {}).unwrap();
        for _ in 0..50 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(marker.is_dir());
    }

    #[test]
    fn forced_shutdown_is_opt_in() {
        let mut a = act("shutdown");
        assert!(!shutdown_args(&a).contains(&"/f".to_owned()));
        a.args = vec!["force".into()];
        assert!(shutdown_args(&a).contains(&"/f".to_owned()));
    }

    #[test]
    fn disruptive_classification() {
        for k in ["exit", "hangup", "sleep", "hibernate", "shutdown"] {
            assert!(is_disruptive(k));
        }
        for k in ["none", "notify", "sound", "run"] {
            assert!(!is_disruptive(k));
        }
        assert!(KINDS.contains(&"shutdown"));
    }

    #[test]
    fn hang_up_without_connections_is_harmless() {
        // On a machine without dial-up/VPN RAS connections this closes nothing.
        let _ = hang_up_all();
    }
}
