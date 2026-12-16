//! Claude Code hook relay for Claude Remote Control.
//!
//! Non-blocking hooks forward the payload to the local backend and exit
//! immediately, never blocking Claude Code on backend availability.
//! `PermissionRequest` hooks ask the backend to hold the request while a remote
//! or local decision is pending, then print the exact documented hook response.
//! Any backend failure, timeout, or unexpected response falls back to Claude
//! Code's normal local permission prompt by exiting 0 without stdout. The relay
//! never fabricates an approval.

use std::env;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const DEFAULT_URL: &str = "http://127.0.0.1:8787";
const INGEST_PATH: &str = "/api/v1/hooks/ingest";
const NON_INTERACTIVE_TIMEOUT: Duration = Duration::from_millis(400);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(400);
const DEFAULT_INTERACTION_TIMEOUT_MS: u64 = 120_000;
const INTERACTIVE_MARGIN: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    body: String,
}

struct HttpTarget {
    host_port: String,
    host_header: String,
    path: String,
}

fn build_target(base_url: &str, request_path: &str) -> Option<HttpTarget> {
    let rest = base_url.strip_prefix("http://")?;
    let (host_port, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if host_port.is_empty() {
        return None;
    }
    let host_port = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:80")
    };
    Some(HttpTarget {
        host_header: host_port.clone(),
        host_port,
        path: format!("{}{}", base_path.trim_end_matches('/'), request_path),
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let line_end = find_subslice(data, b"\r\n").ok_or("malformed chunked body")?;
        let size_line = std::str::from_utf8(&data[..line_end]).map_err(|_| "invalid chunk size")?;
        let size = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| "invalid chunk size")?;
        data = &data[line_end + 2..];
        if size == 0 {
            break;
        }
        if data.len() < size + 2 {
            return Err("truncated chunked body".to_string());
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
    Ok(out)
}

fn parse_http_response(raw: &[u8]) -> Result<HttpResponse, String> {
    let split = find_subslice(raw, b"\r\n\r\n").ok_or("incomplete HTTP response")?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| "non-UTF8 HTTP headers")?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or("missing HTTP status")?;
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = decode_chunked(&body)?;
    }
    let body = String::from_utf8(body).map_err(|_| "non-UTF8 HTTP body")?;
    Ok(HttpResponse { status, body })
}

fn post(
    base_url: &str,
    request_path: &str,
    body: &str,
    read_timeout: Duration,
) -> Result<HttpResponse, String> {
    let target = build_target(base_url, request_path).ok_or("invalid backend URL")?;
    let addrs = target
        .host_port
        .to_socket_addrs()
        .map_err(|e| format!("resolve failed: {e}"))?;
    let mut stream = None;
    for addr in addrs {
        if let Ok(candidate) = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            stream = Some(candidate);
            break;
        }
    }
    let Some(mut stream) = stream else {
        return Err("connection failed".to_string());
    };
    let _ = stream.set_write_timeout(Some(CONNECT_TIMEOUT));
    let _ = stream.set_read_timeout(Some(read_timeout));

    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        target.path,
        target.host_header,
        body.len(),
        body
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("write failed: {e}"))?;

    let mut raw = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buffer[..n]);
                if raw.len() > MAX_RESPONSE_BYTES {
                    return Err("response too large".to_string());
                }
            }
            Err(e) => return Err(format!("read failed: {e}")),
        }
    }
    parse_http_response(&raw)
}

/// Returns the exact body to print on stdout if (and only if) the backend
/// returned a valid PermissionRequest decision. Anything else yields `None`.
fn valid_permission_decision(body: &str) -> Option<String> {
    let trimmed = body.trim();
    let value: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let output = value.get("hookSpecificOutput")?;
    if output.get("hookEventName")?.as_str()? != "PermissionRequest" {
        return None;
    }
    let behavior = output.get("decision")?.get("behavior")?.as_str()?;
    if behavior != "allow" && behavior != "deny" {
        return None;
    }
    Some(trimmed.to_string())
}

