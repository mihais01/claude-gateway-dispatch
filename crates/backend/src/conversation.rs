//! Read-only transcript reader for a Desktop-like conversation view.

use crate::attachments::{binary_response, decode_base64, sanitize_filename, sniff_media_type};
use crate::model::*;
use crate::state::AppState;
use crate::titles::{is_local_absolute_path, regular_file_metadata};
use axum::{
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

const MAX_LINE_BYTES: u64 = 4 * 1024 * 1024;
const WINDOW_CHUNK_BYTES: u64 = 512 * 1024;
const MAX_WINDOW_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_TEXT_CHARS: usize = 64_000;
const MAX_TOOL_RESULT_CHARS: usize = 16_000;
const MAX_TOOL_INPUT_CHARS: usize = 8_000;
const MAX_BLOCKS_PER_MESSAGE: usize = 100;
const MAX_MEDIA_BYTES: usize = 10 * 1024 * 1024;
const MAX_MEDIA_PER_ITEM: usize = 20;
const CURSOR_PREFIX_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConversationError {
    InvalidCursor,
    StaleCursor,
}

#[derive(Clone)]
struct RawLine {
    start: u64,
    end: u64,
    text: Option<String>,
}

#[derive(Clone)]
struct ItemWithRange {
    start: u64,
    end: u64,
    item: ConversationItem,
}

struct AssistantBuilder {
    message_id: String,
    start: u64,
    end: u64,
    ts_ms: u64,
    blocks: Vec<ConversationBlock>,
}

struct TranscriptFile {
    file: File,
    len: u64,
}

impl TranscriptFile {
    fn open(path: &Path) -> Option<Self> {
        if !is_local_absolute_path(path) || regular_file_metadata(path).is_none() {
            return None;
        }
        let file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        Some(Self {
            file,
            len: meta.len(),
        })
    }

    fn read_range(&mut self, start: u64, end: u64) -> std::io::Result<Vec<u8>> {
        if end <= start {
            return Ok(Vec::new());
        }
        self.file.seek(SeekFrom::Start(start))?;
        let mut buffer = vec![0u8; (end - start) as usize];
        self.file.read_exact(&mut buffer)?;
        Ok(buffer)
    }

    fn read_byte(&mut self, position: u64) -> std::io::Result<u8> {
        let bytes = self.read_range(position, position + 1)?;
        bytes
            .first()
            .copied()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "missing byte"))
    }

    /// Returns the byte offset of the line start at or before `position`.
    fn line_start_at_or_before(&mut self, position: u64) -> std::io::Result<u64> {
        if position == 0 {
            return Ok(0);
        }
        let scan_floor = position.saturating_sub(MAX_LINE_BYTES);
        let mut chunk_end = position;
        while chunk_end > scan_floor {
            let chunk_start = chunk_end.saturating_sub(64 * 1024).max(scan_floor);
            let bytes = self.read_range(chunk_start, chunk_end)?;
            if let Some(index) = bytes.iter().rposition(|byte| *byte == b'\n') {
                return Ok(chunk_start + index as u64 + 1);
            }
            chunk_end = chunk_start;
        }
        Ok(scan_floor)
    }

    /// End of the last complete (newline-terminated) line in the file.
    fn complete_end(&mut self) -> std::io::Result<u64> {
        if self.len == 0 {
            return Ok(0);
        }
        let floor = self.len.saturating_sub(MAX_LINE_BYTES);
        let mut chunk_end = self.len;
        while chunk_end > floor {
            let chunk_start = chunk_end.saturating_sub(64 * 1024).max(floor);
            let bytes = self.read_range(chunk_start, chunk_end)?;
            if let Some(index) = bytes.iter().rposition(|byte| *byte == b'\n') {
                return Ok(chunk_start + index as u64 + 1);
            }
            chunk_end = chunk_start;
        }
        Ok(0)
    }

    fn read_lines(&mut self, start: u64, end: u64) -> std::io::Result<(Vec<RawLine>, u64)> {
        let bytes = self.read_range(start, end)?;
        Ok(parse_complete_lines(&bytes, start))
    }

    fn prefix_hash(&mut self, prefix_len: usize) -> std::io::Result<String> {
        let bytes = self.read_range(0, prefix_len as u64)?;
        let digest = Sha256::digest(&bytes);
        Ok(digest
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }

    fn encode_cursor(&mut self, offset: u64) -> std::io::Result<String> {
        let prefix_len = offset.min(CURSOR_PREFIX_BYTES as u64) as usize;
        let hash = self.prefix_hash(prefix_len)?;
        Ok(format!("v1.{offset}.{prefix_len}.{hash}"))
    }

    fn decode_cursor(&mut self, cursor: &str, max_offset: u64) -> Result<u64, ConversationError> {
        let mut parts = cursor.split('.');
        let (Some("v1"), Some(offset), Some(prefix_len), Some(hash), None) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) else {
            return Err(ConversationError::InvalidCursor);
        };
        let offset: u64 = offset
            .parse()
            .map_err(|_| ConversationError::InvalidCursor)?;
        let prefix_len: usize = prefix_len
            .parse()
            .map_err(|_| ConversationError::InvalidCursor)?;
        if hash.len() != 32
            || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            || prefix_len > CURSOR_PREFIX_BYTES
        {
            return Err(ConversationError::InvalidCursor);
        }
        let expected_prefix_len = offset.min(CURSOR_PREFIX_BYTES as u64) as usize;
        if prefix_len != expected_prefix_len {
            return Err(ConversationError::InvalidCursor);
        }
        if offset > max_offset || offset > self.len {
            return Err(ConversationError::StaleCursor);
        }
        let expected_hash = self
            .prefix_hash(prefix_len)
            .map_err(|_| ConversationError::StaleCursor)?;
        if !expected_hash.eq_ignore_ascii_case(hash) {
            return Err(ConversationError::StaleCursor);
        }
        if offset > 0 {
            let previous = self
                .read_byte(offset - 1)
                .map_err(|_| ConversationError::StaleCursor)?;
            if previous != b'\n' {
                return Err(ConversationError::StaleCursor);
            }
        }
        Ok(offset)
    }
}

