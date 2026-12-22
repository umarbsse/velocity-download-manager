//! vdmcore.exe: background service. Started by Velocity.exe, by the browser
//! bridge, or at sign-in (`--background`). One instance per user.

#![windows_subsystem = "windows"]

use std::process::ExitCode;
use std::sync::Arc;

use vdm_core::{ipc, log, manager::Manager, paths, tray};
use vdm_store::Store;

fn fail(msg: &str) -> ExitCode {
    log::write(msg);
    eprintln!("{msg}");
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    log::init(paths::log_dir());
    let pipe = match paths::pipe_name() {
        Ok(p) => p,
        Err(e) => return fail(&format!("cannot determine pipe name: {e}")),
    };
    // `--shutdown`: stop the running instance (installer, before replacing files).
    if std::env::args().any(|a| a == "--shutdown") {
        let token = std::fs::read_to_string(paths::token_path()).unwrap_or_default();
        return match ipc::request_shutdown(&pipe, token.trim()) {
            Ok(false) => ExitCode::SUCCESS,
            Ok(true) => {
                // vdmcore deletes its token file as its last step.
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while paths::token_path().exists() {
                    if std::time::Instant::now() > deadline {
                        return fail("vdmcore did not exit within 60 s");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&format!("could not stop vdmcore: {e}")),
        };
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return fail(&format!("cannot start runtime: {e}")),
    };
    let sec = match ipc::PipeSecurity::current_user_only() {
        Ok(s) => Arc::new(s),
        Err(e) => return fail(&format!("cannot build pipe security: {e}")),
    };
    // Single instance: only one process can create the first pipe instance.
    let first = match rt.block_on(async { ipc::create_server(&pipe, true, &sec) }) {
        Ok(s) => s,
        Err(e) if ipc::is_already_running(&e) => return ExitCode::SUCCESS,
        Err(e) => return fail(&format!("cannot create pipe {pipe}: {e}")),
    };

    let token = match ipc::new_token() {
        Ok(t) => t,
        Err(e) => return fail(&format!("cannot generate token: {e}")),
    };
    if let Err(e) = std::fs::create_dir_all(paths::data_dir())
        .and_then(|_| std::fs::write(paths::token_path(), &token))
    {
        return fail(&format!("cannot write token file: {e}"));
    }
    let store = match Store::open(&paths::db_path()) {
        Ok(s) => Arc::new(s),
        Err(e) => return fail(&format!("cannot open database: {e}")),
    };
    log::write(&format!("vdmcore {} started", env!("CARGO_PKG_VERSION")));

    let manager = Manager::new(store);
    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    let shutdown_tx_early = shutdown_tx.clone();
    let ticker = manager.start_ticker();
    manager.set_ui_launcher(Box::new(tray::open_ui));
    {
        // "Exit" as an after-queue action stops vdmcore cleanly.
        let tx = shutdown_tx_early.clone();
        manager.set_exit_handler(Box::new(move || {
            let _ = tx.send(true);
        }));
    }
    let _netwatch = vdm_core::netwatch::NetWatch::start();

    let tray_thread = if std::env::var_os("VDM_NO_TRAY").is_none() {
        let t = tray::spawn(manager.clone(), shutdown_tx.clone());
        if t.is_some() {
            manager.set_notifier(Box::new(tray::notify));
        }
        t
    } else {
        None
    };

    let served = rt.block_on({
        let manager = manager.clone();
        let tx = shutdown_tx.clone();
        async move {
            tokio::select! {
                r = ipc::serve(first, pipe, sec, Arc::new(token), manager, tx) => r,
                _ = async { while shutdown_rx.changed().await.is_ok() { if *shutdown_rx.borrow() { break; } } } => Ok(()),
            }
        }
    });
    if let Err(e) = served {
        log::write(&format!("IPC server stopped: {e}"));
    }

    manager.shutdown();
    let _ = ticker.join();
    tray::quit();
    if let Some(t) = tray_thread {
        let _ = t.join();
    }
    let _ = std::fs::remove_file(paths::token_path());
    log::write("vdmcore stopped");
    // Let clients receive the shutdown event before the pipe disappears.
    rt.shutdown_timeout(std::time::Duration::from_millis(300));
    ExitCode::SUCCESS
}
