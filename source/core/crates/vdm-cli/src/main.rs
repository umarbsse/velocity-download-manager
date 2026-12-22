//! `vdm`: drive the Velocity download engine from the command line.
//!
//! Uses the same SQLite database as the desktop app, so downloads started here
//! can be resumed later (also after a crash or kill).

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use vdm_engine::{Checksum, DownloadHandle, DownloadState, Engine, EngineConfig, Status};
use vdm_store::Store;

#[derive(Parser)]
#[command(name = "vdm", version, about = "Velocity Download Manager CLI")]
struct Cli {
    /// Database path (default: %LOCALAPPDATA%\Velocity\velocity.db).
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    /// Print nothing except errors and the final path.
    #[arg(long, short, global = true)]
    quiet: bool,
    /// Checkpoint interval in milliseconds (benchmarking).
    #[arg(long, global = true, hide = true)]
    checkpoint_ms: Option<u64>,
    #[command(subcommand)]
    cmd: Cmd,
}

// Parsed once per process; the size difference between variants is irrelevant.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Cmd {
    /// Download a URL.
    Get {
        url: String,
        /// Destination folder (default: current folder).
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// File name (default: from the server).
        #[arg(short, long)]
        name: Option<String>,
        /// Maximum connections (1-32).
        #[arg(short, long, default_value_t = 8)]
        connections: u32,
        /// Expected checksum: `sha256:<hex>`, `sha1:<hex>`, `md5:<hex>`, or bare hex.
        #[arg(long)]
        checksum: Option<String>,
        /// Extra request header `Name: value` (repeatable).
        #[arg(short = 'H', long = "header")]
        headers: Vec<String>,
        #[arg(long)]
        cookie: Option<String>,
        #[arg(long)]
        referer: Option<String>,
        #[arg(long)]
        user_agent: Option<String>,
        /// User name for HTTP authentication; the password is read from the
        /// VDM_PASSWORD environment variable (never from the command line).
        #[arg(long)]
        user: Option<String>,
    },
    /// Resume a paused, failed or interrupted download.
    Resume { id: i64 },
    /// List downloads.
    List,
    /// Remove a download record (the file is not deleted).
    Rm { id: i64 },
    /// Create an Ed25519 update-signing key (release owner only). Prints the
    /// public key to build with (`VDM_UPDATE_PUBKEY`). Keep the key file secret.
    UpdateKeygen {
        /// File to write the private key to (must not exist).
        #[arg(long)]
        out: PathBuf,
    },
    /// Write signed update information for an installer.
    UpdateSign {
        /// Private key file from `update-keygen`.
        #[arg(long)]
        key: PathBuf,
        /// The installer; its size and SHA-256 go into the signed data.
        #[arg(long)]
        installer: PathBuf,
        /// HTTPS address the installer will be downloaded from.
        #[arg(long)]
        url: String,
        /// Version of the installer, e.g. 0.2.0.
        #[arg(long)]
        version: String,
        /// Text file with the release notes.
        #[arg(long)]
        notes: Option<PathBuf>,
        #[arg(long)]
        notes_url: Option<String>,
        /// Days until clients refuse this information (publish a new one before).
        #[arg(long, default_value_t = 30)]
        valid_days: u32,
        #[arg(long, default_value = "x64")]
        arch: String,
        /// Output file (upload it to the update address).
        #[arg(long)]
        out: PathBuf,
    },
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `update-keygen` / `update-sign`; `None` for other commands.
fn update_command(cmd: &Cmd) -> Option<Result<(), String>> {
    match cmd {
        Cmd::UpdateKeygen { out } => Some((|| {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
            let key = vdm_update::signing_key_from_seed(seed);
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(out)
                .map_err(|e| format!("{}: {e}", out.display()))?;
            f.write_all(vdm_update::signing_key_to_hex(&key).as_bytes())
                .map_err(|e| e.to_string())?;
            println!("{}", vdm_update::public_key_hex(&key.verifying_key()));
            Ok(())
        })()),
        Cmd::UpdateSign {
            key,
            installer,
            url,
            version,
            notes,
            notes_url,
            valid_days,
            arch,
            out,
        } => Some((|| {
            let k = std::fs::read_to_string(key).map_err(|e| format!("{}: {e}", key.display()))?;
            let k = vdm_update::signing_key_from_hex(&k).map_err(|e| e.to_string())?;
            let data =
                std::fs::read(installer).map_err(|e| format!("{}: {e}", installer.display()))?;
            let notes = match notes {
                Some(p) => {
                    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?
                }
                None => String::new(),
            };
            let now = unix_now();
            let m = vdm_update::Manifest {
                product: vdm_update::PRODUCT.into(),
                channel: "stable".into(),
                version: version.clone(),
                published_at: now,
                expires_at: now + i64::from(*valid_days).max(1) * 86_400,
                notes,
                notes_url: notes_url.clone(),
                installer: vdm_update::Installer {
                    url: url.clone(),
                    sha256: vdm_update::sha256_hex(&data),
                    size: data.len() as u64,
                    arch: arch.clone(),
                },
            };
            let env = vdm_update::sign(&m, &k).map_err(|e| e.to_string())?;
            let json = serde_json::to_vec_pretty(&env).map_err(|e| e.to_string())?;
            std::fs::write(out, json).map_err(|e| format!("{}: {e}", out.display()))?;
            Ok(())
        })()),
        _ => None,
    }
}

