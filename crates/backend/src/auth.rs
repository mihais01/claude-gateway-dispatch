//! Minimal device pairing and bearer/cookie authentication for the remote listener.

use crate::model::*;
use crate::state::{now_ms, AppState, DeviceRecord, PairingChallenge};
use axum::{
    extract::{ConnectInfo, Extension, Path, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use uuid::Uuid;

pub const DEVICE_COOKIE: &str = "crc_device_token";
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const MAX_DEVICE_NAME_CHARS: usize = 64;
const MAX_ACTIVE_CHALLENGES: usize = 20;
const MAX_ACTIVE_DEVICES: usize = 50;

#[derive(Debug, Clone, Serialize)]
pub struct AuthDevice {
    pub id: String,
    pub name: String,
    pub local: bool,
}

impl AuthDevice {
    pub fn local() -> Self {
        Self {
            id: "local".to_string(),
            name: "Local workstation".to_string(),
            local: true,
        }
    }
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": code, "message": message }))).into_response()
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn new_token() -> String {
    format!(
        "crc_{}_{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    )
}

fn random_code() -> String {
    let bytes = Uuid::new_v4().into_bytes();
    let mut out = String::with_capacity(9);
    for (i, byte) in bytes.iter().take(8).enumerate() {
        if i == 4 {
            out.push('-');
        }
        out.push(CODE_ALPHABET[(byte % CODE_ALPHABET.len() as u8) as usize] as char);
    }
    out
}

fn normalize_code(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

pub(crate) fn extract_token(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let mut parts = auth.splitn(2, ' ');
        if parts
            .next()
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("bearer"))
        {
            if let Some(token) = parts.next().map(str::trim).filter(|t| !t.is_empty()) {
                return Some(token.to_string());
            }
        }
    }
    if let Some(cookie) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
        for part in cookie.split(';') {
            if let Some(value) = part.trim().strip_prefix(&format!("{DEVICE_COOKIE}=")) {
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
        Json(json!({ "error": "unauthorized", "message": "device authentication required" })),
    )
        .into_response()
}

fn forbidden_origin() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({
            "error": "forbidden_origin",
            "message": "cross-origin requests are not allowed"
        })),
    )
        .into_response()
}

/// Rejects browser cross-origin requests on both listeners. Requests without an
/// Origin header (native clients, curl, hook relay) are unaffected. Same-origin
/// dashboard/API/WebSocket/SSE traffic must match the Host header.
pub(crate) async fn enforce_same_origin(req: Request, next: Next) -> Response {
    let Some(origin) = req.headers().get(header::ORIGIN) else {
        return next.run(req).await;
    };
    let Ok(origin) = origin.to_str() else {
        return forbidden_origin();
    };
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .unwrap_or("");
    let Ok(parsed) = reqwest::Url::parse(origin) else {
        return forbidden_origin();
    };
    if !matches!(parsed.scheme(), "http" | "https") || host.is_empty() {
        return forbidden_origin();
    }
    let Some(parsed_host) = parsed.host_str() else {
        return forbidden_origin();
    };
    let authority = match parsed.port() {
        Some(port) => format!("{parsed_host}:{port}"),
        None => parsed_host.to_string(),
    };
    if !authority.eq_ignore_ascii_case(host) {
        return forbidden_origin();
    }
    next.run(req).await
}

/// Middleware protecting the remote-facing listener. Local listener uses a fixed
/// `AuthDevice::local()` extension instead.
pub(crate) async fn require_auth(
    State(state): State<Arc<AppState>>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = extract_token(req.headers()) else {
        return unauthorized();
    };
    let token_hash = hash_token(&token);
    let now = now_ms();
    let (device, maybe_persist) = {
        let mut devices = state.devices.write().await;
        let Some(record) = devices.values_mut().find(|d| d.token_hash == token_hash) else {
            return unauthorized();
        };
        let should_persist = now.saturating_sub(record.last_seen_at) >= 30_000;
        record.last_seen_at = now;
        (
            AuthDevice {
                id: record.id.clone(),
                name: record.name.clone(),
                local: false,
            },
            should_persist.then(|| record.clone()),
        )
    };
    if let Some(record) = maybe_persist {
        match state.update_device_last_seen(&record.id, now).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(device_id = %record.id, "device disappeared from persistence; rejecting token");
                return unauthorized();
            }
            Err(error) => {
                tracing::warn!(error = %error, device_id = %record.id, "failed to persist device last_seen");
            }
        }
    }
    req.extensions_mut().insert(device);
    next.run(req).await
}

