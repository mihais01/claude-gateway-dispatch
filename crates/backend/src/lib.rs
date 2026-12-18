//! Claude Remote Control backend library (Step 3 vertical slice).
//!
//! Local listener: hook ingestion, local dashboard/API, pairing challenge
//! creation, device administration. Remote listener: public dashboard shell,
//! health, pairing completion, and authenticated session/interaction/prompt APIs.
//! State is in memory for this step; persistence arrives in Step 4.

mod api;
mod attachments;
mod auth;
mod automation;
mod config;
mod conversation;
mod hooks;
mod interactions;
mod model;
mod notifications;
mod prompts;
mod session_admin;
mod state;
mod store;
mod titles;

pub use attachments::cleanup_expired_attachments;
pub use auth::AuthDevice;
pub use automation::CommandPromptSubmitter;
pub use config::{default_dirs, load_config, resolve_config, EffectiveConfig, FileConfig};
pub use interactions::expire_interactions;
pub use model::{
    AttachmentInfo, AuditEntry, ConversationBlock, ConversationItem, ConversationPage, Event,
    Interaction, InteractionStatus, MediaRef, NotificationDeliveryStatus, NotificationPriority,
    NotificationRecord, NotificationSettings, PendingInteraction, PromptRecord, PromptStatus,
    PublicDevice, Session, SessionNotificationPrefs, SessionState,
};
pub use notifications::{
    build_notification_provider, NoopNotificationProvider, NotificationMessage,
    NotificationProvider, NotificationReceipt, NtfyProvider,
};
pub use prompts::{
    ArchiveSessionRequest, CreateSessionRequest, PromptSubmissionRequest, PromptSubmitOutcome,
    PromptSubmitter, UnavailablePromptSubmitter,
};
pub use state::{
    new_state, new_state_with, new_state_with_notifications, open_persistent_state,
    open_persistent_state_with_notifications, AppState, Config, DeviceRecord, InteractionDecision,
    PairingChallenge,
};
pub use titles::refresh_session_titles;

use api::{
    apple_touch_icon, auth_status, create_pairing_challenge, dashboard, favicon_ico, favicon_svg,
    get_conversation, get_interaction, get_prompt, get_session, health, icon_192, icon_512,
    icon_maskable_512, ingest_hook, list_audit, list_devices, list_session_prompts, list_sessions,
    pair_complete, respond_interaction, revoke_device, sse_events, submit_prompt, web_manifest,
    ws_events,
};
use axum::{
    extract::{DefaultBodyLimit, Extension},
    middleware,
    routing::{delete, get, post, put},
    Router,
};
use interactions::list_interactions;
use notifications::{
    get_notification_settings, list_notifications, put_notification_settings,
    put_session_notification_settings, send_test_notification,
};
use session_admin::{archive_session, create_session, list_projects};
use std::sync::Arc;

/// Local listener router: full local control surface with no device auth.
pub fn build_local_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(dashboard))
        .route("/favicon.ico", get(favicon_ico))
        .route("/favicon.svg", get(favicon_svg))
        .route("/apple-touch-icon.png", get(apple_touch_icon))
        .route("/icons/icon-192.png", get(icon_192))
        .route("/icons/icon-512.png", get(icon_512))
        .route("/icons/icon-maskable-512.png", get(icon_maskable_512))
        .route("/manifest.webmanifest", get(web_manifest))
        .route("/api/v1/health", get(health))
        .route("/api/v1/auth/status", get(auth_status))
        .route("/api/v1/sessions", get(list_sessions).post(create_session))
        .route("/api/v1/sessions/{id}", get(get_session))
        .route("/api/v1/sessions/{id}/archive", post(archive_session))
        .route("/api/v1/projects", get(list_projects))
        .route("/api/v1/sessions/{id}/conversation", get(get_conversation))
        .route(
            "/api/v1/sessions/{id}/attachments",
            post(attachments::upload_attachment).layer(DefaultBodyLimit::max(
                attachments::MAX_UPLOAD_BYTES + 64 * 1024,
            )),
        )
        .route(
            "/api/v1/sessions/{id}/attachments/{attachment_id}",
            get(attachments::get_attachment),
        )
        .route(
            "/api/v1/sessions/{id}/media/{media_id}",
            get(conversation::get_conversation_media),
        )
        .route(
            "/api/v1/sessions/{id}/prompts",
            get(list_session_prompts).post(submit_prompt),
        )
        .route("/api/v1/prompts/{id}", get(get_prompt))
        .route("/api/v1/interactions", get(list_interactions))
        .route("/api/v1/interactions/{id}", get(get_interaction))
        .route(
            "/api/v1/interactions/{id}/respond",
            post(respond_interaction),
        )
        .route("/api/v1/events", get(sse_events))
        .route("/api/v1/ws", get(ws_events))
        .route("/api/v1/audit", get(list_audit))
        .route("/api/v1/notifications", get(list_notifications))
        .route(
            "/api/v1/notifications/settings",
            get(get_notification_settings).put(put_notification_settings),
        )
        .route("/api/v1/notifications/test", post(send_test_notification))
        .route(
            "/api/v1/sessions/{id}/notifications",
            put(put_session_notification_settings),
        )
        .route("/api/v1/hooks/ingest", post(ingest_hook))
        .route("/api/v1/pairing/challenges", post(create_pairing_challenge))
        .route("/api/v1/devices", get(list_devices))
        .route("/api/v1/devices/{id}", delete(revoke_device))
        .layer(Extension(AuthDevice::local()))
        .layer(middleware::from_fn(auth::enforce_same_origin))
        .with_state(state)
}