fn default_db() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Velocity").join("velocity.db")
}

fn human(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", U[i])
    }
}

fn run(
    engine: &Engine,
    st: DownloadState,
    quiet: bool,
    interrupted: &Arc<AtomicBool>,
) -> DownloadState {
    let h: DownloadHandle = engine.start(st);
    let mut samples: Vec<(Instant, u64)> = Vec::new();
    let mut paused = false;
    while !h.is_finished() {
        std::thread::sleep(Duration::from_millis(250));
        if interrupted.load(Ordering::SeqCst) && !paused {
            h.pause();
            paused = true;
            if !quiet {
                eprintln!("\npausing…");
            }
        }
        if quiet {
            continue;
        }
        let p = h.progress();
        let now = Instant::now();
        samples.push((now, p.downloaded));
        samples.retain(|(t, _)| now.duration_since(*t) <= Duration::from_secs(3));
        let speed = match (samples.first(), samples.last()) {
            (Some(a), Some(b)) if b.0 > a.0 => {
                (b.1.saturating_sub(a.1)) as f64 / (b.0 - a.0).as_secs_f64()
            }
            _ => 0.0,
        };
        let (pct, eta) = match p.total {
            Some(t) if t > 0 => {
                let left = t.saturating_sub(p.downloaded) as f64;
                let eta = if speed > 0.0 {
                    format!("{:.0}s", left / speed)
                } else {
                    "--".into()
                };
                (
                    format!("{:5.1}%", p.downloaded as f64 * 100.0 / t as f64),
                    eta,
                )
            }
            _ => ("  ?  ".into(), "--".into()),
        };
        eprint!(
            "\r{pct} {} / {}  {}/s  conns {}  ETA {eta}      ",
            human(p.downloaded),
            p.total.map(human).unwrap_or_else(|| "?".into()),
            human(speed as u64),
            p.connections
        );
        let _ = std::io::stderr().flush();
    }
    if !quiet {
        eprintln!();
    }
    h.wait()
}