fn parse_complete_lines(bytes: &[u8], base: u64) -> (Vec<RawLine>, u64) {
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    let mut consumed = 0u64;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let slice = &bytes[line_start..=index];
        let start = base + line_start as u64;
        let end = base + index as u64 + 1;
        let text = if slice.len() as u64 > MAX_LINE_BYTES {
            None
        } else {
            Some(String::from_utf8_lossy(slice).into_owned())
        };
        lines.push(RawLine { start, end, text });
        line_start = index + 1;
        consumed = (index + 1) as u64;
    }
    (lines, consumed)
}

fn row_bool(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn row_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn row_matches_session(value: &Value, session_id: &str) -> bool {
    match row_str(value, "sessionId") {
        Some(row_session) if !row_session.is_empty() => row_session == session_id,
        _ => true,
    }
}

fn row_is_sidechain(value: &Value) -> bool {
    row_bool(value, "isSidechain")
        || row_str(value, "agentId").is_some_and(|agent| !agent.is_empty())
}

fn is_human_user_row(value: &Value) -> bool {
    !row_bool(value, "isMeta")
        && !row_bool(value, "turnCompanion")
        && !row_bool(value, "isVisibleInTranscriptOnly")
        && !row_bool(value, "queueTranscriptOnly")
        && !row_bool(value, "isCompactSummary")
        && row_str(value, "promptSource") != Some("system")
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month as i64 + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn parse_timestamp_ms(value: Option<&Value>) -> u64 {
    value
        .and_then(Value::as_str)
        .and_then(parse_rfc3339_ms)
        .unwrap_or(0)
}

fn parse_rfc3339_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: u32 = text.get(5..7)?.parse().ok()?;
    let day: u32 = text.get(8..10)?.parse().ok()?;
    let hour: u32 = text.get(11..13)?.parse().ok()?;
    let minute: u32 = text.get(14..16)?.parse().ok()?;
    let second: u32 = text.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut index = 19;
    let mut millis = 0u64;
    if index < bytes.len() && bytes[index] == b'.' {
        index += 1;
        let fraction_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == fraction_start {
            return None;
        }
        let fraction = &text[fraction_start..index];
        let mut millis_text: String = fraction.chars().take(3).collect();
        while millis_text.len() < 3 {
            millis_text.push('0');
        }
        millis = millis_text.parse().ok()?;
    }
    let mut offset_seconds: i64 = 0;
    if index < bytes.len() {
        match bytes[index] {
            b'Z' | b'z' => {}
            b'+' | b'-' => {
                let sign = if bytes[index] == b'+' { 1 } else { -1 };
                let rest = &text[index + 1..];
                let offset_hours: i64 = rest.get(0..2)?.parse().ok()?;
                let offset_minutes: i64 = rest.get(3..5)?.parse().ok()?;
                offset_seconds = sign * (offset_hours * 3600 + offset_minutes * 60);
            }
            _ => return None,
        }
    }
    let days = days_from_civil(year, month, day);
    let seconds =
        days * 86_400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64 - offset_seconds;
    if seconds < 0 {
        return None;
    }
    Some(seconds as u64 * 1000 + millis)
}

fn bound_text(raw: &str, max_chars: usize) -> (String, bool) {
    let mut chars = raw.chars();
    let text: String = chars.by_ref().take(max_chars).collect();
    (text, chars.next().is_some())
}

fn bound_tool_input(value: Value) -> Value {
    let serialized = value.to_string();
    let mut chars = serialized.chars();
    let preview: String = chars.by_ref().take(MAX_TOOL_INPUT_CHARS).collect();
    if chars.next().is_some() {
        json!({ "truncated": true, "preview": preview })
    } else {
        value
    }
}

fn line_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn media_id_for(line: &RawLine, path: &str) -> Option<String> {
    let text = line.text.as_deref()?;
    let raw = format!(
        "v1|{}|{}|{}|{}",
        line.start,
        line.end,
        path,
        line_hash(text)
    );
    Some(base64::Engine::encode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        raw.as_bytes(),
    ))
}