fn prune_failure_window(queue: &mut VecDeque<u64>, now: u64, window_ms: u64) {
    while let Some(front) = queue.front() {
        if now.saturating_sub(*front) > window_ms {
            queue.pop_front();
        } else {
            break;
        }
    }
}

async fn pair_rate_limit_retry_after(state: &Arc<AppState>, ip: IpAddr) -> Option<u64> {
    let now = now_ms();
    let window_ms = state.config.pairing_rate_limit_window_ms;
    let attempt_limit = state.config.pairing_rate_limit_attempts;
    let global_limit = state.config.pairing_global_rate_limit_attempts;
    if window_ms == 0 || (attempt_limit == 0 && global_limit == 0) {
        return None;
    }
    let mut retry_after_ms = 0u64;
    if attempt_limit > 0 {
        let mut failures = state.pair_failures.lock().await;
        if let Some(queue) = failures.get_mut(&ip) {
            prune_failure_window(queue, now, window_ms);
            if queue.len() >= attempt_limit as usize {
                if let Some(oldest) = queue.front() {
                    retry_after_ms =
                        retry_after_ms.max(window_ms.saturating_sub(now.saturating_sub(*oldest)));
                }
            }
        }
    }
    if global_limit > 0 {
        let mut global = state.pair_global_failures.lock().await;
        prune_failure_window(&mut global, now, window_ms);
        if global.len() >= global_limit as usize {
            if let Some(oldest) = global.front() {
                retry_after_ms =
                    retry_after_ms.max(window_ms.saturating_sub(now.saturating_sub(*oldest)));
            }
        }
    }
    if retry_after_ms == 0 {
        None
    } else {
        Some(retry_after_ms.div_ceil(1000).max(1))
    }
}

async fn record_pair_failure(state: &Arc<AppState>, ip: IpAddr) {
    let now = now_ms();
    let window_ms = state.config.pairing_rate_limit_window_ms;
    if window_ms == 0 {
        tracing::warn!(%ip, "pairing attempt failed");
        return;
    }
    if state.config.pairing_rate_limit_attempts > 0 {
        let mut failures = state.pair_failures.lock().await;
        let queue = failures.entry(ip).or_default();
        prune_failure_window(queue, now, window_ms);
        queue.push_back(now);
    }
    if state.config.pairing_global_rate_limit_attempts > 0 {
        let mut global = state.pair_global_failures.lock().await;
        prune_failure_window(&mut global, now, window_ms);
        global.push_back(now);
    }
    tracing::warn!(%ip, "pairing attempt failed");
}

async fn clear_pair_failures(state: &Arc<AppState>, ip: IpAddr) {
    state.pair_failures.lock().await.remove(&ip);
}

async fn pair_failure(
    state: &Arc<AppState>,
    ip: IpAddr,
    status: StatusCode,
    code: &str,
    message: &str,
) -> Response {
    record_pair_failure(state, ip).await;
    error_response(status, code, message)
}

pub(crate) async fn auth_status(Extension(device): Extension<AuthDevice>) -> Json<Value> {
    Json(json!({
        "authenticated": true,
        "local": device.local,
        "device_id": device.id,
        "device_name": device.name,
    }))
}

