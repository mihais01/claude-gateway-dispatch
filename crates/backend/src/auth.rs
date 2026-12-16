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
use std::net::SocketAddr;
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
    let device = {
        let mut devices = state.devices.write().await;
        let Some(record) = devices.values_mut().find(|d| d.token_hash == token_hash) else {
            return unauthorized();
        };
        record.last_seen_at = now;
        AuthDevice {
            id: record.id.clone(),
            name: record.name.clone(),
            local: false,
        }
    };
    req.extensions_mut().insert(device);
    next.run(req).await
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
        if let std::collections::hash_map::Entry::Vacant(slot) = pairing.entry(key) {
            slot.insert(PairingChallenge {
                code: candidate.clone(),
                created_at: now,
                expires_at,
            });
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
    Json(body): Json<PairCompleteBody>,
) -> Response {
    let device_name = body.device_name.trim();
    if device_name.is_empty()
        || device_name.chars().count() > MAX_DEVICE_NAME_CHARS
        || device_name.chars().any(char::is_control)
    {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_device_name",
            "device_name must be 1-64 printable characters",
        );
    }
    let key = normalize_code(&body.code);
    if key.len() != 8 {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_or_expired_code",
            "pairing code is invalid or expired",
        );
    }
    let now = now_ms();
    let challenge = {
        let mut pairing = state.pairing.write().await;
        let Some(challenge) = pairing.remove(&key) else {
            return error_response(
                StatusCode::BAD_REQUEST,
                "invalid_or_expired_code",
                "pairing code is invalid or expired",
            );
        };
        challenge
    };
    if challenge.expires_at <= now {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_or_expired_code",
            "pairing code is invalid or expired",
        );
    }

    let token = new_token();
    let device_id = Uuid::new_v4().to_string();
    {
        let mut devices = state.devices.write().await;
        if devices.len() >= MAX_ACTIVE_DEVICES {
            if let Some(oldest) = devices
                .values()
                .min_by_key(|d| d.created_at)
                .map(|d| d.id.clone())
            {
                devices.remove(&oldest);
                let _ = state.revocations.send(oldest);
            }
        }
        devices.insert(
            device_id.clone(),
            DeviceRecord {
                id: device_id.clone(),
                name: device_name.to_string(),
                created_at: now,
                last_seen_at: now,
                token_hash: hash_token(&token),
            },
        );
    }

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
    let removed = state.devices.write().await.remove(&id).is_some();
    if !removed {
        return error_response(
            StatusCode::NOT_FOUND,
            "device_not_found",
            "device not found",
        );
    }
    let _ = state.revocations.send(id.clone());
    if device.id == id {
        let clear = format!("{DEVICE_COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0");
        let header_value = HeaderValue::from_str(&clear).expect("cookie clear header is ASCII");
        return (StatusCode::NO_CONTENT, [(header::SET_COOKIE, header_value)]).into_response();
    }
    StatusCode::NO_CONTENT.into_response()
}