fn estimated_base64_bytes(data: &str) -> Option<u64> {
    let trimmed = data.trim();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = (trimmed.len() as u64).saturating_mul(3) / 4;
    if bytes > MAX_MEDIA_BYTES as u64 {
        return None;
    }
    Some(bytes)
}

fn media_ref_from_block(
    line: &RawLine,
    path: &str,
    object: &serde_json::Map<String, Value>,
) -> Option<MediaRef> {
    let source = object.get("source")?;
    let source_type = source
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("base64");
    if !matches!(source_type, "base64" | "text") {
        return None;
    }
    let data = source.get("data").and_then(Value::as_str)?;
    let byte_size = if source_type == "base64" {
        estimated_base64_bytes(data)?
    } else {
        if data.len() > MAX_MEDIA_BYTES {
            return None;
        }
        data.len() as u64
    };
    let media_type = source
        .get("media_type")
        .and_then(Value::as_str)
        .or_else(|| object.get("media_type").and_then(Value::as_str))
        .map(str::to_string);
    let name = object
        .get("name")
        .or_else(|| object.get("filename"))
        .or_else(|| object.get("file_name"))
        .and_then(Value::as_str)
        .map(sanitize_filename);
    Some(MediaRef {
        id: media_id_for(line, path)?,
        media_type,
        name,
        byte_size: Some(byte_size),
    })
}

fn document_block_from_object(
    line: &RawLine,
    path: &str,
    object: &serde_json::Map<String, Value>,
) -> ConversationBlock {
    let media = media_ref_from_block(line, path, object);
    let name = object
        .get("name")
        .or_else(|| object.get("filename"))
        .or_else(|| object.get("file_name"))
        .or_else(|| object.get("title"))
        .and_then(Value::as_str)
        .map(sanitize_filename)
        .or_else(|| media.as_ref().and_then(|m| m.name.clone()))
        .unwrap_or_else(|| "document".to_string());
    let media_type = media
        .as_ref()
        .and_then(|m| m.media_type.clone())
        .or_else(|| {
            object
                .get("source")
                .and_then(|source| source.get("media_type"))
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    ConversationBlock::Document {
        media_id: media.as_ref().map(|m| m.id.clone()),
        name,
        media_type,
        byte_size: media.and_then(|m| m.byte_size),
    }
}

enum UserPiece {
    Blocks(Vec<ConversationBlock>),
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
        truncated: bool,
        image_count: u32,
        media: Vec<MediaRef>,
    },
}

fn extract_tool_result_content(
    content: Option<&Value>,
    line: &RawLine,
    tool_block_index: usize,
) -> (String, u32, Vec<MediaRef>) {
    match content {
        Some(Value::String(text)) => (text.clone(), 0, Vec::new()),
        Some(Value::Array(blocks)) => {
            let mut texts = Vec::new();
            let mut images = 0u32;
            let mut media = Vec::new();
            for (sub_index, block) in blocks.iter().enumerate() {
                let Some(object) = block.as_object() else {
                    continue;
                };
                match object.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(text) = object.get("text").and_then(Value::as_str) {
                            texts.push(text.to_string());
                        }
                    }
                    Some("image") | Some("document") | Some("file") => {
                        if object.get("type").and_then(Value::as_str) == Some("image") {
                            images = images.saturating_add(1);
                        }
                        if media.len() < MAX_MEDIA_PER_ITEM {
                            let path = format!("c{tool_block_index}.s{sub_index}");
                            if let Some(mut item) = media_ref_from_block(line, &path, object) {
                                if item.name.is_none() {
                                    item.name = object
                                        .get("name")
                                        .or_else(|| object.get("filename"))
                                        .or_else(|| object.get("file_name"))
                                        .and_then(Value::as_str)
                                        .map(sanitize_filename);
                                }
                                media.push(item);
                            }
                        }
                    }
                    _ => {}
                }
            }
            (texts.join("\n"), images, media)
        }
        _ => (String::new(), 0, Vec::new()),
    }
}

