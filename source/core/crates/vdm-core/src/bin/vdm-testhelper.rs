//! Test helper, never installed. Stands in for external programs in
//! vdmcore's end-to-end tests:
//! - `vdm-testhelper scan <file>`: a virus scanner; exits 2 when the file
//!   contains `VDM-TEST-THREAT`, 0 otherwise.
//! - `--version` / `--dump-single-json … -- <url>`: yt-dlp. Prints a version,
//!   or the JSON in the file named by `VDM_TESTHELPER_YTDLP` (fails with a
//!   yt-dlp style error when the page address is not after `--`).
//! - any other arguments: an update installer; writes its arguments, one per
//!   line, to the file named by `VDM_TESTHELPER_OUT`.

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
        return match std::fs::read_to_string(file) {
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
        let _ = std::fs::write(out, args.join("\n"));
    }
    ExitCode::SUCCESS
}