/// Remote-facing router: public dashboard/pairing shell plus auth-protected APIs.
/// Hook ingestion is deliberately absent.
pub fn build_remote_router(state: Arc<AppState>) -> Router {
    let protected: Router<Arc<AppState>> = Router::new()
        .route("/api/v1/auth/status", get(auth_status))
        .route("/api/v1/sessions", get(list_sessions).post(create_session))
        .route("/api/v1/sessions/{id}", get(get_session))
        .route("/api/v1/sessions/{id}/archive", post(archive_session))
        .route("/api/v1/projects", get(list_projects))
        .route("/api/v1/sessions/{id}/conversation", get(get_conversation))
        .route(
            "/api/v1/sessions/{id}/attachments",
            post(attachments::upload_attachment).layer(DefaultBodyLimit::max(
                attachments::MAX_UPLOAD_BYTES + 64 * 1024,
            )),
        )
        .route(
            "/api/v1/sessions/{id}/attachments/{attachment_id}",
            get(attachments::get_attachment),
        )
        .route(
            "/api/v1/sessions/{id}/media/{media_id}",
            get(conversation::get_conversation_media),
        )
        .route(
            "/api/v1/sessions/{id}/prompts",
            get(list_session_prompts).post(submit_prompt),
        )
        .route("/api/v1/prompts/{id}", get(get_prompt))
        .route("/api/v1/interactions", get(list_interactions))
        .route("/api/v1/interactions/{id}", get(get_interaction))
        .route(
            "/api/v1/interactions/{id}/respond",
            post(respond_interaction),
        )
        .route("/api/v1/devices", get(list_devices))
        .route("/api/v1/devices/{id}", delete(revoke_device))
        .route("/api/v1/events", get(sse_events))
        .route("/api/v1/ws", get(ws_events))
        .route("/api/v1/audit", get(list_audit))
        .route("/api/v1/notifications", get(list_notifications))
        .route(
            "/api/v1/notifications/settings",
            get(get_notification_settings).put(put_notification_settings),
        )
        .route("/api/v1/notifications/test", post(send_test_notification))
        .route(
            "/api/v1/sessions/{id}/notifications",
            put(put_session_notification_settings),
        )
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_auth,
        ));

    Router::new()
        .route("/", get(dashboard))
        .route("/favicon.ico", get(favicon_ico))
        .route("/favicon.svg", get(favicon_svg))
        .route("/apple-touch-icon.png", get(apple_touch_icon))
        .route("/icons/icon-192.png", get(icon_192))
        .route("/icons/icon-512.png", get(icon_512))
        .route("/icons/icon-maskable-512.png", get(icon_maskable_512))
        .route("/manifest.webmanifest", get(web_manifest))
        .route("/api/v1/health", get(health))
        .route("/api/v1/pair/complete", post(pair_complete))
        .merge(protected)
        .layer(middleware::from_fn(auth::enforce_same_origin))
        .with_state(state)
}

/// Compatibility helper: `true` builds the local router, `false` the remote router.
pub fn build_router(state: Arc<AppState>, allow_ingest: bool) -> Router {
    if allow_ingest {
        build_local_router(state)
    } else {
        build_remote_router(state)
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use serde_json::json;
    use state::{preview, project_name, tool_summary};

    #[test]
    fn preview_collapses_whitespace_and_truncates_on_char_boundaries() {
        assert_eq!(preview("  hello\n  world  ", 50), "hello world");
        assert_eq!(preview("abcdef", 3), "abc…");
        assert_eq!(preview("ăâîșț", 2), "ăâ…");
    }

    #[test]
    fn project_name_uses_last_path_component() {
        assert_eq!(project_name(r"C:\\work\\demo-project"), "demo-project");
        assert_eq!(project_name("/home/user/demo-project/"), "demo-project");
        assert_eq!(project_name(""), "unknown-project");
    }

    #[test]
    fn tool_summary_picks_relevant_input_field() {
        assert_eq!(
            tool_summary("Bash", &json!({"command": "echo ok"})),
            "Bash: echo ok"
        );
        assert_eq!(
            tool_summary("Edit", &json!({"file_path": "src/main.rs"})),
            "Edit: src/main.rs"
        );
        assert_eq!(
            tool_summary("Grep", &json!({"pattern": "fn main"})),
            "Grep: fn main"
        );
        assert_eq!(tool_summary("Custom", &json!({})), "Custom");
    }
}