fn extract_user_pieces(content: Option<&Value>, line: &RawLine) -> Vec<UserPiece> {
    let mut pieces = Vec::new();
    let mut pending_blocks = Vec::new();
    match content {
        Some(Value::String(text)) => {
            if !text.is_empty() {
                let (text, truncated) = bound_text(text, MAX_TEXT_CHARS);
                pieces.push(UserPiece::Blocks(vec![ConversationBlock::Text {
                    text,
                    truncated,
                }]));
            }
        }
        Some(Value::Array(blocks)) => {
            for (index, block) in blocks.iter().enumerate() {
                let Some(object) = block.as_object() else {
                    continue;
                };
                let path = format!("c{index}");
                match object.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        if let Some(text) = object
                            .get("text")
                            .and_then(Value::as_str)
                            .filter(|text| !text.is_empty())
                        {
                            if pending_blocks.len() < MAX_BLOCKS_PER_MESSAGE {
                                let (text, truncated) = bound_text(text, MAX_TEXT_CHARS);
                                pending_blocks.push(ConversationBlock::Text { text, truncated });
                            }
                        }
                    }
                    Some("image") => {
                        if pending_blocks.len() < MAX_BLOCKS_PER_MESSAGE {
                            let media = media_ref_from_block(line, &path, object);
                            let media_type = media
                                .as_ref()
                                .and_then(|item| item.media_type.clone())
                                .or_else(|| {
                                    object
                                        .get("source")
                                        .and_then(|source| source.get("media_type"))
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                });
                            pending_blocks.push(ConversationBlock::Image {
                                media_type,
                                media_id: media.as_ref().map(|item| item.id.clone()),
                                byte_size: media.and_then(|item| item.byte_size),
                            });
                        }
                    }
                    Some("document") | Some("file") => {
                        if pending_blocks.len() < MAX_BLOCKS_PER_MESSAGE {
                            pending_blocks.push(document_block_from_object(line, &path, object));
                        }
                    }
                    Some("tool_result") => {
                        if !pending_blocks.is_empty() {
                            pieces.push(UserPiece::Blocks(std::mem::take(&mut pending_blocks)));
                        }
                        let Some(tool_use_id) = object
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .filter(|id| !id.is_empty())
                        else {
                            continue;
                        };
                        let (content_text, image_count, media) =
                            extract_tool_result_content(object.get("content"), line, index);
                        let (content, truncated) = bound_text(&content_text, MAX_TOOL_RESULT_CHARS);
                        pieces.push(UserPiece::ToolResult {
                            tool_use_id: tool_use_id.to_string(),
                            content,
                            is_error: object
                                .get("is_error")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            truncated,
                            image_count,
                            media,
                        });
                    }
                    _ => {}
                }
            }
            if !pending_blocks.is_empty() {
                pieces.push(UserPiece::Blocks(pending_blocks));
            }
        }
        _ => {}
    }
    pieces
}

