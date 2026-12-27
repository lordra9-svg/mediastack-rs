use std::time::Duration;

use anyhow::Result;
use mediastack_rs::bootstrap;
use mediastack_rs::build_app;
use mediastack_rs::config::Config;
use mediastack_rs::db;
use mediastack_rs::sync_scheduler;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,mediastack_rs=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = Config::from_env()?;
    let listener = tokio::net::TcpListener::bind((config.host.as_str(), config.port)).await?;
    let pool = db::connect(&config.database_url).await?;
    let state = bootstrap::sqlite_state(pool, config.api_key.clone(), config.secure_cookies).await;

    // Ensure the API key exists and is logged before serving requests.
    state.auth.api_key().await?;

    let scheduler_state = state.clone();
    let app = build_app(state);
    let scheduler = config.sync_interval_seconds.map(|seconds| {
        tracing::info!(
            interval_seconds = seconds,
            "scheduled Prowlarr application sync enabled"
        );
        tokio::spawn(sync_scheduler::run(
            scheduler_state,
            Duration::from_secs(seconds),
        ))
    });

    tracing::info!(
        address = %format!("{}:{}", config.host, config.port),
        database = %config.database_url,
        "mediastack-rs listening"
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    if let Some(handle) = scheduler {
        handle.abort();
    }

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
