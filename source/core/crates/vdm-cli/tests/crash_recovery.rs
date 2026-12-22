//! Crash recovery: hard-kill `vdm.exe` mid-download (TerminateProcess, no
//! chance to clean up — like a crash or power cut), then resume from the
//! database and verify every byte.

use std::process::{Command, Stdio};
use std::time::Duration;

use vdm_testserver::{expected_bytes, TestServer};

fn vdm() -> Command {
    Command::new(env!("CARGO_BIN_EXE_vdm"))
}

#[test]
fn killed_process_resumes_from_checkpoint() {
    let server = TestServer::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("v.db");
    let out = dir.path().join("out");
    let size = 8_000_000usize;
    let url = server.url(&format!("/file/{size}?seed=31&rate=300000&name=crash.bin"));

    let mut child = vdm()
        .args(["--db"])
        .arg(&db)
        .args(["--quiet", "get", &url, "-c", "4", "-o"])
        .arg(&out)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Wait for at least two checkpoints (default interval 2 s).
    std::thread::sleep(Duration::from_millis(4500));
    assert!(
        child.try_wait().unwrap().is_none(),
        "download finished before the kill; slow the server down"
    );
    child.kill().unwrap(); // TerminateProcess
    child.wait().unwrap();

    let part_exists = std::fs::read_dir(&out).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".vdmpart")
    });
    assert!(part_exists, "part file must survive the kill");

    let before = server.requests().len();
    let o = vdm()
        .args(["--db"])
        .arg(&db)
        .args(["--quiet", "resume", "1"])
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "resume failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    let path = String::from_utf8(o.stdout).unwrap().trim().to_owned();
    assert!(path.ends_with("crash.bin"), "{path}");
    let data = std::fs::read(&path).unwrap();
    assert!(
        data == expected_bytes(31, 0, 0, size),
        "content mismatch after crash recovery"
    );

    // The resume must continue from the checkpoint, not start over.
    let resumed: Vec<_> = server
        .requests()
        .into_iter()
        .skip(before)
        .filter_map(|r| r.range)
        .collect();
    assert!(!resumed.is_empty());
    assert!(resumed.iter().all(|r| r != "bytes=0-"), "{resumed:?}");

    let list = vdm().args(["--db"]).arg(&db).arg("list").output().unwrap();
    assert!(String::from_utf8_lossy(&list.stdout).contains("completed"));
}

#[test]
fn cli_reports_http_errors() {
    let server = TestServer::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let o = vdm()
        .args(["--db"])
        .arg(dir.path().join("v.db"))
        .args(["--quiet", "get", &server.url("/file/10?status=410"), "-o"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("HTTP 410"));
}