fn extract_assistant_blocks(message: Option<&Value>, line: &RawLine) -> Vec<ConversationBlock> {
    let mut blocks = Vec::new();
    let Some(content) = message
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
    else {
        return blocks;
    };
    for (index, block) in content.iter().enumerate() {
        if blocks.len() >= MAX_BLOCKS_PER_MESSAGE {
            break;
        }
        let Some(object) = block.as_object() else {
            continue;
        };
        let path = format!("c{index}");
        match object.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = object
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    let (text, truncated) = bound_text(text, MAX_TEXT_CHARS);
                    blocks.push(ConversationBlock::Text { text, truncated });
                }
            }
            Some("thinking") => {
                if let Some(text) = object
                    .get("thinking")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    let (text, truncated) = bound_text(text, MAX_TEXT_CHARS);
                    blocks.push(ConversationBlock::Thinking { text, truncated });
                }
            }
            Some("tool_use") => {
                let id = object
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let name = object
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let input = object
                    .get("input")
                    .cloned()
                    .map(bound_tool_input)
                    .unwrap_or(Value::Null);
                blocks.push(ConversationBlock::ToolUse { id, name, input });
            }
            Some("image") => {
                let media = media_ref_from_block(line, &path, object);
                let media_type = media
                    .as_ref()
                    .and_then(|item| item.media_type.clone())
                    .or_else(|| {
                        object
                            .get("source")
                            .and_then(|source| source.get("media_type"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                blocks.push(ConversationBlock::Image {
                    media_type,
                    media_id: media.as_ref().map(|item| item.id.clone()),
                    byte_size: media.and_then(|item| item.byte_size),
                });
            }
            Some("document") | Some("file") => {
                blocks.push(document_block_from_object(line, &path, object));
            }
            _ => {}
        }
    }
    blocks
}

fn flush_assistant(pending: &mut Option<AssistantBuilder>, items: &mut Vec<ItemWithRange>) {
    if let Some(builder) = pending.take() {
        if !builder.blocks.is_empty() {
            items.push(ItemWithRange {
                start: builder.start,
                end: builder.end,
                item: ConversationItem::AssistantMessage {
                    id: format!("assistant:{}", builder.message_id),
                    message_id: builder.message_id,
                    ts_ms: builder.ts_ms,
                    blocks: builder.blocks,
                },
            });
        }
    }
}

fn attachment_row_block(line: &RawLine, value: &Value) -> Option<ConversationBlock> {
    if let Some(role) = row_str(value, "renderedRole") {
        if role != "user" {
            return None;
        }
    }
    let attachment = value.get("attachment")?.as_object()?;
    if attachment.get("type").and_then(Value::as_str) != Some("file") {
        return None;
    }
    let filename = attachment
        .get("filename")
        .or_else(|| attachment.get("displayPath"))
        .and_then(Value::as_str)
        .map(sanitize_filename)
        .unwrap_or_else(|| "file".to_string());
    let content = attachment.get("content")?.as_object()?;
    match content.get("type").and_then(Value::as_str)? {
        "text" => {
            let file = content.get("file")?.as_object()?;
            let text = file.get("content").and_then(Value::as_str)?;
            Some(ConversationBlock::Document {
                media_id: media_id_for(line, "att"),
                name: filename,
                media_type: Some("text/plain; charset=utf-8".to_string()),
                byte_size: Some(text.len() as u64),
            })
        }
        "pdf" => {
            let file = content.get("file")?.as_object()?;
            let original_size = file.get("originalSize").and_then(Value::as_u64);
            let has_base64 = file
                .get("base64")
                .and_then(Value::as_str)
                .and_then(estimated_base64_bytes)
                .is_some();
            Some(ConversationBlock::Document {
                media_id: if has_base64 {
                    media_id_for(line, "att")
                } else {
                    None
                },
                name: filename,
                media_type: Some("application/pdf".to_string()),
                byte_size: original_size,
            })
        }
        _ => None,
    }
}

fn parse_items(lines: &[RawLine], session_id: &str) -> Vec<ItemWithRange> {
    let mut items = Vec::new();
    let mut pending: Option<AssistantBuilder> = None;
    for line in lines {
        let Some(text) = line.text.as_deref() else {
            flush_assistant(&mut pending, &mut items);
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            flush_assistant(&mut pending, &mut items);
            continue;
        };
        let row_type = row_str(&value, "type").unwrap_or("");
        if !row_matches_session(&value, session_id) || row_is_sidechain(&value) {
            flush_assistant(&mut pending, &mut items);
            continue;
        }
        if row_type == "assistant" {
            if row_bool(&value, "isApiErrorMessage") {
                flush_assistant(&mut pending, &mut items);
                continue;
            }
            let message = value.get("message");
            let message_id = message
                .and_then(|message| message.get("id"))
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .or_else(|| row_str(&value, "uuid"))
                .map(str::to_string)
                .unwrap_or_else(|| format!("line-{}", line.start));
            let blocks = extract_assistant_blocks(message, line);
            if let Some(builder) = pending.as_mut() {
                if builder.message_id == message_id && builder.end == line.start {
                    let room = MAX_BLOCKS_PER_MESSAGE.saturating_sub(builder.blocks.len());
                    builder.blocks.extend(blocks.into_iter().take(room));
                    builder.end = line.end;
                    continue;
                }
            }
            flush_assistant(&mut pending, &mut items);
            pending = Some(AssistantBuilder {
                message_id,
                start: line.start,
                end: line.end,
                ts_ms: parse_timestamp_ms(value.get("timestamp")),
                blocks,
            });
            continue;
        }
        flush_assistant(&mut pending, &mut items);
        if row_type == "attachment" {
            if let Some(object) = attachment_row_block(line, &value) {
                items.push(ItemWithRange {
                    start: line.start,
                    end: line.end,
                    item: ConversationItem::UserMessage {
                        id: format!(
                            "user:attachment:{}",
                            row_str(&value, "uuid")
                                .filter(|id| !id.is_empty())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("line-{}", line.start))
                        ),
                        ts_ms: parse_timestamp_ms(value.get("timestamp")),
                        blocks: vec![object],
                    },
                });
            }
            continue;
        }
        if row_type != "user" {
            continue;
        }
        let pieces = extract_user_pieces(
            value
                .get("message")
                .and_then(|message| message.get("content")),
            line,
        );
        if pieces.is_empty() {
            continue;
        }
        let human = is_human_user_row(&value);
        let uuid = row_str(&value, "uuid").unwrap_or("").to_string();
        let ts_ms = parse_timestamp_ms(value.get("timestamp"));
        let mut tool_index = 0usize;
        for piece in pieces {
            match piece {
                UserPiece::Blocks(blocks) => {
                    if human && !blocks.is_empty() {
                        let id = if uuid.is_empty() {
                            format!("user:line-{}", line.start)
                        } else {
                            format!("user:{uuid}")
                        };
                        items.push(ItemWithRange {
                            start: line.start,
                            end: line.end,
                            item: ConversationItem::UserMessage { id, ts_ms, blocks },
                        });
                    }
                }
                UserPiece::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                    truncated,
                    image_count,
                    media,
                } => {
                    let base = if uuid.is_empty() {
                        format!("tool_result:line-{}", line.start)
                    } else {
                        format!("tool_result:{uuid}")
                    };
                    let id = if tool_index == 0 {
                        base
                    } else {
                        format!("{base}:{tool_index}")
                    };
                    tool_index += 1;
                    items.push(ItemWithRange {
                        start: line.start,
                        end: line.end,
                        item: ConversationItem::ToolResult {
                            id,
                            tool_use_id,
                            ts_ms,
                            content,
                            is_error,
                            truncated,
                            image_count,
                            media,
                        },
                    });
                }
            }
        }
    }
    flush_assistant(&mut pending, &mut items);
    items
}

fn preceding_line_matches_assistant(
    tf: &mut TranscriptFile,
    line_start: u64,
    message_id: &str,
    session_id: &str,
) -> bool {
    if line_start == 0 {
        return false;
    }
    let Ok(previous_start) = tf.line_start_at_or_before(line_start - 1) else {
        return false;
    };
    let Ok((lines, _)) = tf.read_lines(previous_start, line_start) else {
        return false;
    };
    let Some(text) = lines.last().and_then(|line| line.text.as_deref()) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    row_str(&value, "type") == Some("assistant")
        && row_matches_session(&value, session_id)
        && !row_is_sidechain(&value)
        && value
            .get("message")
            .and_then(|message| message.get("id"))
            .and_then(Value::as_str)
            == Some(message_id)
}

