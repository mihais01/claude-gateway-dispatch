//! Phone attachment uploads stored under the workstation data directory.

use crate::model::*;
use crate::state::{now_ms, AppState};
use crate::titles::regular_file_metadata;
use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

pub(crate) const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;
pub(crate) const MAX_ATTACHMENTS_PER_PROMPT: usize = 5;
const ATTACHMENT_TTL_MS: u64 = 7 * 24 * 3600 * 1000;

#[derive(Debug)]
pub(crate) enum AttachmentError {
    Unavailable,
    Invalid(String),
    SessionNotFound,
    SessionClosed,
    NotFound,
    TooLarge,
    Io,
}

impl AttachmentError {
    pub(crate) fn response(self) -> Response {
        let (status, code, message): (StatusCode, &str, String) = match self {
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "attachments_unavailable",
                "attachment storage is not configured".to_string(),
            ),
            Self::Invalid(message) => (StatusCode::BAD_REQUEST, "invalid_attachment", message),
            Self::SessionNotFound => (
                StatusCode::NOT_FOUND,
                "session_not_found",
                "session not found".to_string(),
            ),
            Self::SessionClosed => (
                StatusCode::CONFLICT,
                "session_closed",
                "session is closed and cannot accept attachments".to_string(),
            ),
            Self::NotFound => (
                StatusCode::NOT_FOUND,
                "attachment_not_found",
                "attachment not found".to_string(),
            ),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "attachment_too_large",
                "attachment exceeds the maximum size".to_string(),
            ),
            Self::Io => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "attachment_io_failed",
                "attachment storage failed".to_string(),
            ),
        };
        (status, Json(json!({ "error": code, "message": message }))).into_response()
    }
}

fn root_dir(state: &AppState) -> Option<PathBuf> {
    let configured = state.config.uploads_dir.clone()?;
    Some(std::path::absolute(&configured).unwrap_or(configured))
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn bidi(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

pub(crate) fn sanitize_filename(raw: &str) -> String {
    let basename = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let cleaned: String = basename
        .chars()
        .filter(|c| !c.is_control() && !bidi(*c) && *c != '\u{0000}')
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

pub(crate) fn sniff_media_type(declared: &str, bytes: &[u8]) -> String {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png".to_string();
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg".to_string();
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif".to_string();
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp".to_string();
    }
    if bytes.starts_with(b"%PDF-") {
        return "application/pdf".to_string();
    }
    let declared = declared
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if declared.starts_with("text/")
        || matches!(
            declared.as_str(),
            "application/json" | "application/xml" | "application/yaml" | "application/x-yaml"
        )
    {
        return if declared.contains("charset") {
            declared
        } else {
            format!("{declared}; charset=utf-8")
        };
    }
    "application/octet-stream".to_string()
}

pub(crate) fn inline_safe(media_type: &str) -> bool {
    matches!(
        media_type.split(';').next().unwrap_or("").trim(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

pub(crate) fn content_disposition(filename: &str, inline: bool) -> String {
    let kind = if inline { "inline" } else { "attachment" };
    let ascii: String = filename
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let fallback = if ascii.trim().is_empty() {
        "file".to_string()
    } else {
        ascii.trim().to_string()
    };
    format!(
        "{kind}; filename=\"{fallback}\"; filename*=UTF-8''{}",
        percent_encode(filename)
    )
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn decode_base64(data: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(data)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(data))
        .ok()
}

fn sidecar_path(root: &FsPath, id: &str) -> PathBuf {
    root.join(format!("{id}.json"))
}

fn blob_path(root: &FsPath, id: &str) -> PathBuf {
    root.join(id)
}

async fn session_can_receive(
    state: &Arc<AppState>,
    session_id: &str,
) -> Result<(), AttachmentError> {
    let inner = state.inner.read().await;
    let Some(session) = inner.sessions.get(session_id) else {
        return Err(AttachmentError::SessionNotFound);
    };
    if matches!(
        session.state,
        SessionState::Closed | SessionState::Disconnected
    ) {
        return Err(AttachmentError::SessionClosed);
    }
    Ok(())
}

async fn write_attachment(
    state: &Arc<AppState>,
    session_id: String,
    filename: String,
    media_type: String,
    bytes: Vec<u8>,
) -> Result<AttachmentInfo, AttachmentError> {
    let root = root_dir(state).ok_or(AttachmentError::Unavailable)?;
    tokio::fs::create_dir_all(&root)
        .await
        .map_err(|_| AttachmentError::Io)?;
    let id = Uuid::new_v4().to_string();
    let created_at = now_ms();
    let info = AttachmentInfo {
        id: id.clone(),
        session_id,
        filename,
        media_type,
        size_bytes: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
        created_at,
        expires_at: created_at + ATTACHMENT_TTL_MS,
    };
    let part = root.join(format!("{id}.part"));
    let blob = blob_path(&root, &id);
    let sidecar = sidecar_path(&root, &id);
    if tokio::fs::write(&part, &bytes).await.is_err() {
        return Err(AttachmentError::Io);
    }
    if tokio::fs::rename(&part, &blob).await.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(AttachmentError::Io);
    }
    let meta = serde_json::to_vec(&info).map_err(|_| AttachmentError::Io)?;
    if tokio::fs::write(&sidecar, meta).await.is_err() {
        let _ = tokio::fs::remove_file(&blob).await;
        return Err(AttachmentError::Io);
    }
    Ok(info)
}

pub(crate) async fn load_attachment(
    state: &Arc<AppState>,
    session_id: &str,
    id: &str,
) -> Result<AttachmentInfo, AttachmentError> {
    if !safe_id(id) {
        return Err(AttachmentError::NotFound);
    }
    let root = root_dir(state).ok_or(AttachmentError::Unavailable)?;
    let text = tokio::fs::read_to_string(sidecar_path(&root, id))
        .await
        .map_err(|_| AttachmentError::NotFound)?;
    let info: AttachmentInfo =
        serde_json::from_str(&text).map_err(|_| AttachmentError::NotFound)?;
    if info.id != id || !safe_id(&info.id) {
        return Err(AttachmentError::NotFound);
    }
    if info.session_id != session_id || info.expires_at < now_ms() {
        return Err(AttachmentError::NotFound);
    }
    let blob = blob_path(&root, &info.id);
    if regular_file_metadata(&blob).is_none() {
        return Err(AttachmentError::NotFound);
    }
    Ok(info)
}

pub(crate) async fn read_attachment_bytes(
    state: &Arc<AppState>,
    session_id: &str,
    id: &str,
) -> Result<(AttachmentInfo, Vec<u8>), AttachmentError> {
    let info = load_attachment(state, session_id, id).await?;
    let root = root_dir(state).ok_or(AttachmentError::Unavailable)?;
    let blob = blob_path(&root, &info.id);
    let bytes = tokio::fs::read(&blob)
        .await
        .map_err(|_| AttachmentError::NotFound)?;
    if bytes.len() as u64 != info.size_bytes {
        return Err(AttachmentError::NotFound);
    }
    Ok((info, bytes))
}

pub(crate) async fn load_attachments_for_prompt(
    state: &Arc<AppState>,
    session_id: &str,
    ids: &[String],
) -> Result<Vec<(AttachmentInfo, PathBuf)>, AttachmentError> {
    if ids.len() > MAX_ATTACHMENTS_PER_PROMPT {
        return Err(AttachmentError::Invalid(format!(
            "at most {MAX_ATTACHMENTS_PER_PROMPT} attachments are allowed per prompt"
        )));
    }
    let root = root_dir(state).ok_or(AttachmentError::Unavailable)?;
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        let trimmed = id.trim();
        if trimmed.is_empty() || !seen.insert(trimmed.to_string()) {
            continue;
        }
        let info = load_attachment(state, session_id, trimmed).await?;
        let path = blob_path(&root, &info.id);
        let meta = std::fs::symlink_metadata(&path).map_err(|_| AttachmentError::NotFound)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(AttachmentError::NotFound);
            }
        }
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(AttachmentError::NotFound);
        }
        result.push((info, path));
    }
    Ok(result)
}