fn report(st: &DownloadState) -> ExitCode {
    match st.status {
        Status::Completed => {
            if let Some(p) = &st.final_path {
                println!("{}", p.display());
            }
            ExitCode::SUCCESS
        }
        Status::Paused => {
            eprintln!(
                "paused: download {} ({} of {}). Resume with: vdm resume {}",
                st.id,
                human(st.downloaded()),
                st.total_size.map(human).unwrap_or_else(|| "?".into()),
                st.id
            );
            ExitCode::from(2)
        }
        _ => {
            eprintln!(
                "failed: download {}: {}",
                st.id,
                st.error
                    .as_ref()
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "unknown error".into())
            );
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(r) = update_command(&cli.cmd) {
        return match r {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let db = cli.db.clone().unwrap_or_else(default_db);
    let store = match Store::open(&db) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("cannot open database {}: {e}", db.display());
            return ExitCode::FAILURE;
        }
    };
    let interrupted = Arc::new(AtomicBool::new(false));
    {
        let i = interrupted.clone();
        let _ = ctrlc::set_handler(move || i.store(true, Ordering::SeqCst));
    }
    let mut cfg = EngineConfig::default();
    if let Some(ms) = cli.checkpoint_ms {
        cfg.checkpoint_interval = Duration::from_millis(ms.max(100));
    }
    let engine = Engine::new(cfg, store.clone());

    match cli.cmd {
        Cmd::Get {
            url,
            output,
            name,
            connections,
            checksum,
            headers,
            cookie,
            referer,
            user_agent,
            user,
        } => {
            let dest = match output.map(Ok).unwrap_or_else(std::env::current_dir) {
                Ok(d) => std::path::absolute(&d).unwrap_or(d),
                Err(e) => {
                    eprintln!("cannot determine destination folder: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let mut st = DownloadState::new(url, dest);
            st.max_connections = connections;
            if let Some(n) = name {
                st.file_name = Some(vdm_engine::sanitize::sanitize_filename(&n));
                st.user_file_name = true;
            }
            if let Some(c) = checksum {
                match Checksum::parse(&c) {
                    Some(c) => st.checksum = Some(c),
                    None => {
                        eprintln!("invalid checksum: {c}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            for h in headers {
                match h.split_once(':') {
                    Some((k, v)) => st.request.headers.push((k.trim().into(), v.trim().into())),
                    None => {
                        eprintln!("invalid header (expected `Name: value`): {h}");
                        return ExitCode::FAILURE;
                    }
                }
            }
            st.request.cookie = cookie;
            st.request.referer = referer;
            st.request.user_agent = user_agent;
            if let Some(u) = user {
                st.request.username = Some(u);
                st.request.password = std::env::var("VDM_PASSWORD").ok();
            }
            if let Err(e) = store.insert(&mut st) {
                eprintln!("cannot save download: {e}");
                return ExitCode::FAILURE;
            }
            if !cli.quiet {
                eprintln!("download {} started", st.id);
            }
            report(&run(&engine, st, cli.quiet, &interrupted))
        }
        Cmd::Resume { id } => match store.load(id) {
            Ok(Some(st)) if st.status == Status::Completed => {
                eprintln!("download {id} is already complete");
                report(&st)
            }
            Ok(Some(mut st)) => {
                if st.request.username.is_some() {
                    st.request.password = std::env::var("VDM_PASSWORD").ok();
                }
                report(&run(&engine, st, cli.quiet, &interrupted))
            }
            Ok(None) => {
                eprintln!("no download with id {id}");
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("cannot load download {id}: {e}");
                ExitCode::FAILURE
            }
        },
        Cmd::List => match store.list() {
            Ok(list) => {
                for st in list {
                    println!(
                        "{:>5}  {:<11}  {:>10} / {:<10}  {}",
                        st.id,
                        st.status.as_str(),
                        human(st.downloaded()),
                        st.total_size.map(human).unwrap_or_else(|| "?".into()),
                        st.file_name.as_deref().unwrap_or(&st.request.url)
                    );
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        Cmd::UpdateKeygen { .. } | Cmd::UpdateSign { .. } => ExitCode::SUCCESS,
        Cmd::Rm { id } => match store.delete(id) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => {
                eprintln!("no download with id {id}");
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
    }
}
