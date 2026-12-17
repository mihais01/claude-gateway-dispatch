//! Resolve Claude Desktop session names from transcript metadata.

use crate::model::*;
use crate::state::AppState;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

pub(crate) const MAX_TITLE_CHARS: usize = 500;
const MAX_TITLE_JSON_BYTES: u64 = 16 * 1024;
const MAX_TRANSCRIPT_TAIL_BYTES: u64 = 512 * 1024;
type FileSig = (u64, u128);

#[derive(Clone)]
pub(crate) struct TitleCacheEntry {
    transcript_path: String,
    json_sig: Option<FileSig>,
    transcript_sig: Option<FileSig>,
    title: Option<String>,
}

fn is_reserved_windows_name(value: &str) -> bool {
    let upper = value.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit()
            && upper.as_bytes()[3] != b'0')
}

pub(crate) fn is_safe_path_component(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        && !is_reserved_windows_name(value)
}

pub(crate) fn is_local_absolute_path(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        matches!(
            components.next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_))
        ) && matches!(components.next(), Some(Component::RootDir))
    }
    #[cfg(not(windows))]
    {
        path.is_absolute()
    }
}

pub(crate) fn is_local_transcript_path(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && is_local_absolute_path(Path::new(trimmed))
}

fn is_reparse_or_symlink(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) fn regular_file_metadata(path: &Path) -> Option<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if is_reparse_or_symlink(&meta) || !meta.file_type().is_file() {
        return None;
    }
    Some(meta)
}

pub(crate) fn directory_metadata(path: &Path) -> Option<std::fs::Metadata> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if is_reparse_or_symlink(&meta) || !meta.file_type().is_dir() {
        return None;
    }
    Some(meta)
}

fn custom_title_path(transcript_path: &Path, session_id: &str) -> Option<PathBuf> {
    if !is_local_absolute_path(transcript_path) || !is_safe_path_component(session_id) {
        return None;
    }
    let parent = transcript_path.parent()?;
    Some(parent.join(session_id).join("custom-title.json"))
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn normalize_title(raw: &str) -> Option<String> {
    let collapsed = raw
        .split_whitespace()
        .map(|part| {
            part.chars()
                .filter(|c| !c.is_control() && !is_bidi_control(*c))
                .collect::<String>()
        })
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed.chars().take(MAX_TITLE_CHARS).collect())
    }
}