fn unavailable_page(session_id: &str) -> ConversationPage {
    ConversationPage {
        session_id: session_id.to_string(),
        available: false,
        items: Vec::new(),
        has_more: false,
        before_cursor: None,
        after_cursor: None,
    }
}

fn empty_page(
    session_id: &str,
    available: bool,
    before_cursor: Option<String>,
    after_cursor: Option<String>,
) -> ConversationPage {
    ConversationPage {
        session_id: session_id.to_string(),
        available,
        items: Vec::new(),
        has_more: false,
        before_cursor,
        after_cursor,
    }
}

fn select_newest(items: &[ItemWithRange], limit: usize) -> Vec<&ItemWithRange> {
    let mut selected = Vec::new();
    let mut bytes = 0usize;
    for item in items.iter().rev() {
        if selected.len() >= limit {
            break;
        }
        let size = serde_json::to_string(&item.item)
            .map(|text| text.len())
            .unwrap_or(0);
        if !selected.is_empty() && bytes + size > MAX_RESPONSE_BYTES {
            break;
        }
        bytes += size;
        selected.push(item);
    }
    selected.reverse();
    selected
}

fn select_oldest<'a>(items: &[&'a ItemWithRange], limit: usize) -> Vec<&'a ItemWithRange> {
    let mut selected = Vec::new();
    let mut bytes = 0usize;
    for item in items {
        if selected.len() >= limit {
            break;
        }
        let size = serde_json::to_string(&item.item)
            .map(|text| text.len())
            .unwrap_or(0);
        if !selected.is_empty() && bytes + size > MAX_RESPONSE_BYTES {
            break;
        }
        bytes += size;
        selected.push(*item);
    }
    selected
}

fn open_transcript(transcript_path: &str) -> Option<(TranscriptFile, u64)> {
    let trimmed = transcript_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut tf = TranscriptFile::open(Path::new(trimmed))?;
    let complete_end = tf.complete_end().ok()?;
    Some((tf, complete_end))
}

fn read_latest_or_before(
    session_id: &str,
    tf: &mut TranscriptFile,
    complete_end: u64,
    limit: usize,
    before: Option<&str>,
) -> Result<ConversationPage, ConversationError> {
    let end = match before {
        Some(cursor) => tf.decode_cursor(cursor, complete_end)?,
        None => complete_end,
    };
    if end == 0 {
        let after = tf.encode_cursor(complete_end).ok();
        return Ok(empty_page(session_id, true, None, after));
    }
    let mut start = tf
        .line_start_at_or_before(end.saturating_sub(WINDOW_CHUNK_BYTES))
        .unwrap_or(0);
    let (items, window_start) = {
        let mut attempts = 0usize;
        loop {
            attempts += 1;
            let (lines, _) = tf
                .read_lines(start, end)
                .map_err(|_| ConversationError::StaleCursor)?;
            let items = parse_items(&lines, session_id);
            let first_cut = start > 0
                && items.first().is_some_and(|item| {
                    item.start == start
                        && match &item.item {
                            ConversationItem::AssistantMessage { message_id, .. } => {
                                preceding_line_matches_assistant(tf, start, message_id, session_id)
                            }
                            _ => false,
                        }
                });
            let at_limit = items.len() > limit
                || start == 0
                || end.saturating_sub(start) >= MAX_WINDOW_BYTES
                || attempts >= 32;
            if !first_cut && at_limit {
                break (items, start);
            }
            let next_start = tf
                .line_start_at_or_before(start.saturating_sub(WINDOW_CHUNK_BYTES))
                .unwrap_or(0);
            if next_start >= start {
                break (items, start);
            }
            start = next_start;
        }
    };
    let selected = select_newest(&items, limit);
    let has_older_in_window = items.len() > selected.len();
    let has_more = has_older_in_window || window_start > 0;
    let before_cursor = selected
        .first()
        .filter(|item| item.start > 0)
        .and_then(|item| tf.encode_cursor(item.start).ok());
    let after_cursor = tf.encode_cursor(complete_end).ok();
    Ok(ConversationPage {
        session_id: session_id.to_string(),
        available: true,
        items: selected.into_iter().map(|item| item.item.clone()).collect(),
        has_more,
        before_cursor,
        after_cursor,
    })
}

