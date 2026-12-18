//! SQLite persistence layer (SQLx + embedded migrations).

use crate::model::*;
use crate::state::{DeviceRecord, PairingChallenge};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

pub struct LoadedState {
    pub sessions: Vec<Session>,
    pub events: Vec<Event>,
    pub max_seq: u64,
    pub interactions: Vec<Interaction>,
    pub prompts: Vec<PromptRecord>,
    pub devices: Vec<DeviceRecord>,
    pub pairing: Vec<PairingChallenge>,
    pub audit: Vec<AuditEntry>,
    pub audit_max_id: i64,
}

#[derive(Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
}

fn map_err(context: &str, error: impl std::fmt::Display) -> String {
    format!("{context}: {error}")
}

fn parse_detail(value: Option<String>) -> Result<Option<Value>, String> {
    match value {
        Some(text) if !text.trim().is_empty() => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| map_err("invalid JSON detail", e)),
        _ => Ok(None),
    }
}

fn session_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<Session, String> {
    let pending_json: Option<String> = row
        .try_get("pending_interaction")
        .map_err(|e| map_err("session pending_interaction", e))?;
    let pending_interaction = match pending_json {
        Some(text) if !text.trim().is_empty() => Some(
            serde_json::from_str::<PendingInteraction>(&text)
                .map_err(|e| map_err("invalid pending_interaction JSON", e))?,
        ),
        _ => None,
    };
    Ok(Session {
        id: row.get("id"),
        title: row.get("title"),
        project: row.get("project"),
        cwd: row.get("cwd"),
        state: SessionState::parse(&row.get::<String, _>("state")),
        created_at: row.get::<i64, _>("created_at") as u64,
        last_activity: row.get::<i64, _>("last_activity") as u64,
        last_prompt: row.get("last_prompt"),
        last_assistant: row.get("last_assistant"),
        current_tool: row.get("current_tool"),
        pending_interaction,
        archived: row.get::<i64, _>("archived") != 0,
        transcript_path: row.get("transcript_path"),
    })
}

fn event_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<Event, String> {
    let detail: Option<String> = row
        .try_get("detail")
        .map_err(|e| map_err("event detail", e))?;
    Ok(Event {
        seq: row.get::<i64, _>("seq") as u64,
        ts_ms: row.get::<i64, _>("ts_ms") as u64,
        session_id: row.get("session_id"),
        kind: row.get("kind"),
        summary: row.get("summary"),
        detail: parse_detail(detail)?,
    })
}

fn interaction_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<Interaction, String> {
    let tool_input: String = row.get("tool_input");
    let tool_input: Value =
        serde_json::from_str(&tool_input).map_err(|e| map_err("interaction tool_input JSON", e))?;
    let suggestions: Option<String> = row
        .try_get("permission_suggestions")
        .map_err(|e| map_err("interaction permission_suggestions", e))?;
    let permission_suggestions = match suggestions {
        Some(text) if !text.trim().is_empty() => Some(
            serde_json::from_str::<Value>(&text)
                .map_err(|e| map_err("interaction permission_suggestions JSON", e))?,
        ),
        _ => None,
    };
    Ok(Interaction {
        id: row.get("id"),
        session_id: row.get("session_id"),
        project: row.get("project"),
        session_title: row.get("session_title"),
        kind: row.get("kind"),
        tool_name: row.get("tool_name"),
        tool_input,
        permission_suggestions,
        summary: row.get("summary"),
        created_at: row.get::<i64, _>("created_at") as u64,
        expires_at: row.get::<i64, _>("expires_at") as u64,
        status: InteractionStatus::parse(&row.get::<String, _>("status")),
        resolved_at: row.get::<Option<i64>, _>("resolved_at").map(|v| v as u64),
        resolved_by: row.get("resolved_by"),
        resolved_by_name: row.get("resolved_by_name"),
        decision_message: row.get("decision_message"),
    })
}