fn title_from_custom_title_json(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    normalize_title(value.get("customTitle")?.as_str()?)
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = regular_file_metadata(path)?;
    if meta.len() > max_bytes {
        return None;
    }
    let file = File::open(path).ok()?;
    let opened = file.metadata().ok()?;
    if !opened.is_file() {
        return None;
    }
    let mut bytes = Vec::with_capacity(opened.len() as usize);
    file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn title_from_transcript_tail(path: &Path, session_id: &str) -> Option<String> {
    if !is_local_absolute_path(path) || regular_file_metadata(path).is_none() {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let start = len.saturating_sub(MAX_TRANSCRIPT_TAIL_BYTES);
    let mut drop_first_line = false;
    if start > 0 {
        let mut previous = [0u8; 1];
        file.seek(SeekFrom::Start(start - 1)).ok()?;
        file.read_exact(&mut previous).ok()?;
        drop_first_line = previous[0] != b'\n';
        file.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut bytes = Vec::with_capacity(len.saturating_sub(start) as usize);
    file.take(MAX_TRANSCRIPT_TAIL_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let tail = if drop_first_line {
        let newline = text.find('\n')?;
        &text[newline + 1..]
    } else {
        &text[..]
    };
    let expected_session = session_id.trim();
    let mut last = None;
    for line in tail.lines() {
        if !line.contains("custom-title") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) != Some("custom-title") {
            continue;
        }
        if let Some(row_session) = value.get("sessionId").and_then(Value::as_str) {
            if !expected_session.is_empty() && row_session != expected_session {
                continue;
            }
        }
        if let Some(title) = value
            .get("customTitle")
            .and_then(Value::as_str)
            .and_then(normalize_title)
        {
            last = Some(title);
        }
    }
    last
}

/// Resolves the display name Claude Desktop shows for a session from its
/// transcript metadata: `<session-id>/custom-title.json` first, then the last
/// session-matching `custom-title` row in the transcript tail.
pub(crate) fn resolve_desktop_title(transcript_path: &str, session_id: &str) -> Option<String> {
    let transcript_path = transcript_path.trim();
    if transcript_path.is_empty() {
        return None;
    }
    let path = Path::new(transcript_path);
    if !is_local_absolute_path(path) {
        return None;
    }
    if let Some(json_path) = custom_title_path(path, session_id) {
        if json_path
            .parent()
            .is_some_and(|dir| directory_metadata(dir).is_some())
        {
            if let Some(text) = read_bounded_utf8(&json_path, MAX_TITLE_JSON_BYTES) {
                if let Some(title) = title_from_custom_title_json(&text) {
                    return Some(title);
                }
            }
        }
    }
    title_from_transcript_tail(path, session_id)
}

fn file_signature(path: &Path) -> Option<FileSig> {
    if !is_local_absolute_path(path) {
        return None;
    }
    let meta = regular_file_metadata(path)?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    Some((meta.len(), mtime))
}

async fn sync_pending_interaction_titles(state: &Arc<AppState>, titles: &HashMap<String, String>) {
    let updated: Vec<(String, String)> = {
        let mut interactions = state.interactions.write().await;
        let mut updated = Vec::new();
        for interaction in interactions.values_mut() {
            if interaction.status != InteractionStatus::Pending {
                continue;
            }
            if let Some(title) = titles.get(&interaction.session_id) {
                if interaction.session_title != *title {
                    interaction.session_title = title.clone();
                    updated.push((interaction.id.clone(), title.clone()));
                }
            }
        }
        updated
    };
    for (id, title) in updated {
        if let Err(error) = state.update_pending_interaction_title(&id, &title).await {
            tracing::error!(error = %error, interaction_id = %id, "failed to persist interaction title");
        }
    }
}

/// Updates pending interaction snapshots and emits `SessionTitleUpdated` after
/// a hook ingest already changed `Session.title`.
pub(crate) async fn announce_session_title_change(
    state: &Arc<AppState>,
    session_id: &str,
    title: &str,
) {
    let mut titles = HashMap::new();
    titles.insert(session_id.to_string(), title.to_string());
    sync_pending_interaction_titles(state, &titles).await;
    state
        .emit(
            session_id,
            "SessionTitleUpdated",
            "Session name updated".to_string(),
            None,
        )
        .await;
}

/// Re-resolves session titles from Desktop transcript metadata and updates
/// changed sessions and pending interaction snapshots. Emits
/// `SessionTitleUpdated` for each changed session.
pub async fn refresh_session_titles(
    state: &Arc<AppState>,
    only_session: Option<&str>,
) -> Vec<String> {
    let targets: Vec<(String, String, String)> = {
        let inner = state.inner.read().await;
        inner
            .sessions
            .values()
            .filter(|session| {
                only_session.is_none_or(|id| session.id == id)
                    && !session.transcript_path.trim().is_empty()
            })
            .map(|session| {
                (
                    session.id.clone(),
                    session.transcript_path.clone(),
                    session.title.clone(),
                )
            })
            .collect()
    };
    if targets.is_empty() {
        return Vec::new();
    }
    let cached: HashMap<String, TitleCacheEntry> = {
        let mut cache = state.title_cache.lock().await;
        let target_ids: HashSet<&str> = targets.iter().map(|(id, _, _)| id.as_str()).collect();
        cache.retain(|id, _| target_ids.contains(id.as_str()));
        targets
            .iter()
            .filter_map(|(id, _, _)| cache.get(id).cloned().map(|entry| (id.clone(), entry)))
            .collect()
    };
    let resolved = tokio::task::spawn_blocking(move || {
        targets
            .into_iter()
            .map(|(id, transcript_path, current_title)| {
                let path = Path::new(transcript_path.trim());
                let json_path = custom_title_path(path, &id);
                let json_sig = json_path.as_deref().and_then(file_signature);
                let transcript_sig = file_signature(path);
                let entry = cached
                    .get(&id)
                    .filter(|entry| {
                        entry.transcript_path == transcript_path
                            && entry.json_sig == json_sig
                            && entry.transcript_sig == transcript_sig
                    })
                    .cloned()
                    .unwrap_or_else(|| TitleCacheEntry {
                        transcript_path: transcript_path.clone(),
                        json_sig,
                        transcript_sig,
                        title: resolve_desktop_title(&transcript_path, &id),
                    });
                (id, transcript_path, current_title, entry)
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    if resolved.is_empty() {
        return Vec::new();
    }
    {
        let mut cache = state.title_cache.lock().await;
        for (id, _, _, entry) in &resolved {
            cache.insert(id.clone(), entry.clone());
        }
    }
    let (changed, all_titles): (Vec<Session>, HashMap<String, String>) = {
        let mut inner = state.inner.write().await;
        let mut changed = Vec::new();
        for (id, transcript_path, current_title, entry) in &resolved {
            let Some(title) = &entry.title else {
                continue;
            };
            if let Some(session) = inner.sessions.get_mut(id) {
                if session.transcript_path == *transcript_path
                    && session.title == *current_title
                    && session.title != *title
                {
                    session.title = title.clone();
                    changed.push(session.clone());
                }
            }
        }
        let all_titles = inner
            .sessions
            .values()
            .map(|session| (session.id.clone(), session.title.clone()))
            .collect();
        (changed, all_titles)
    };
    sync_pending_interaction_titles(state, &all_titles).await;
    if changed.is_empty() {
        return Vec::new();
    }
    for session in &changed {
        if let Err(error) = state
            .update_session_title(&session.id, &session.title)
            .await
        {
            tracing::error!(error = %error, session_id = %session.id, "failed to persist session title");
        }
    }
    let changed_ids: Vec<String> = changed.iter().map(|session| session.id.clone()).collect();
    for session_id in &changed_ids {
        state
            .emit(
                session_id,
                "SessionTitleUpdated",
                "Session name updated".to_string(),
                None,
            )
            .await;
    }
    changed_ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(name: &str) -> PathBuf {
        let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "crc-title-test-{}-{}-{id}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_custom_title(dir: &Path, session_id: &str, title: &str) {
        let session_dir = dir.join(session_id);
        fs::create_dir_all(&session_dir).unwrap();
        fs::write(
            session_dir.join("custom-title.json"),
            serde_json::json!({ "customTitle": title }).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn resolves_custom_title_json_then_transcript_rows() {
        let dir = temp_dir("precedence");
        let transcript = dir.join("session-1.jsonl");
        fs::write(&transcript, "").unwrap();
        let transcript_str = transcript.to_str().unwrap();

        assert_eq!(resolve_desktop_title(transcript_str, "session-1"), None);

        fs::write(
            &transcript,
            concat!(
                "{\"type\":\"user\"}\n",
                "{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"  First row  \"}\n",
                "{\"type\":\"custom-title\",\"sessionId\":\"other-session\",\"customTitle\":\"Foreign row\"}\n",
                "{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"Latest row\"}\n",
                "{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"   \"}\n"
            ),
        )
        .unwrap();
        assert_eq!(
            resolve_desktop_title(transcript_str, "session-1").as_deref(),
            Some("Latest row")
        );

        write_custom_title(&dir, "session-1", "Desktop name");
        assert_eq!(
            resolve_desktop_title(transcript_str, "session-1").as_deref(),
            Some("Desktop name")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unsafe_session_ids_and_invalid_json() {
        let dir = temp_dir("unsafe");
        let sessions = dir.join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        let transcript = sessions.join("session-1.jsonl");
        fs::write(
            &transcript,
            "{\"type\":\"user\"}\n{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"Row title\"}\n",
        )
        .unwrap();
        fs::write(
            dir.join("custom-title.json"),
            "{\"customTitle\":\"Outside\"}",
        )
        .unwrap();
        fs::create_dir_all(dir.join("x")).unwrap();
        fs::write(
            dir.join("x").join("custom-title.json"),
            "{\"customTitle\":\"Outside x\"}",
        )
        .unwrap();

        assert!(custom_title_path(&transcript, "..").is_none());
        assert!(custom_title_path(&transcript, "../x").is_none());
        assert!(custom_title_path(&transcript, "abc.").is_none());
        assert!(custom_title_path(&transcript, "CON").is_none());
        assert!(custom_title_path(&transcript, "session-1").is_some());
        assert_eq!(
            resolve_desktop_title(transcript.to_str().unwrap(), ".."),
            None
        );
        assert_eq!(
            resolve_desktop_title(transcript.to_str().unwrap(), "../x"),
            None
        );
        assert_eq!(
            resolve_desktop_title(transcript.to_str().unwrap(), "abc."),
            None
        );

        let invalid_dir = dir.join("session-2");
        fs::create_dir_all(&invalid_dir).unwrap();
        fs::write(invalid_dir.join("custom-title.json"), "not json").unwrap();
        fs::write(
            &transcript,
            "{\"type\":\"custom-title\",\"sessionId\":\"session-2\",\"customTitle\":\"Row two\"}\n",
        )
        .unwrap();
        assert_eq!(
            resolve_desktop_title(transcript.to_str().unwrap(), "session-2").as_deref(),
            Some("Row two")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_non_local_and_device_transcript_paths() {
        assert_eq!(
            resolve_desktop_title(r"\\server\share\x.jsonl", "session-1"),
            None
        );
        assert_eq!(resolve_desktop_title(r"\\.\pipe\x", "session-1"), None);
        assert_eq!(
            resolve_desktop_title(r"relative\x.jsonl", "session-1"),
            None
        );
        #[cfg(windows)]
        {
            assert_eq!(
                resolve_desktop_title(r"\\?\C:\x\y.jsonl", "session-1"),
                None
            );
            assert!(!is_local_transcript_path(r"\\server\share\x.jsonl"));
            assert!(is_local_transcript_path(r"C:\work\x.jsonl"));
        }
    }

    #[test]
    fn reads_last_title_row_from_large_transcript_tail() {
        let dir = temp_dir("tail");
        let transcript = dir.join("session-1.jsonl");
        let mut content = String::new();
        content.push_str("{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"Old title\"}\n");
        let filler = "x".repeat(1024);
        for _ in 0..700 {
            content.push_str(&format!("{{\"type\":\"user\",\"text\":\"{filler}\"}}\n"));
        }
        content.push_str("{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"Tail title\"}\n");
        fs::write(&transcript, content).unwrap();

        assert_eq!(
            resolve_desktop_title(transcript.to_str().unwrap(), "session-1").as_deref(),
            Some("Tail title")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_boundary_keeps_first_complete_line() {
        let dir = temp_dir("boundary");
        let transcript = dir.join("session-1.jsonl");
        let title_line = "{\"type\":\"custom-title\",\"sessionId\":\"session-1\",\"customTitle\":\"Boundary title\"}\n";
        let trailing_len = MAX_TRANSCRIPT_TAIL_BYTES as usize - title_line.len();
        let mut content = String::with_capacity(MAX_TRANSCRIPT_TAIL_BYTES as usize * 2);
        content.push_str(&"x".repeat(1024));
        content.push('\n');
        content.push_str(title_line);
        let mut remaining = trailing_len;
        while remaining > 0 {
            let chunk = remaining.min(1024);
            content.push_str(&"y".repeat(chunk - 1));
            content.push('\n');
            remaining -= chunk;
        }
        let len = content.len();
        fs::write(&transcript, content).unwrap();
        assert!(len > MAX_TRANSCRIPT_TAIL_BYTES as usize);
        assert_eq!(
            resolve_desktop_title(transcript.to_str().unwrap(), "session-1").as_deref(),
            Some("Boundary title")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_long_and_control_titles() {
        let long = "a".repeat(MAX_TITLE_CHARS + 25);
        assert_eq!(
            normalize_title(&long).unwrap().chars().count(),
            MAX_TITLE_CHARS
        );
        assert_eq!(normalize_title("  \t "), None);
        assert_eq!(
            normalize_title("Hello\u{0000}world\nline\u{202E}spoof"),
            Some("Helloworld linespoof".to_string())
        );
    }
}
