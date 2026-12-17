-- Step 6 notification settings, per-session preferences, and delivery outbox.

CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS session_notification_prefs (
    session_id TEXT PRIMARY KEY NOT NULL,
    muted INTEGER NOT NULL DEFAULT 0,
    reminders_enabled INTEGER NOT NULL DEFAULT 1,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS notification_outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    dedupe_key TEXT NOT NULL UNIQUE,
    session_id TEXT,
    interaction_id TEXT,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    priority INTEGER NOT NULL,
    tags TEXT NOT NULL,
    click_url TEXT,
    actions TEXT NOT NULL,
    status TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    sent_at INTEGER,
    error TEXT,
    reason TEXT
);
CREATE INDEX IF NOT EXISTS idx_notification_outbox_status ON notification_outbox(status, id);
CREATE INDEX IF NOT EXISTS idx_notification_outbox_created ON notification_outbox(created_at);
