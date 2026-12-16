-- Initial persistent schema for Claude Remote Control backend (Step 4).

CREATE TABLE IF NOT EXISTS devices (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS pairing_challenges (
    code_key TEXT PRIMARY KEY NOT NULL,
    code TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    project TEXT NOT NULL,
    cwd TEXT NOT NULL,
    state TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    last_activity INTEGER NOT NULL,
    last_prompt TEXT NOT NULL,
    last_assistant TEXT NOT NULL,
    current_tool TEXT,
    pending_interaction TEXT,
    transcript_path TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS events (
    seq INTEGER PRIMARY KEY NOT NULL,
    ts_ms INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    summary TEXT NOT NULL,
    detail TEXT
);
CREATE INDEX IF NOT EXISTS idx_events_session_seq ON events(session_id, seq);
CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts_ms);

CREATE TABLE IF NOT EXISTS interactions (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL,
    project TEXT NOT NULL,
    session_title TEXT NOT NULL,
    kind TEXT NOT NULL,
    tool_name TEXT NOT NULL,
    tool_input TEXT NOT NULL,
    permission_suggestions TEXT,
    summary TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    status TEXT NOT NULL,
    resolved_at INTEGER,
    resolved_by TEXT,
    resolved_by_name TEXT,
    decision_message TEXT
);
CREATE INDEX IF NOT EXISTS idx_interactions_status ON interactions(status, created_at);

CREATE TABLE IF NOT EXISTS prompts (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL,
    client_request_id TEXT,
    prompt TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    submitted_at INTEGER,
    confirmed_at INTEGER,
    claude_prompt_id TEXT,
    error TEXT,
    detail TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_prompts_request
    ON prompts(session_id, client_request_id)
    WHERE client_request_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_prompts_session ON prompts(session_id, created_at);

CREATE TABLE IF NOT EXISTS audit_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_ms INTEGER NOT NULL,
    action TEXT NOT NULL,
    actor_device_id TEXT,
    actor_device_name TEXT,
    session_id TEXT,
    interaction_id TEXT,
    prompt_id TEXT,
    detail TEXT
);
CREATE INDEX IF NOT EXISTS idx_audit_ts ON audit_log(ts_ms);

CREATE TABLE IF NOT EXISTS hook_dedupe (
    dedupe_key TEXT PRIMARY KEY NOT NULL,
    seq INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_dedupe_seen ON hook_dedupe(seen_at);
