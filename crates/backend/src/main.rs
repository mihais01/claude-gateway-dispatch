//! Claude Remote Control backend binary.

use crc_backend::{
    build_local_router, build_remote_router, expire_interactions, new_state_with,
    CommandPromptSubmitter, Config,
};
use std::{net::SocketAddr, time::Duration};

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

#[tokio::main]
async fn main() {
    let local_bind =
        std::env::var("CRC_BIND_LOCAL").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
    let remote_bind = std::env::var("CRC_BIND_REMOTE")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let config = Config {
        interaction_ttl_ms: env_u64("CRC_INTERACTION_TTL_MS", 120_000),
        pairing_ttl_ms: env_u64("CRC_PAIRING_TTL_MS", 300_000),
        prompt_confirm_timeout_ms: env_u64("CRC_PROMPT_CONFIRM_TIMEOUT_MS", 15_000),
        automation_submit_timeout_ms: env_u64("CRC_PROMPT_SUBMIT_TIMEOUT_MS", 20_000),
    };
    let submitter = CommandPromptSubmitter::from_env(&config);
    let (state, _rx) = new_state_with(config, submitter);

    let ticker_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let expired = expire_interactions(&ticker_state).await;
            if !expired.is_empty() {
                eprintln!("[crc-backend] expired {} interaction(s)", expired.len());
            }
        }
    });

    let local_listener = match tokio::net::TcpListener::bind(&local_bind).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[crc-backend] failed to bind local listener {local_bind}: {e}");
            std::process::exit(1);
        }
    };
    println!("[crc-backend] local dashboard + hook ingest: http://{local_bind}");

    let local_router = build_local_router(state.clone());
    let local_task = tokio::spawn(async move {
        let make = local_router.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(e) = axum::serve(local_listener, make).await {
            eprintln!("[crc-backend] local server error: {e}");
        }
    });

    if let Some(remote) = remote_bind {
        match tokio::net::TcpListener::bind(&remote).await {
            Ok(listener) => {
                println!("[crc-backend] authenticated remote dashboard/API: http://{remote}");
                let remote_router = build_remote_router(state.clone());
                let make = remote_router.into_make_service_with_connect_info::<SocketAddr>();
                if let Err(e) = axum::serve(listener, make).await {
                    eprintln!("[crc-backend] remote server error: {e}");
                }
            }
            Err(e) => {
                eprintln!("[crc-backend] failed to bind remote listener {remote}: {e}");
                let _ = local_task.await;
            }
        }
    } else {
        let _ = local_task.await;
    }
}
