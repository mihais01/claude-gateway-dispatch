//! Integration tests for the crc-hook binary against a mock local backend.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const HOOK_EXE: &str = env!("CARGO_BIN_EXE_crc-hook");

struct MockBackend {
    url: String,
    received: Arc<Mutex<Vec<String>>>,
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn spawn_mock(status_line: &'static str, body: &'static str, delay: Duration) -> MockBackend {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let n = match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_bytes(&raw, b"\r\n\r\n") {
                        header_end = Some(pos);
                        let head = String::from_utf8_lossy(&raw[..pos]).to_string();
                        for line in head.lines() {
                            if let Some((key, value)) = line.split_once(':') {
                                if key.trim().eq_ignore_ascii_case("content-length") {
                                    content_length = value.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(pos) = header_end {
                    if raw.len() >= pos + 4 + content_length {
                        break;
                    }
                }
            }
            received_clone
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&raw).to_string());
            if !delay.is_zero() {
                thread::sleep(delay);
            }
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    MockBackend {
        url: format!("http://{addr}"),
        received,
    }
}

struct HookRun {
    stdout: String,
    success: bool,
    elapsed: Duration,
}

fn run_hook(stdin: &str, envs: &[(&str, &str)]) -> HookRun {
    let mut child = Command::new(HOOK_EXE)
        .env_remove("CRC_BACKEND_URL")
        .env_remove("CRC_HOOK_INTERACTIVE")
        .env_remove("CRC_INTERACTION_TIMEOUT_MS")
        .envs(envs.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("crc-hook did not exit within 10 seconds");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    HookRun {
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        success: output.status.success(),
        elapsed: start.elapsed(),
    }
}

fn permission_payload() -> String {
    serde_json::json!({
        "session_id": "session-1",
        "cwd": "C:\\\\work\\\\demo-project",
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "echo ok" }
    })
    .to_string()
}

const ALLOW_BODY: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;
const DENY_BODY: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"deny","message":"stop"}}}"#;

#[test]
fn permission_request_returns_exact_allow_and_deny_decisions() {
    let allow = spawn_mock("200 OK", ALLOW_BODY, Duration::ZERO);
    let run = run_hook(&permission_payload(), &[("CRC_BACKEND_URL", &allow.url)]);
    assert!(run.success);
    assert_eq!(run.stdout, ALLOW_BODY);
    let requests = allow.received.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with("POST /api/v1/hooks/ingest?wait=1 HTTP/1.1"));
    assert!(requests[0].contains("\"hook_event_name\":\"PermissionRequest\""));

    let deny = spawn_mock("200 OK", DENY_BODY, Duration::ZERO);
    let run = run_hook(&permission_payload(), &[("CRC_BACKEND_URL", &deny.url)]);
    assert!(run.success);
    assert_eq!(run.stdout, DENY_BODY);
}

#[test]
fn permission_request_waits_for_backend_before_returning_decision() {
    let allow = spawn_mock("200 OK", ALLOW_BODY, Duration::from_millis(180));
    let run = run_hook(&permission_payload(), &[("CRC_BACKEND_URL", &allow.url)]);
    assert!(run.success);
    assert_eq!(run.stdout, ALLOW_BODY);
    assert!(
        run.elapsed >= Duration::from_millis(150),
        "hook should block until the backend decides, elapsed {:?}",
        run.elapsed
    );
}

#[test]
fn unexpected_responses_fall_back_to_local_prompt() {
    // A non-decision JSON response is treated as "no remote decision".
    let ok_body = spawn_mock("200 OK", r#"{"ok":true,"seq":7}"#, Duration::ZERO);
    let run = run_hook(&permission_payload(), &[("CRC_BACKEND_URL", &ok_body.url)]);
    assert!(run.success);
    assert!(run.stdout.is_empty());

    // A malformed decision is ignored.
    let weird = spawn_mock(
        "200 OK",
        r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"maybe"}}}"#,
        Duration::ZERO,
    );
    let run = run_hook(&permission_payload(), &[("CRC_BACKEND_URL", &weird.url)]);
    assert!(run.success);
    assert!(run.stdout.is_empty());

    // Expiry / no-decision response.
    let no_content = spawn_mock("204 No Content", "", Duration::ZERO);
    let run = run_hook(
        &permission_payload(),
        &[("CRC_BACKEND_URL", &no_content.url)],
    );
    assert!(run.success);
    assert!(run.stdout.is_empty());
}

#[test]
fn backend_unavailable_falls_back_without_blocking() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let url = format!("http://{addr}");
    let run = run_hook(&permission_payload(), &[("CRC_BACKEND_URL", &url)]);
    assert!(run.success);
    assert!(run.stdout.is_empty());
    assert!(run.elapsed < Duration::from_secs(3));
}

#[test]
fn non_interactive_events_are_forwarded_without_stdout() {
    let backend = spawn_mock("200 OK", r#"{"ok":true,"seq":1}"#, Duration::ZERO);
    let payload = serde_json::json!({
        "session_id": "session-1",
        "cwd": "C:\\\\work\\\\demo-project",
        "hook_event_name": "SessionStart",
        "source": "startup"
    })
    .to_string();
    let run = run_hook(&payload, &[("CRC_BACKEND_URL", &backend.url)]);
    assert!(run.success);
    assert!(run.stdout.is_empty());
    let requests = backend.received.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].starts_with("POST /api/v1/hooks/ingest HTTP/1.1"));
}

#[test]
fn interactive_mode_can_be_disabled_by_env() {
    let backend = spawn_mock("200 OK", ALLOW_BODY, Duration::ZERO);
    let run = run_hook(
        &permission_payload(),
        &[
            ("CRC_BACKEND_URL", &backend.url),
            ("CRC_HOOK_INTERACTIVE", "0"),
        ],
    );
    assert!(run.success);
    assert!(
        run.stdout.is_empty(),
        "non-interactive relay must never return decisions"
    );
    let requests = backend.received.lock().unwrap();
    assert!(requests[0].starts_with("POST /api/v1/hooks/ingest HTTP/1.1"));
}

#[test]
fn invalid_stdin_exits_silently() {
    let run = run_hook("not json", &[("CRC_BACKEND_URL", "http://127.0.0.1:1")]);
    assert!(run.success);
    assert!(run.stdout.is_empty());
}