pub(crate) async fn create_pairing_challenge(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
) -> Response {
    if !addr.ip().is_loopback() {
        return error_response(
            StatusCode::FORBIDDEN,
            "loopback_only",
            "pairing challenges can only be created locally",
        );
    }
    let now = now_ms();
    let expires_at = now + state.config.pairing_ttl_ms;
    let mut pairing = state.pairing.write().await;
    pairing.retain(|_, c| c.expires_at > now);
    if pairing.len() >= MAX_ACTIVE_CHALLENGES {
        if let Some(oldest) = pairing
            .values()
            .min_by_key(|c| c.created_at)
            .map(|c| normalize_code(&c.code))
        {
            pairing.remove(&oldest);
        }
    }
    let display_code = loop {
        let candidate = random_code();
        let key = normalize_code(&candidate);
        if let std::collections::hash_map::Entry::Vacant(slot) = pairing.entry(key.clone()) {
            let challenge = PairingChallenge {
                code: candidate.clone(),
                created_at: now,
                expires_at,
            };
            slot.insert(challenge.clone());
            let persist_result = {
                drop(pairing);
                let result = state.save_pairing(&key, &challenge).await;
                if let Some(store) = &state.store {
                    let _ = store.delete_expired_pairing(now).await;
                }
                result
            };
            if let Err(error) = persist_result {
                tracing::error!(error = %error, "failed to persist pairing challenge");
                return error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "persistence_failed",
                    "failed to store pairing challenge",
                );
            }
            state
                .audit(
                    "pairing.challenge_created",
                    None,
                    None,
                    None,
                    None,
                    Some(json!({ "expires_at": expires_at })),
                )
                .await;
            break candidate;
        }
    };
    Json(json!({
        "code": display_code,
        "expires_at": expires_at,
        "ttl_ms": state.config.pairing_ttl_ms,
    }))
    .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct PairCompleteBody {
    pub code: String,
    pub device_name: String,
}