fn debug_log(message: &str) {
    if env::var("CRC_HOOK_DEBUG").ok().as_deref() == Some("1") {
        eprintln!("[crc-hook] {message}");
    }
}

fn interactions_disabled() -> bool {
    env::var("CRC_HOOK_INTERACTIVE").ok().is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off"
        )
    })
}

fn interaction_timeout_ms() -> u64 {
    env::var("CRC_INTERACTION_TIMEOUT_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|v| *v >= 1_000)
        .unwrap_or(DEFAULT_INTERACTION_TIMEOUT_MS)
}

fn run() {
    let url = env::var("CRC_BACKEND_URL").unwrap_or_else(|_| DEFAULT_URL.to_string());

    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        debug_log("failed to read stdin");
        return;
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        debug_log("empty payload, nothing to forward");
        return;
    }
    let payload: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(serde_json::Value::Object(map)) => serde_json::Value::Object(map),
        _ => {
            debug_log("payload is not a JSON object, ignoring");
            return;
        }
    };
    let event = payload
        .get("hook_event_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");

    if event == "PermissionRequest" && !interactions_disabled() {
        let wait_ms = interaction_timeout_ms();
        let read_timeout = Duration::from_millis(wait_ms) + INTERACTIVE_MARGIN;
        match post(
            &url,
            &format!("{INGEST_PATH}?wait=1"),
            trimmed,
            read_timeout,
        ) {
            Ok(response) if response.status == 200 => {
                if let Some(decision) = valid_permission_decision(&response.body) {
                    debug_log("returned remote permission decision");
                    println!("{decision}");
                } else {
                    debug_log(
                        "backend response was not a valid permission decision; local fallback",
                    );
                }
            }
            Ok(response) => debug_log(&format!(
                "backend returned status {}; falling back to local permission prompt",
                response.status
            )),
            Err(error) => debug_log(&format!(
                "backend request failed ({error}); falling back to local permission prompt"
            )),
        }
        return;
    }

    match post(&url, INGEST_PATH, trimmed, NON_INTERACTIVE_TIMEOUT) {
        Ok(response) if (200..300).contains(&response.status) => debug_log("forwarded event"),
        Ok(response) => debug_log(&format!("backend returned status {}", response.status)),
        Err(error) => debug_log(&format!(
            "backend unavailable ({error}); exiting without blocking Claude"
        )),
    }
}

fn main() {
    run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_target_with_query() {
        let target = build_target("http://127.0.0.1:8787", "/api/v1/hooks/ingest?wait=1").unwrap();
        assert_eq!(target.host_port, "127.0.0.1:8787");
        assert_eq!(target.host_header, "127.0.0.1:8787");
        assert_eq!(target.path, "/api/v1/hooks/ingest?wait=1");
    }

    #[test]
    fn parses_plain_and_chunked_responses() {
        let plain = parse_http_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}").unwrap();
        assert_eq!(plain.status, 200);
        assert_eq!(plain.body, "{}");

        let chunked = parse_http_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"a\":1}\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(chunked.body, "{\"a\":1}");

        assert_eq!(
            parse_http_response(b"HTTP/1.1 204 No Content\r\n\r\n")
                .unwrap()
                .status,
            204
        );
    }

    #[test]
    fn accepts_only_valid_permission_decisions() {
        let allow = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;
        assert_eq!(valid_permission_decision(allow).as_deref(), Some(allow));
        let deny = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"no"}}}"#;
        assert_eq!(valid_permission_decision(deny).as_deref(), Some(deny));
        assert!(valid_permission_decision(r#"{"ok":true,"seq":1}"#).is_none());
        assert!(valid_permission_decision(
            r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"maybe"}}}"#
        )
        .is_none());
        assert!(valid_permission_decision(
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","decision":{"behavior":"allow"}}}"#
        )
        .is_none());
        assert!(valid_permission_decision("not json").is_none());
    }
}