fn prompt_from_row(row: &sqlx::sqlite::SqliteRow) -> PromptRecord {
    let attachments_json: String = row
        .try_get("attachments_json")
        .unwrap_or_else(|_| "[]".to_string());
    let attachments: Vec<AttachmentInfo> =
        serde_json::from_str(&attachments_json).unwrap_or_default();
    PromptRecord {
        id: row.get("id"),
        session_id: row.get("session_id"),
        client_request_id: row.get("client_request_id"),
        prompt: row.get("prompt"),
        status: PromptStatus::parse(&row.get::<String, _>("status")),
        created_at: row.get::<i64, _>("created_at") as u64,
        updated_at: row.get::<i64, _>("updated_at") as u64,
        submitted_at: row.get::<Option<i64>, _>("submitted_at").map(|v| v as u64),
        confirmed_at: row.get::<Option<i64>, _>("confirmed_at").map(|v| v as u64),
        claude_prompt_id: row.get("claude_prompt_id"),
        error: row.get("error"),
        detail: row.get("detail"),
        attachments,
    }
}

const MIGRATION_V1: &str = include_str!("../migrations/0001_initial.sql");
const MIGRATION_V2: &str = include_str!("../migrations/0002_notifications.sql");
const MIGRATION_V3: &str = include_str!("../migrations/0003_attachments.sql");
const MIGRATION_V4: &str = include_str!("../migrations/0004_session_archived.sql");

async fn run_migrations(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY NOT NULL, applied_at INTEGER NOT NULL)",
    )
    .execute(pool)
    .await
    .map_err(|e| map_err("create schema_migrations", e))?;
    let migrations: [(i64, &str); 4] = [
        (1, MIGRATION_V1),
        (2, MIGRATION_V2),
        (3, MIGRATION_V3),
        (4, MIGRATION_V4),
    ];
    for (version, sql) in migrations {
        let applied: Option<i64> =
            sqlx::query_scalar("SELECT version FROM schema_migrations WHERE version = ?")
                .bind(version)
                .fetch_optional(pool)
                .await
                .map_err(|e| map_err("read schema migrations", e))?;
        if applied.is_some() {
            continue;
        }
        let mut transaction = pool
            .begin()
            .await
            .map_err(|e| map_err("begin migration transaction", e))?;
        sqlx::raw_sql(sql)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_err(&format!("apply migration {version}"), e))?;
        sqlx::query("INSERT INTO schema_migrations (version, applied_at) VALUES (?, ?)")
            .bind(version)
            .bind(crate::state::now_ms() as i64)
            .execute(&mut *transaction)
            .await
            .map_err(|e| map_err(&format!("record migration {version}"), e))?;
        transaction
            .commit()
            .await
            .map_err(|e| map_err(&format!("commit migration {version}"), e))?;
    }
    Ok(())
}

fn audit_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<AuditEntry, String> {
    let detail: Option<String> = row
        .try_get("detail")
        .map_err(|e| map_err("audit detail", e))?;
    Ok(AuditEntry {
        id: row.get("id"),
        ts_ms: row.get::<i64, _>("ts_ms") as u64,
        action: row.get("action"),
        actor_device_id: row.get("actor_device_id"),
        actor_device_name: row.get("actor_device_name"),
        session_id: row.get("session_id"),
        interaction_id: row.get("interaction_id"),
        prompt_id: row.get("prompt_id"),
        detail: parse_detail(detail)?,
    })
}

fn notification_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<NotificationRecord, String> {
    let tags_text: String = row.get("tags");
    let tags: Vec<String> =
        serde_json::from_str(&tags_text).map_err(|e| map_err("notification tags JSON", e))?;
    let actions_text: String = row.get("actions");
    let actions: Vec<Value> =
        serde_json::from_str(&actions_text).map_err(|e| map_err("notification actions JSON", e))?;
    Ok(NotificationRecord {
        id: row.get("id"),
        dedupe_key: row.get("dedupe_key"),
        session_id: row.get("session_id"),
        interaction_id: row.get("interaction_id"),
        kind: row.get("kind"),
        title: row.get("title"),
        body: row.get("body"),
        priority: NotificationPriority::parse_u8(row.get::<i64, _>("priority") as u8),
        tags,
        click_url: row.get("click_url"),
        actions,
        status: NotificationDeliveryStatus::parse(&row.get::<String, _>("status")),
        attempts: row.get::<i64, _>("attempts") as u32,
        created_at: row.get::<i64, _>("created_at") as u64,
        updated_at: row.get::<i64, _>("updated_at") as u64,
        sent_at: row.get::<Option<i64>, _>("sent_at").map(|v| v as u64),
        error: row.get("error"),
        reason: row.get("reason"),
    })
}