pub(crate) async fn pair_complete(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<PairCompleteBody>,
) -> Response {
    let ip = addr.ip();
    // Serialize pairing completions so concurrent bad-code bursts cannot all
    // pass the rate-limit check before any failure is recorded.
    let _pair_guard = state.pair_attempt_lock.lock().await;
    if let Some(retry_after) = pair_rate_limit_retry_after(&state, ip).await {
        state
            .audit(
                "pairing.rate_limited",
                None,
                None,
                None,
                None,
                Some(json!({ "retry_after_secs": retry_after })),
            )
            .await;
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, retry_after.to_string())],
            Json(json!({
                "error": "rate_limited",
                "message": "too many failed pairing attempts; try again later",
                "retry_after_secs": retry_after,
            })),
        )
            .into_response();
    }
    let device_name = body.device_name.trim();
    if device_name.is_empty()
        || device_name.chars().count() > MAX_DEVICE_NAME_CHARS
        || device_name.chars().any(char::is_control)
    {
        return pair_failure(
            &state,
            ip,
            StatusCode::BAD_REQUEST,
            "invalid_device_name",
            "device_name must be 1-64 printable characters",
        )
        .await;
    }
    let key = normalize_code(&body.code);
    if key.len() != 8 {
        return pair_failure(
            &state,
            ip,
            StatusCode::BAD_REQUEST,
            "invalid_or_expired_code",
            "pairing code is invalid or expired",
        )
        .await;
    }
    let now = now_ms();
    let challenge = {
        let mut pairing = state.pairing.write().await;
        let Some(challenge) = pairing.remove(&key) else {
            drop(pairing);
            return pair_failure(
                &state,
                ip,
                StatusCode::BAD_REQUEST,
                "invalid_or_expired_code",
                "pairing code is invalid or expired",
            )
            .await;
        };
        challenge
    };
    if challenge.expires_at <= now {
        return pair_failure(
            &state,
            ip,
            StatusCode::BAD_REQUEST,
            "invalid_or_expired_code",
            "pairing code is invalid or expired",
        )
        .await;
    }
    if let Err(error) = state.delete_pairing(&key).await {
        tracing::error!(error = %error, "failed to delete consumed pairing challenge");
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "persistence_failed",
            "failed to consume pairing code",
        );
    }

    let token = new_token();
    let device_id = Uuid::new_v4().to_string();
    let device_record = DeviceRecord {
        id: device_id.clone(),
        name: device_name.to_string(),
        created_at: now,
        last_seen_at: now,
        token_hash: hash_token(&token),
    };
    {
        let mut devices = state.devices.write().await;
        if devices.len() >= MAX_ACTIVE_DEVICES {
            if let Some(oldest) = devices
                .values()
                .min_by_key(|d| d.created_at)
                .map(|d| d.id.clone())
            {
                if let Err(error) = state.delete_device(&oldest).await {
                    tracing::error!(error = %error, "failed to persist eviction of oldest device");
                    return error_response(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "persistence_failed",
                        "failed to evict oldest paired device",
                    );
                }
                devices.remove(&oldest);
                let _ = state.revocations.send(oldest);
            }
        }
        if let Err(error) = state.save_device(&device_record).await {
            tracing::error!(error = %error, device_id = %device_id, "failed to persist paired device");
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "persistence_failed",
                "failed to register paired device",
            );
        }
        devices.insert(device_id.clone(), device_record);
    }
    clear_pair_failures(&state, ip).await;
    state
        .audit(
            "device.paired",
            Some(&AuthDevice {
                id: device_id.clone(),
                name: device_name.to_string(),
                local: false,
            }),
            None,
            None,
            None,
            None,
        )
        .await;

    let cookie =
        format!("{DEVICE_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000");
    let cookie_header = HeaderValue::from_str(&cookie).expect("cookie value is ASCII");
    (
        StatusCode::OK,
        [(header::SET_COOKIE, cookie_header)],
        Json(json!({
            "device_id": device_id,
            "device_name": device_name,
            "token_type": "Bearer",
            "token": token,
        })),
    )
        .into_response()
}

pub(crate) async fn list_devices(
    State(state): State<Arc<AppState>>,
    Extension(_device): Extension<AuthDevice>,
) -> Json<Value> {
    let devices = state.devices.read().await;
    let mut list: Vec<PublicDevice> = devices.values().map(DeviceRecord::public).collect();
    drop(devices);
    list.sort_by_key(|d| std::cmp::Reverse(d.created_at));
    Json(json!({ "devices": list }))
}

pub(crate) async fn revoke_device(
    State(state): State<Arc<AppState>>,
    Extension(device): Extension<AuthDevice>,
    Path(id): Path<String>,
) -> Response {
    if !device.local && device.id != id {
        return error_response(
            StatusCode::FORBIDDEN,
            "forbidden",
            "devices may only revoke themselves unless local",
        );
    }
    let removed = state.devices.write().await.remove(&id);
    let Some(removed_record) = removed else {
        return error_response(
            StatusCode::NOT_FOUND,
            "device_not_found",
            "device not found",
        );
    };
    if let Err(error) = state.delete_device(&id).await {
        tracing::error!(error = %error, device_id = %id, "failed to persist device revocation");
        state
            .devices
            .write()
            .await
            .insert(id.clone(), removed_record);
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "persistence_failed",
            "failed to persist device revocation",
        );
    }
    let _ = state.revocations.send(id.clone());
    state
        .audit(
            "device.revoked",
            Some(&device),
            None,
            None,
            None,
            Some(json!({ "revoked_device_id": id, "local": device.local })),
        )
        .await;
    if device.id == id {
        let clear = format!("{DEVICE_COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
        let header_value = HeaderValue::from_str(&clear).expect("cookie clear header is ASCII");
        return (StatusCode::NO_CONTENT, [(header::SET_COOKIE, header_value)]).into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}