fn read_after(
    session_id: &str,
    tf: &mut TranscriptFile,
    complete_end: u64,
    limit: usize,
    cursor: &str,
) -> Result<ConversationPage, ConversationError> {
    let offset = tf.decode_cursor(cursor, complete_end)?;
    if offset >= complete_end {
        let after = tf.encode_cursor(complete_end).ok();
        return Ok(empty_page(session_id, true, None, after));
    }
    let forward_end = complete_end.min(offset.saturating_add(MAX_WINDOW_BYTES));
    let (delta_lines, _) = tf
        .read_lines(offset, forward_end)
        .map_err(|_| ConversationError::StaleCursor)?;
    let first_is_assistant = delta_lines
        .first()
        .and_then(|line| line.text.as_deref())
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .is_some_and(|value| {
            row_str(&value, "type") == Some("assistant")
                && row_matches_session(&value, session_id)
                && !row_is_sidechain(&value)
        });
    let context_start = if first_is_assistant {
        tf.line_start_at_or_before(offset.saturating_sub(WINDOW_CHUNK_BYTES))
            .unwrap_or(0)
    } else {
        offset
    };
    let mut start = context_start;
    let mut attempts = 0usize;
    let (selected_items, consumed_end, has_omitted_items) = loop {
        attempts += 1;
        let (lines, consumed) = tf
            .read_lines(start, forward_end)
            .map_err(|_| ConversationError::StaleCursor)?;
        let absolute_consumed = start + consumed;
        let parsed = parse_items(&lines, session_id);
        let first_cut = first_is_assistant
            && start > 0
            && parsed.first().is_some_and(|item| {
                item.start == start
                    && match &item.item {
                        ConversationItem::AssistantMessage { message_id, .. } => {
                            preceding_line_matches_assistant(tf, start, message_id, session_id)
                        }
                        _ => false,
                    }
            });
        if first_cut && attempts < 32 {
            let next_start = tf
                .line_start_at_or_before(start.saturating_sub(WINDOW_CHUNK_BYTES))
                .unwrap_or(0);
            if next_start < start {
                start = next_start;
                continue;
            }
        }
        let delta_items: Vec<&ItemWithRange> =
            parsed.iter().filter(|item| item.end > offset).collect();
        let selected = select_oldest(&delta_items, limit);
        let omitted = delta_items.len() > selected.len();
        break (
            selected.into_iter().cloned().collect::<Vec<_>>(),
            absolute_consumed,
            omitted,
        );
    };
    let more_in_file = consumed_end < complete_end;
    let has_more = has_omitted_items || more_in_file;
    let after_offset = if has_omitted_items {
        selected_items
            .last()
            .map(|item| item.end)
            .unwrap_or(consumed_end)
    } else {
        consumed_end
    };
    let before_cursor = selected_items
        .first()
        .filter(|item| item.start > 0)
        .and_then(|item| tf.encode_cursor(item.start).ok());
    let after_cursor = tf.encode_cursor(after_offset).ok();
    // The bounded window keeps at least the first line; this only triggers when a
    // single assistant row exceeded the window and no complete line was consumed.
    if consumed_end == offset && selected_items.is_empty() {
        let after = tf.encode_cursor(offset).ok();
        return Ok(empty_page(session_id, true, None, after));
    }
    Ok(ConversationPage {
        session_id: session_id.to_string(),
        available: true,
        items: selected_items.into_iter().map(|item| item.item).collect(),
        has_more,
        before_cursor,
        after_cursor,
    })
}

struct MediaPayload {
    bytes: Vec<u8>,
    media_type: String,
    name: String,
}

fn decode_media_id(media_id: &str) -> Option<(u64, u64, String, String)> {
    if media_id.is_empty() || media_id.len() > 512 {
        return None;
    }
    let raw = base64::Engine::decode(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD,
        media_id.as_bytes(),
    )
    .ok()?;
    let text = String::from_utf8(raw).ok()?;
    let mut parts = text.split('|');
    if parts.next()? != "v1" {
        return None;
    }
    let start: u64 = parts.next()?.parse().ok()?;
    let end: u64 = parts.next()?.parse().ok()?;
    let path = parts.next()?.to_string();
    let hash = parts.next()?.to_string();
    if parts.next().is_some()
        || end <= start
        || end - start > MAX_LINE_BYTES
        || path.is_empty()
        || path.len() > 32
        || !path.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
        || hash.len() != 16
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some((start, end, path, hash))
}

fn extract_block_media(
    object: &serde_json::Map<String, Value>,
    default_name: &str,
) -> Option<MediaPayload> {
    let source = object.get("source")?.as_object()?;
    let source_type = source
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("base64");
    let declared_type = source
        .get("media_type")
        .and_then(Value::as_str)
        .or_else(|| object.get("media_type").and_then(Value::as_str))
        .unwrap_or("application/octet-stream");
    let name = object
        .get("name")
        .or_else(|| object.get("filename"))
        .or_else(|| object.get("file_name"))
        .and_then(Value::as_str)
        .map(sanitize_filename)
        .unwrap_or_else(|| default_name.to_string());
    let bytes = match source_type {
        "base64" => {
            let data = source.get("data").and_then(Value::as_str)?;
            decode_base64(data)?
        }
        "text" => source
            .get("data")
            .and_then(Value::as_str)?
            .as_bytes()
            .to_vec(),
        _ => return None,
    };
    if bytes.is_empty() || bytes.len() > MAX_MEDIA_BYTES {
        return None;
    }
    let media_type = sniff_media_type(declared_type, &bytes);
    Some(MediaPayload {
        bytes,
        media_type,
        name,
    })
}

