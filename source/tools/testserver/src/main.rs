use clap::Parser;

/// Fault-injecting HTTP server for Velocity Download Manager tests and benchmarks.
#[derive(Parser)]
#[command(version, about)]
struct Args {
    /// Address to listen on. Keep it on loopback unless you know why not.
    #[arg(long, default_value = "127.0.0.1:8787")]
    addr: std::net::SocketAddr,
    /// Folder served under /static/ (its robots.txt also at /robots.txt).
    #[arg(long)]
    r#static: Option<std::path::PathBuf>,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let args = Args::parse();
    let listener = tokio::net::TcpListener::bind(args.addr).await?;
    eprintln!(
        "vdm-testserver listening on http://{}",
        listener.local_addr()?
    );
    vdm_testserver::serve_with(listener, args.r#static, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
}