impl SqliteStore {
    pub async fn connect(path: &Path) -> Result<Arc<Self>, String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    map_err(
                        &format!("create database directory {}", parent.display()),
                        e,
                    )
                })?;
            }
        }
        let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
        let options = SqliteConnectOptions::from_str(&url)
            .map_err(|e| map_err("invalid SQLite path", e))?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5))
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .acquire_timeout(Duration::from_secs(5))
            .connect_with(options)
            .await
            .map_err(|e| map_err(&format!("open database {}", path.display()), e))?;
        run_migrations(&pool).await?;
        Ok(Arc::new(Self { pool }))
    }

    pub async fn health_check(&self) -> Result<(), String> {
        sqlx::query_scalar::<_, i64>("SELECT 1")
            .fetch_one(&self.pool)
            .await
            .map(|_| ())
            .map_err(|e| map_err("database health check", e))
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }

    pub async fn load_all(&self) -> Result<LoadedState, String> {
        let session_rows = sqlx::query(
            "SELECT id, title, project, cwd, state, created_at, last_activity, last_prompt, \
             last_assistant, current_tool, pending_interaction, archived, transcript_path FROM sessions \
             ORDER BY last_activity DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load sessions", e))?;
        let mut sessions = Vec::with_capacity(session_rows.len());
        for row in &session_rows {
            sessions.push(session_from_row(row)?);
        }

        let max_seq: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(seq), 0) FROM events")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_err("load max event sequence", e))?;
        let recent_rows = sqlx::query(
            "SELECT seq, ts_ms, session_id, kind, summary, detail FROM events \
             ORDER BY seq DESC LIMIT 500",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load events", e))?;
        let mut events = Vec::with_capacity(recent_rows.len());
        for row in &recent_rows {
            events.push(event_from_row(row)?);
        }
        events.reverse();

        let interaction_rows = sqlx::query(
            "SELECT id, session_id, project, session_title, kind, tool_name, tool_input, \
             permission_suggestions, summary, created_at, expires_at, status, resolved_at, \
             resolved_by, resolved_by_name, decision_message FROM interactions \
             ORDER BY created_at DESC LIMIT 1000",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load interactions", e))?;
        let mut interactions = Vec::with_capacity(interaction_rows.len());
        for row in &interaction_rows {
            interactions.push(interaction_from_row(row)?);
        }

        let prompt_rows = sqlx::query(
            "SELECT id, session_id, client_request_id, prompt, status, created_at, updated_at, \
             submitted_at, confirmed_at, claude_prompt_id, error, detail, attachments_json FROM prompts \
             ORDER BY created_at DESC LIMIT 1000",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load prompts", e))?;
        let prompts = prompt_rows.iter().map(prompt_from_row).collect();

        let device_rows = sqlx::query(
            "SELECT id, name, token_hash, created_at, last_seen_at FROM devices ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load devices", e))?;
        let devices = device_rows
            .iter()
            .map(|row| DeviceRecord {
                id: row.get("id"),
                name: row.get("name"),
                created_at: row.get::<i64, _>("created_at") as u64,
                last_seen_at: row.get::<i64, _>("last_seen_at") as u64,
                token_hash: row.get("token_hash"),
            })
            .collect();

        let pairing_rows = sqlx::query(
            "SELECT code, created_at, expires_at FROM pairing_challenges ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load pairing challenges", e))?;
        let pairing = pairing_rows
            .iter()
            .map(|row| PairingChallenge {
                code: row.get("code"),
                created_at: row.get::<i64, _>("created_at") as u64,
                expires_at: row.get::<i64, _>("expires_at") as u64,
            })
            .collect();

        let audit_rows = sqlx::query(
            "SELECT id, ts_ms, action, actor_device_id, actor_device_name, session_id, \
             interaction_id, prompt_id, detail FROM audit_log ORDER BY id DESC LIMIT 500",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load audit log", e))?;
        let mut audit = Vec::with_capacity(audit_rows.len());
        for row in &audit_rows {
            audit.push(audit_from_row(row)?);
        }
        audit.reverse();
        let audit_max_id: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM audit_log")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| map_err("load audit max id", e))?;

        Ok(LoadedState {
            sessions,
            events,
            max_seq: max_seq as u64,
            interactions,
            prompts,
            devices,
            pairing,
            audit,
            audit_max_id,
        })
    }

    pub async fn save_session(&self, session: &Session) -> Result<(), String> {
        let pending = match &session.pending_interaction {
            Some(value) => Some(
                serde_json::to_string(value)
                    .map_err(|e| map_err("serialize pending interaction", e))?,
            ),
            None => None,
        };
        sqlx::query(
            "INSERT INTO sessions (id, title, project, cwd, state, created_at, last_activity, \
             last_prompt, last_assistant, current_tool, pending_interaction, transcript_path, archived, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, project=excluded.project, \
             cwd=excluded.cwd, state=excluded.state, last_activity=excluded.last_activity, \
             last_prompt=excluded.last_prompt, last_assistant=excluded.last_assistant, \
             current_tool=excluded.current_tool, pending_interaction=excluded.pending_interaction, \
             transcript_path=excluded.transcript_path, archived=excluded.archived, \
             updated_at=excluded.updated_at",
        )
        .bind(&session.id)
        .bind(&session.title)
        .bind(&session.project)
        .bind(&session.cwd)
        .bind(session.state.as_str())
        .bind(session.created_at as i64)
        .bind(session.last_activity as i64)
        .bind(&session.last_prompt)
        .bind(&session.last_assistant)
        .bind(&session.current_tool)
        .bind(pending)
        .bind(&session.transcript_path)
        .bind(if session.archived { 1i64 } else { 0i64 })
        .bind(crate::state::now_ms() as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save session", e))?;
        Ok(())
    }

    pub async fn update_session_title(&self, session_id: &str, title: &str) -> Result<(), String> {
        sqlx::query("UPDATE sessions SET title = ?, updated_at = ? WHERE id = ?")
            .bind(title)
            .bind(crate::state::now_ms() as i64)
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("update session title", e))?;
        Ok(())
    }

    pub async fn insert_event(&self, event: &Event) -> Result<(), String> {
        let detail = match &event.detail {
            Some(value) => Some(
                serde_json::to_string(value).map_err(|e| map_err("serialize event detail", e))?,
            ),
            None => None,
        };
        sqlx::query(
            "INSERT INTO events (seq, ts_ms, session_id, kind, summary, detail) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(event.seq as i64)
        .bind(event.ts_ms as i64)
        .bind(&event.session_id)
        .bind(&event.kind)
        .bind(&event.summary)
        .bind(detail)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("insert event", e))?;
        Ok(())
    }

    pub async fn events_since(&self, since: u64, limit: i64) -> Result<Vec<Event>, String> {
        let rows = sqlx::query(
            "SELECT seq, ts_ms, session_id, kind, summary, detail FROM events \
             WHERE seq > ? ORDER BY seq ASC LIMIT ?",
        )
        .bind(since as i64)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("query events since", e))?;
        rows.iter().map(event_from_row).collect()
    }

    pub async fn recent_events(&self, limit: i64) -> Result<Vec<Event>, String> {
        let rows = sqlx::query(
            "SELECT seq, ts_ms, session_id, kind, summary, detail FROM events \
             ORDER BY seq DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("query recent events", e))?;
        let mut events: Vec<Event> = rows
            .iter()
            .map(event_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        events.reverse();
        Ok(events)
    }

    pub async fn save_interaction(&self, interaction: &Interaction) -> Result<(), String> {
        let tool_input = serde_json::to_string(&interaction.tool_input)
            .map_err(|e| map_err("serialize tool input", e))?;
        let suggestions = match &interaction.permission_suggestions {
            Some(value) => Some(
                serde_json::to_string(value)
                    .map_err(|e| map_err("serialize permission suggestions", e))?,
            ),
            None => None,
        };
        sqlx::query(
            "INSERT INTO interactions (id, session_id, project, session_title, kind, tool_name, \
             tool_input, permission_suggestions, summary, created_at, expires_at, status, \
             resolved_at, resolved_by, resolved_by_name, decision_message) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET status=excluded.status, resolved_at=excluded.resolved_at, \
             resolved_by=excluded.resolved_by, resolved_by_name=excluded.resolved_by_name, \
             decision_message=excluded.decision_message, expires_at=excluded.expires_at",
        )
        .bind(&interaction.id)
        .bind(&interaction.session_id)
        .bind(&interaction.project)
        .bind(&interaction.session_title)
        .bind(&interaction.kind)
        .bind(&interaction.tool_name)
        .bind(tool_input)
        .bind(suggestions)
        .bind(&interaction.summary)
        .bind(interaction.created_at as i64)
        .bind(interaction.expires_at as i64)
        .bind(interaction.status.as_str())
        .bind(interaction.resolved_at.map(|v| v as i64))
        .bind(&interaction.resolved_by)
        .bind(&interaction.resolved_by_name)
        .bind(&interaction.decision_message)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save interaction", e))?;
        Ok(())
    }

    pub async fn update_pending_interaction_title(
        &self,
        interaction_id: &str,
        title: &str,
    ) -> Result<(), String> {
        sqlx::query(
            "UPDATE interactions SET session_title = ? WHERE id = ? AND status = 'PENDING'",
        )
        .bind(title)
        .bind(interaction_id)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("update pending interaction title", e))?;
        Ok(())
    }

    pub async fn save_prompt(&self, prompt: &PromptRecord) -> Result<(), String> {
        let attachments_json = serde_json::to_string(&prompt.attachments)
            .map_err(|e| map_err("serialize prompt attachments", e))?;
        sqlx::query(
            "INSERT INTO prompts (id, session_id, client_request_id, prompt, status, created_at, \
             updated_at, submitted_at, confirmed_at, claude_prompt_id, error, detail, attachments_json) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET status=excluded.status, updated_at=excluded.updated_at, \
             submitted_at=excluded.submitted_at, confirmed_at=excluded.confirmed_at, \
             claude_prompt_id=excluded.claude_prompt_id, error=excluded.error, detail=excluded.detail, \
             attachments_json=excluded.attachments_json",
        )
        .bind(&prompt.id)
        .bind(&prompt.session_id)
        .bind(&prompt.client_request_id)
        .bind(&prompt.prompt)
        .bind(prompt.status.as_str())
        .bind(prompt.created_at as i64)
        .bind(prompt.updated_at as i64)
        .bind(prompt.submitted_at.map(|v| v as i64))
        .bind(prompt.confirmed_at.map(|v| v as i64))
        .bind(&prompt.claude_prompt_id)
        .bind(&prompt.error)
        .bind(&prompt.detail)
        .bind(attachments_json)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save prompt", e))?;
        Ok(())
    }

    pub async fn save_device(&self, device: &DeviceRecord) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO devices (id, name, token_hash, created_at, last_seen_at) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, token_hash=excluded.token_hash, \
             last_seen_at=excluded.last_seen_at",
        )
        .bind(&device.id)
        .bind(&device.name)
        .bind(&device.token_hash)
        .bind(device.created_at as i64)
        .bind(device.last_seen_at as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save device", e))?;
        Ok(())
    }

    pub async fn update_device_last_seen(
        &self,
        id: &str,
        last_seen_at: u64,
    ) -> Result<bool, String> {
        let result = sqlx::query("UPDATE devices SET last_seen_at = ? WHERE id = ?")
            .bind(last_seen_at as i64)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("update device last_seen", e))?;
        Ok(result.rows_affected() > 0)
    }

    pub async fn delete_device(&self, id: &str) -> Result<(), String> {
        sqlx::query("DELETE FROM devices WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("delete device", e))?;
        Ok(())
    }

    pub async fn save_pairing(
        &self,
        key: &str,
        challenge: &PairingChallenge,
    ) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO pairing_challenges (code_key, code, created_at, expires_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT(code_key) DO UPDATE SET code=excluded.code, expires_at=excluded.expires_at",
        )
        .bind(key)
        .bind(&challenge.code)
        .bind(challenge.created_at as i64)
        .bind(challenge.expires_at as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save pairing challenge", e))?;
        Ok(())
    }

    pub async fn delete_pairing(&self, key: &str) -> Result<(), String> {
        sqlx::query("DELETE FROM pairing_challenges WHERE code_key = ?")
            .bind(key)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("delete pairing challenge", e))?;
        Ok(())
    }

    pub async fn delete_expired_pairing(&self, before_ms: u64) -> Result<(), String> {
        sqlx::query("DELETE FROM pairing_challenges WHERE expires_at <= ?")
            .bind(before_ms as i64)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("prune pairing challenges", e))?;
        Ok(())
    }

    pub async fn insert_audit(&self, entry: &AuditEntry) -> Result<i64, String> {
        let detail = match &entry.detail {
            Some(value) => Some(
                serde_json::to_string(value).map_err(|e| map_err("serialize audit detail", e))?,
            ),
            None => None,
        };
        let result = sqlx::query(
            "INSERT INTO audit_log (ts_ms, action, actor_device_id, actor_device_name, session_id, \
             interaction_id, prompt_id, detail) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(entry.ts_ms as i64)
        .bind(&entry.action)
        .bind(&entry.actor_device_id)
        .bind(&entry.actor_device_name)
        .bind(&entry.session_id)
        .bind(&entry.interaction_id)
        .bind(&entry.prompt_id)
        .bind(detail)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("insert audit entry", e))?;
        Ok(result.last_insert_rowid())
    }

    pub async fn list_audit(&self, limit: i64) -> Result<Vec<AuditEntry>, String> {
        let rows = sqlx::query(
            "SELECT id, ts_ms, action, actor_device_id, actor_device_name, session_id, \
             interaction_id, prompt_id, detail FROM audit_log ORDER BY id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("list audit log", e))?;
        rows.iter().map(audit_from_row).collect()
    }

    pub async fn dedupe_lookup(&self, key: &str, min_seen_at: u64) -> Result<Option<u64>, String> {
        let seq: Option<i64> =
            sqlx::query_scalar("SELECT seq FROM hook_dedupe WHERE dedupe_key = ? AND seen_at >= ?")
                .bind(key)
                .bind(min_seen_at as i64)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| map_err("lookup hook dedupe", e))?;
        Ok(seq.map(|s| s as u64))
    }

    pub async fn save_dedupe(&self, key: &str, seq: u64, seen_at: u64) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO hook_dedupe (dedupe_key, seq, seen_at) VALUES (?, ?, ?) \
             ON CONFLICT(dedupe_key) DO UPDATE SET seq=excluded.seq, seen_at=excluded.seen_at",
        )
        .bind(key)
        .bind(seq as i64)
        .bind(seen_at as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save hook dedupe", e))?;
        Ok(())
    }

    pub async fn prune_dedupe(&self, before_ms: u64) -> Result<u64, String> {
        let result = sqlx::query("DELETE FROM hook_dedupe WHERE seen_at < ?")
            .bind(before_ms as i64)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("prune hook dedupe", e))?;
        Ok(result.rows_affected())
    }

    pub async fn prune_events(&self, before_ms: u64) -> Result<u64, String> {
        let result = sqlx::query("DELETE FROM events WHERE ts_ms < ?")
            .bind(before_ms as i64)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("prune events", e))?;
        Ok(result.rows_affected())
    }

    pub async fn load_app_setting(&self, key: &str) -> Result<Option<String>, String> {
        let value: Option<String> =
            sqlx::query_scalar("SELECT value FROM app_settings WHERE key = ?")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .map_err(|e| map_err("load app setting", e))?;
        Ok(value)
    }

    pub async fn save_app_setting(&self, key: &str, value: &str) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?, ?, ?) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        )
        .bind(key)
        .bind(value)
        .bind(crate::state::now_ms() as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save app setting", e))?;
        Ok(())
    }

    pub async fn load_session_notification_prefs(
        &self,
    ) -> Result<Vec<SessionNotificationPrefs>, String> {
        let rows = sqlx::query(
            "SELECT session_id, muted, reminders_enabled FROM session_notification_prefs",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("load session notification prefs", e))?;
        Ok(rows
            .iter()
            .map(|row| SessionNotificationPrefs {
                session_id: row.get("session_id"),
                muted: row.get::<i64, _>("muted") != 0,
                reminders_enabled: row.get::<i64, _>("reminders_enabled") != 0,
            })
            .collect())
    }

    pub async fn save_session_notification_prefs(
        &self,
        prefs: &SessionNotificationPrefs,
    ) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO session_notification_prefs (session_id, muted, reminders_enabled, updated_at) \
             VALUES (?, ?, ?, ?) ON CONFLICT(session_id) DO UPDATE SET muted=excluded.muted, \
             reminders_enabled=excluded.reminders_enabled, updated_at=excluded.updated_at",
        )
        .bind(&prefs.session_id)
        .bind(if prefs.muted { 1i64 } else { 0i64 })
        .bind(if prefs.reminders_enabled { 1i64 } else { 0i64 })
        .bind(crate::state::now_ms() as i64)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("save session notification prefs", e))?;
        Ok(())
    }

    pub async fn insert_notification(
        &self,
        record: &NotificationRecord,
    ) -> Result<Option<i64>, String> {
        let tags = serde_json::to_string(&record.tags).map_err(|e| map_err("serialize tags", e))?;
        let actions =
            serde_json::to_string(&record.actions).map_err(|e| map_err("serialize actions", e))?;
        let result = sqlx::query(
            "INSERT OR IGNORE INTO notification_outbox (dedupe_key, session_id, interaction_id, kind, \
             title, body, priority, tags, click_url, actions, status, attempts, created_at, \
             updated_at, sent_at, error, reason) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&record.dedupe_key)
        .bind(&record.session_id)
        .bind(&record.interaction_id)
        .bind(&record.kind)
        .bind(&record.title)
        .bind(&record.body)
        .bind(record.priority.as_u8() as i64)
        .bind(tags)
        .bind(&record.click_url)
        .bind(actions)
        .bind(record.status.as_str())
        .bind(record.attempts as i64)
        .bind(record.created_at as i64)
        .bind(record.updated_at as i64)
        .bind(record.sent_at.map(|v| v as i64))
        .bind(&record.error)
        .bind(&record.reason)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("insert notification", e))?;
        if result.rows_affected() == 0 {
            Ok(None)
        } else {
            Ok(Some(result.last_insert_rowid()))
        }
    }

    pub async fn update_notification(&self, record: &NotificationRecord) -> Result<(), String> {
        sqlx::query(
            "UPDATE notification_outbox SET status = ?, attempts = ?, updated_at = ?, sent_at = ?, \
             error = ?, reason = ? WHERE id = ?",
        )
        .bind(record.status.as_str())
        .bind(record.attempts as i64)
        .bind(record.updated_at as i64)
        .bind(record.sent_at.map(|v| v as i64))
        .bind(&record.error)
        .bind(&record.reason)
        .bind(record.id)
        .execute(&self.pool)
        .await
        .map_err(|e| map_err("update notification", e))?;
        Ok(())
    }

    pub async fn get_notification(&self, id: i64) -> Result<Option<NotificationRecord>, String> {
        let row = sqlx::query(
            "SELECT id, dedupe_key, session_id, interaction_id, kind, title, body, priority, tags, \
             click_url, actions, status, attempts, created_at, updated_at, sent_at, error, reason \
             FROM notification_outbox WHERE id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| map_err("get notification", e))?;
        row.as_ref().map(notification_from_row).transpose()
    }

    pub async fn list_notifications(&self, limit: i64) -> Result<Vec<NotificationRecord>, String> {
        let rows = sqlx::query(
            "SELECT id, dedupe_key, session_id, interaction_id, kind, title, body, priority, tags, \
             click_url, actions, status, attempts, created_at, updated_at, sent_at, error, reason \
             FROM notification_outbox ORDER BY id DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("list notifications", e))?;
        rows.iter().map(notification_from_row).collect()
    }

    pub async fn pending_notifications(
        &self,
        limit: i64,
    ) -> Result<Vec<NotificationRecord>, String> {
        let rows = sqlx::query(
            "SELECT id, dedupe_key, session_id, interaction_id, kind, title, body, priority, tags, \
             click_url, actions, status, attempts, created_at, updated_at, sent_at, error, reason \
             FROM notification_outbox WHERE status = 'PENDING' ORDER BY id ASC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| map_err("pending notifications", e))?;
        rows.iter().map(notification_from_row).collect()
    }

    pub async fn prune_notifications(&self, before_ms: u64) -> Result<u64, String> {
        let result = sqlx::query("DELETE FROM notification_outbox WHERE created_at < ?")
            .bind(before_ms as i64)
            .execute(&self.pool)
            .await
            .map_err(|e| map_err("prune notifications", e))?;
        Ok(result.rows_affected())
    }
}
