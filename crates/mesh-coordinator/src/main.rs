use std::net::SocketAddr;
use std::time::Duration;

use clap::Parser;
use mesh_coordinator::{build_router, init_db, reap_expired_leases, AppState};
use tracing::{info, warn};

#[derive(Parser, Debug)]
#[command(name = "mesh-coordinator", about = "MeshPool lightweight control plane & E2EE relay")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:9000")]
    listen: String,
    #[arg(long, default_value = "meshpool-coordinator.db")]
    db: String,
    #[arg(long, default_value_t = 30)]
    lease_ttl_secs: i64,
    #[arg(long, default_value_t = 45)]
    node_stale_secs: i64,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "mesh_coordinator=info,info".into()),
        )
        .init();

    let args = Args::parse();
    let db = init_db(&args.db).await?;
    let state = AppState::new(db.clone(), args.lease_ttl_secs, args.node_stale_secs);

    let reaper_db = db.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
            let n = reap_expired_leases(&reaper_db).await;
            if n > 0 {
                warn!("Reaped and requeued {n} expired task lease(s)");
            }
        }
    });

    let addr: SocketAddr = args.listen.parse()?;
    info!(
        "mesh-coordinator listening on http://{addr} (node_id={}...)",
        &state.identity.node_id()[..12]
    );
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, build_router(state)).await?;
    Ok(())
}
