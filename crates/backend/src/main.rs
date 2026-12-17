//! Claude Remote Control backend binary.
//!
//! Loads configuration (defaults < TOML file < environment), initializes
//! structured logging, opens the persistent SQLite store, runs local and
//! optional authenticated remote listeners, and shuts down gracefully.

use crc_backend::{
    build_local_router, build_remote_router, cleanup_expired_attachments, expire_interactions,
    load_config, open_persistent_state_with_notifications, refresh_session_titles,
};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

fn init_tracing(
    log_dir: &Path,
    level: &str,
) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    if let Err(error) = std::fs::create_dir_all(log_dir) {
        eprintln!(
            "[crc-backend] could not create log directory {}: {error}",
            log_dir.display()
        );
    }
    let filter = tracing_subscriber::EnvFilter::try_new(level)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let file_appender = tracing_appender::rolling::daily(log_dir, "crc-backend.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    let init_result = tracing_subscriber::registry()
        .with(filter)
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false),
        )
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stdout))
        .try_init();
    if let Err(error) = init_result {
        eprintln!("[crc-backend] tracing initialization failed: {error}");
    }
    Some(guard)
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let env_lookup = |key: &str| std::env::var(key).ok();
    let effective = match load_config(&args, &env_lookup) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("[crc-backend] configuration error: {error}");
            std::process::exit(2);
        }
    };

    if let Err(error) = std::fs::create_dir_all(&effective.data_dir) {
        eprintln!(
            "[crc-backend] failed to create data directory {}: {error}",
            effective.data_dir.display()
        );
        std::process::exit(1);
    }
    let _log_guard = init_tracing(&effective.log_dir, &effective.log_level);

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        bind_local = %effective.bind_local,
        bind_remote = effective.bind_remote.as_deref().unwrap_or(""),
        database = %effective.database_path.display(),
        data_dir = %effective.data_dir.display(),
        log_dir = %effective.log_dir.display(),
        config = effective
            .config_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default(),
        "starting crc-backend"
    );

    let config = effective.config.clone();
    let (state, _rx) = match open_persistent_state_with_notifications(
        config.clone(),
        effective.submitter,
        effective.notifier,
        &effective.database_path,
    )
    .await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error = %error, "failed to open persistent state");
            std::process::exit(1);
        }
    };

    // Periodic interaction expiry.
    let expiry_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let expired = expire_interactions(&expiry_state).await;
            if !expired.is_empty() {
                tracing::info!(count = expired.len(), "expired pending interactions");
            }
        }
    });

    // Periodic Claude Desktop session-name sync (renames emit no hook event).
    let title_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            refresh_session_titles(&title_state, None).await;
        }
    });

    // Periodic retention cleanup (every 6 hours).
    let retention_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(6 * 3600));
        interval.tick().await;
        loop {
            interval.tick().await;
            let (events, dedupe) = retention_state.prune_expired_data().await;
            if events > 0 || dedupe > 0 {
                tracing::info!(events, dedupe, "retention cleanup completed");
            }
            cleanup_expired_attachments(&retention_state).await;
        }
    });

    let local_listener = match tokio::net::TcpListener::bind(&effective.bind_local).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(bind = %effective.bind_local, error = %error, "failed to bind local listener");
            std::process::exit(1);
        }
    };
    tracing::info!(
        address = %effective.bind_local,
        "local dashboard, hook ingest, pairing, and device administration listening"
    );

    let (shutdown_tx, _) = tokio::sync::watch::channel(false);
    let mut local_shutdown = shutdown_tx.subscribe();
    let local_router = build_local_router(state.clone());
    let local_task = tokio::spawn(async move {
        let make = local_router.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(error) = axum::serve(local_listener, make)
            .with_graceful_shutdown(async move {
                let _ = local_shutdown.changed().await;
            })
            .await
        {
            tracing::error!(error = %error, "local server error");
        }
    });

    let mut remote_task = None;
    if let Some(remote) = effective.bind_remote.as_deref() {
        match tokio::net::TcpListener::bind(remote).await {
            Ok(listener) => {
                tracing::info!(
                    address = %remote,
                    "authenticated remote dashboard/API listening"
                );
                let mut remote_shutdown = shutdown_tx.subscribe();
                let remote_router = build_remote_router(state.clone());
                remote_task = Some(tokio::spawn(async move {
                    let make = remote_router.into_make_service_with_connect_info::<SocketAddr>();
                    if let Err(error) = axum::serve(listener, make)
                        .with_graceful_shutdown(async move {
                            let _ = remote_shutdown.changed().await;
                        })
                        .await
                    {
                        tracing::error!(error = %error, "remote server error");
                    }
                }));
            }
            Err(error) => {
                tracing::error!(bind = %remote, error = %error, "failed to bind remote listener; continuing with loopback only");
            }
        }
    }

    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
    let _ = shutdown_tx.send(true);
    let _ = local_task.await;
    if let Some(task) = remote_task {
        let _ = task.await;
    }
    state.close_store().await;
    tracing::info!("crc-backend stopped");
}
