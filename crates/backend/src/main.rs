//! Step 1 demo backend binary for Claude Remote Control.

use crc_backend::{build_router, new_state};
use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    let local_bind =
        std::env::var("CRC_BIND_LOCAL").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
    let remote_bind = std::env::var("CRC_BIND_REMOTE")
        .ok()
        .filter(|s| !s.trim().is_empty());

    let (state, _rx) = new_state();

    let local_listener = match tokio::net::TcpListener::bind(&local_bind).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[crc-backend] failed to bind local listener {local_bind}: {e}");
            std::process::exit(1);
        }
    };
    println!("[crc-backend] local dashboard + hook ingest: http://{local_bind}");

    let local_router = build_router(state.clone(), true);
    let local_task = tokio::spawn(async move {
        let make = local_router.into_make_service_with_connect_info::<SocketAddr>();
        if let Err(e) = axum::serve(local_listener, make).await {
            eprintln!("[crc-backend] local server error: {e}");
        }
    });

    if let Some(remote) = remote_bind {
        match tokio::net::TcpListener::bind(&remote).await {
            Ok(listener) => {
                println!("[crc-backend] read-only remote dashboard/API: http://{remote}");
                let remote_router = build_router(state.clone(), false);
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
