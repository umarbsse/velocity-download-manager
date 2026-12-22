//! vdm-nmhost.exe
//!
//! Started by a browser: native messaging on stdin/stdout.
//! Manual use: `--register [--extra-chromium-id <id>]... [--host-path <exe>]`,
//! `--unregister`, `--status`; `--only <browser>` (a name from `--status`, may be
//! repeated) limits the first two to some browsers. `--registry-base <key>` (default `Software`) is for tests.

use std::process::ExitCode;

use serde_json::json;
use vdm_nmhost::core_client::CoreClient;
use vdm_nmhost::{
    caller_allowed, handle, parse_caller, read_message, register, write_message, CoreApi,
};

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let base = arg_value(&args, "--registry-base").unwrap_or_else(|| "Software".into());

    let values = |name: &str| -> Vec<String> {
        args.windows(2)
            .filter(|w| w[0] == name)
            .map(|w| w[1].clone())
            .collect()
    };
    let only = values("--only");

    if args.iter().any(|a| a == "--register") {
        let extra = values("--extra-chromium-id");
        let host = match arg_value(&args, "--host-path")
            .map(std::path::PathBuf::from)
            .or_else(|| std::env::current_exe().ok())
        {
            Some(h) => h,
            None => return fail("cannot determine host path"),
        };
        return match register::register(&base, &host, &extra, &only) {
            Ok(keys) => {
                for k in keys {
                    println!("registered HKCU\\{k}");
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        };
    }
    if args.iter().any(|a| a == "--unregister") {
        return match register::unregister(&base, &only) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    if args.iter().any(|a| a == "--status") {
        println!("{}", register::status(&base));
        return ExitCode::SUCCESS;
    }

    // Native messaging mode.
    let Some(caller) = parse_caller(&args) else {
        return fail("vdm-nmhost is started by the browser extension (see --register / --status)");
    };
    if !caller_allowed(&caller, &register::registered_chromium_ids()) {
        return fail(&format!("caller {caller:?} is not an allowed extension"));
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let mut core: Option<CoreClient> = None;
    loop {
        let msg = match read_message(&mut input) {
            Ok(Some(m)) => m,
            Ok(None) => return ExitCode::SUCCESS, // browser closed the port
            Err(e) => {
                let _ = write_message(
                    &mut output,
                    &json!({"id": null, "ok": false, "error": e.to_string()}),
                );
                return ExitCode::FAILURE;
            }
        };
        if core.is_none() {
            match CoreClient::connect() {
                Ok(c) => core = Some(c),
                Err(e) => {
                    let id = msg.get("id").cloned().unwrap_or(serde_json::Value::Null);
                    let _ = write_message(&mut output, &json!({"id": id, "ok": false, "error": e}));
                    continue;
                }
            }
        }
        let Some(c) = core.as_mut() else { continue };
        let reply = handle(&msg, c as &mut dyn CoreApi);
        if reply["ok"] == false
            && reply["error"]
                .as_str()
                .is_some_and(|e| e.starts_with("service connection failed"))
        {
            core = None; // reconnect on the next message
        }
        if write_message(&mut output, &reply).is_err() {
            return ExitCode::FAILURE;
        }
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("vdm-nmhost: {msg}");
    ExitCode::FAILURE
}