fn read_media_payload(
    transcript_path: &str,
    session_id: &str,
    media_id: &str,
) -> Option<MediaPayload> {
    let (start, end, path, hash) = decode_media_id(media_id)?;
    let mut tf = TranscriptFile::open(Path::new(transcript_path.trim()))?;
    if end > tf.len {
        return None;
    }
    let raw = tf.read_range(start, end).ok()?;
    let text = String::from_utf8_lossy(&raw);
    if line_hash(&text) != hash {
        return None;
    }
    let value: Value = serde_json::from_str(&text).ok()?;
    if row_str(&value, "sessionId") != Some(session_id) || row_is_sidechain(&value) {
        return None;
    }
    if path == "att" {
        if row_str(&value, "type") != Some("attachment") {
            return None;
        }
        let attachment = value.get("attachment")?.as_object()?;
        let content = attachment.get("content")?.as_object()?;
        let filename = attachment
            .get("filename")
            .or_else(|| attachment.get("displayPath"))
            .and_then(Value::as_str)
            .map(sanitize_filename)
            .unwrap_or_else(|| "file".to_string());
        return match content.get("type").and_then(Value::as_str)? {
            "text" => {
                let file = content.get("file")?.as_object()?;
                let text = file.get("content").and_then(Value::as_str)?.as_bytes();
                if text.len() > MAX_MEDIA_BYTES {
                    return None;
                }
                Some(MediaPayload {
                    bytes: text.to_vec(),
                    media_type: "text/plain; charset=utf-8".to_string(),
                    name: filename,
                })
            }
            "pdf" => {
                let file = content.get("file")?.as_object()?;
                let data = file.get("base64").and_then(Value::as_str)?;
                let bytes = decode_base64(data)?;
                if bytes.len() > MAX_MEDIA_BYTES {
                    return None;
                }
                let media_type = sniff_media_type("application/pdf", &bytes);
                Some(MediaPayload {
                    bytes,
                    media_type,
                    name: filename,
                })
            }
            _ => None,
        };
    }
    let mut parts = path.split('.');
    let first = parts.next()?;
    let content_index: usize = first.strip_prefix('c')?.parse().ok()?;
    let message = value.get("message")?;
    let block = message
        .get("content")?
        .as_array()?
        .get(content_index)?
        .as_object()?;
    let target = if let Some(sub) = parts.next() {
        let sub_index: usize = sub.strip_prefix('s')?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        block
            .get("content")?
            .as_array()?
            .get(sub_index)?
            .as_object()?
    } else {
        block
    };
    extract_block_media(target, "media")
}

pub(crate) async fn get_conversation_media(
    State(state): State<Arc<AppState>>,
    AxumPath((session_id, media_id)): AxumPath<(String, String)>,
) -> Response {
    let transcript_path = {
        let inner = state.inner.read().await;
        inner
            .sessions
            .get(&session_id)
            .map(|s| s.transcript_path.clone())
    };
    let Some(transcript_path) = transcript_path else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "session_not_found", "message": "session not found" })),
        )
            .into_response();
    };
    let payload = tokio::task::spawn_blocking(move || {
        read_media_payload(&transcript_path, &session_id, &media_id)
    })
    .await
    .ok()
    .flatten();
    match payload {
        Some(payload) => binary_response(&payload.bytes, &payload.media_type, &payload.name),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "media_not_found", "message": "media not found" })),
        )
            .into_response(),
    }
}

pub(crate) fn read_conversation_page(
    session_id: &str,
    transcript_path: &str,
    limit: usize,
    before: Option<&str>,
    after: Option<&str>,
) -> Result<ConversationPage, ConversationError> {
    let Some((mut tf, complete_end)) = open_transcript(transcript_path) else {
        return Ok(unavailable_page(session_id));
    };
    let limit = limit.clamp(1, 100);
    match (before, after) {
        (Some(_), Some(_)) => Err(ConversationError::InvalidCursor),
        (Some(cursor), None) => {
            read_latest_or_before(session_id, &mut tf, complete_end, limit, Some(cursor))
        }
        (None, Some(cursor)) => read_after(session_id, &mut tf, complete_end, limit, cursor),
        (None, None) => read_latest_or_before(session_id, &mut tf, complete_end, limit, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_timestamps() {
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:01.250Z"), Some(1_250));
        assert_eq!(
            parse_rfc3339_ms("2024-02-29T12:00:00+01:00"),
            Some(1_709_204_400_000)
        );
        assert_eq!(parse_rfc3339_ms("not-a-timestamp"), None);
        assert_eq!(parse_timestamp_ms(None), 0);
    }

    #[test]
    fn bounds_text_and_tool_input() {
        let (text, truncated) = bound_text("abcdef", 3);
        assert_eq!(text, "abc");
        assert!(truncated);
        let (text, truncated) = bound_text("abc", 3);
        assert_eq!(text, "abc");
        assert!(!truncated);
        let bounded = bound_tool_input(json!({ "x": "a".repeat(MAX_TOOL_INPUT_CHARS + 10) }));
        assert_eq!(bounded["truncated"], true);
    }
}
