//! Claude Code hook relay for Claude Remote Control (Step 1 demo).
//!
//! Reads the hook payload from stdin and forwards it to the local backend over
//! loopback HTTP. Designed to be non-blocking: it always exits 0, never writes
//! to stdout, and gives up quickly if the backend is unavailable so Claude Code
//! continues working normally.

use std::env;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

const DEFAULT_URL: &str = "http://127.0.0.1:8787";
const INGEST_PATH: &str = "/api/v1/hooks/ingest";
const IO_TIMEOUT: Duration = Duration::from_millis(400);

struct HttpTarget {
    host_port: String,
    host_header: String,
    path: String,
}

fn parse_http_url(url: &str) -> Option<HttpTarget> {
    let rest = url.strip_prefix("http://")?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if host_port.is_empty() {
        return None;
    }
    let host_header = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:80")
    };
    let host_port = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:80")
    };
    Some(HttpTarget {
        host_port,
        host_header,
        path: format!("{path}{INGEST_PATH}"),
    })
}

fn post_payload(url: &str, body: &str) -> bool {
    let Some(target) = parse_http_url(url) else {
        return false;
    };
    let Ok(addrs) = target.host_port.to_socket_addrs() else {
        return false;
    };
    let mut stream = None;
    for addr in addrs {
        if let Ok(s) = TcpStream::connect_timeout(&addr, IO_TIMEOUT) {
            stream = Some(s);
            break;
        }
    }
    let Some(mut stream) = stream else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        target.path,
        target.host_header,
        body.len(),
        body
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut response_head = [0u8; 64];
    let Ok(n) = stream.read(&mut response_head) else {
        return false;
    };
    let head = String::from_utf8_lossy(&response_head[..n]);
    head.starts_with("HTTP/1.1 2") || head.starts_with("HTTP/1.0 2")
}

fn debug_log(message: &str) {
    if env::var("CRC_HOOK_DEBUG").ok().as_deref() == Some("1") {
        eprintln!("[crc-hook] {message}");
    }
}

fn main() {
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
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Object(_)) => {}
        _ => {
            debug_log("payload is not a JSON object, ignoring");
            return;
        }
    }
    if post_payload(&url, trimmed) {
        debug_log("forwarded event to backend");
    } else {
        debug_log("backend unavailable or rejected payload; exiting without blocking Claude");
    }
}