pub async fn cleanup_expired_attachments(state: &Arc<AppState>) {
    let Some(root) = root_dir(state) else {
        return;
    };
    let now = now_ms();
    let Ok(mut entries) = tokio::fs::read_dir(&root).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = tokio::fs::read_to_string(&path).await else {
            continue;
        };
        let Ok(info) = serde_json::from_str::<AttachmentInfo>(&text) else {
            continue;
        };
        if !safe_id(&info.id)
            || path.file_name().and_then(|name| name.to_str()) != Some(&format!("{}.json", info.id))
        {
            continue;
        }
        if info.expires_at >= now {
            continue;
        }
        let _ = tokio::fs::remove_file(blob_path(&root, &info.id)).await;
        let _ = tokio::fs::remove_file(&path).await;
    }
}

pub(crate) fn prompt_manifest(attachments: &[(AttachmentInfo, PathBuf)]) -> String {
    let mut out = String::from("\n\nAttached files (local workstation paths):\n");
    for (info, path) in attachments {
        out.push_str(&format!(
            "- {} ({}, {} bytes): {}\n",
            info.filename,
            info.media_type,
            info.size_bytes,
            path.display()
        ));
    }
    out
}

#[derive(Debug, Deserialize)]
pub(crate) struct UploadQuery {
    pub filename: Option<String>,
}

pub(crate) async fn upload_attachment(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(error) = session_can_receive(&state, &session_id).await {
        return error.response();
    }
    if body.is_empty() {
        return AttachmentError::Invalid("attachment must not be empty".to_string()).response();
    }
    if body.len() > MAX_UPLOAD_BYTES {
        return AttachmentError::TooLarge.response();
    }
    let filename = sanitize_filename(query.filename.as_deref().unwrap_or("file"));
    let declared = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("application/octet-stream");
    let media_type = sniff_media_type(declared, &body);
    match write_attachment(&state, session_id, filename, media_type, body.to_vec()).await {
        Ok(info) => (StatusCode::CREATED, Json(json!({ "attachment": info }))).into_response(),
        Err(error) => error.response(),
    }
}

pub(crate) async fn get_attachment(
    State(state): State<Arc<AppState>>,
    Path((session_id, attachment_id)): Path<(String, String)>,
) -> Response {
    match read_attachment_bytes(&state, &session_id, &attachment_id).await {
        Ok((info, bytes)) => binary_response(&bytes, &info.media_type, &info.filename),
        Err(error) => error.response(),
    }
}

pub(crate) fn binary_response(bytes: &[u8], media_type: &str, filename: &str) -> Response {
    let safe_inline = inline_safe(media_type);
    let content_type = if safe_inline {
        media_type
            .split(';')
            .next()
            .unwrap_or(media_type)
            .trim()
            .to_string()
    } else {
        "application/octet-stream".to_string()
    };
    let disposition = content_disposition(filename, safe_inline);
    let mut response = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, disposition)
        .header("x-content-type-options", "nosniff")
        .header("content-security-policy", "default-src 'none'; sandbox")
        .header(header::CACHE_CONTROL, "private, no-store")
        .body(Body::from(bytes.to_vec()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    if let Ok(value) = HeaderValue::from_str(&filename.replace(['\r', '\n'], " ")) {
        response.headers_mut().insert("x-attachment-name", value);
    }
    response
}
