//! Test helper, never installed. Stands in for external programs in
//! vdmcore's end-to-end tests:
//! - `vdm-testhelper scan <file>`: a virus scanner; exits 2 when the file
//!   contains `VDM-TEST-THREAT`, 0 otherwise.
//! - `--version` / `--dump-single-json … -- <url>`: yt-dlp. Prints a version,
//!   or the JSON in the file named by `VDM_TESTHELPER_YTDLP` (fails with a
//!   yt-dlp style error when the page address is not after `--`).
//! - any other arguments: an update installer; writes its arguments, one per
//!   line, to the file named by `VDM_TESTHELPER_OUT`; fails while `<file>.fail` exists.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("scan") {
        let Some(path) = args.get(1) else {
            return ExitCode::from(3);
        };
        return match std::fs::read(path) {
            Ok(b) if b.windows(15).any(|w| w == b"VDM-TEST-THREAT") => ExitCode::from(2),
            Ok(_) => ExitCode::SUCCESS,
            Err(_) => ExitCode::from(4),
        };
    }
    if args.first().map(String::as_str) == Some("--version") {
        println!("2099.01.01");
        return ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--dump-single-json") {
        let url_after_dashes = args
            .iter()
            .position(|a| a == "--")
            .is_some_and(|i| i + 2 == args.len() && args[i + 1].starts_with("http"));
        if !url_after_dashes {
            eprintln!("ERROR: page address must follow --");
            return ExitCode::from(1);
        }
        let Some(file) = std::env::var_os("VDM_TESTHELPER_YTDLP") else {
            eprintln!("ERROR: [generic] Unsupported URL");
            return ExitCode::from(1);
        };
        // `<file>.log` collects the arguments of every call; `<file>.need` names
        // one without which the site refuses.
        let beside = |ext: &str| {
            let mut f = file.clone();
            f.push(ext);
            f
        };
        let mut line = args.join(" ");
        if let Some(i) = args.iter().position(|a| a == "--cookies") {
            let jar = args
                .get(i + 1)
                .and_then(|f| std::fs::read_to_string(f).ok());
            line.push_str(&format!(" jar={:?}", jar.unwrap_or_default()));
        }
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .append(true)
            .open(beside(".log"))
        {
            use std::io::Write;
            let _ = writeln!(log, "{line}");
        }
        if let Ok(need) = std::fs::read_to_string(beside(".need")) {
            if !args.contains(&need) {
                eprintln!("ERROR: [test] 1: HTTP Error 403: Forbidden");
                return ExitCode::from(1);
            }
        }
        return match std::fs::read_to_string(&file) {
            Ok(j) => {
                print!("{j}");
                ExitCode::SUCCESS
            }
            Err(_) => {
                eprintln!("ERROR: [test] Video unavailable");
                ExitCode::from(1)
            }
        };
    }
    if let Some(out) = std::env::var_os("VDM_TESTHELPER_OUT") {
        let _ = std::fs::write(&out, args.join("\n"));
        let mut fail = out;
        fail.push(".fail");
        if std::path::Path::new(&fail).exists() {
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}
