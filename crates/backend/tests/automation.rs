//! Tests for the external UI automation adapter protocol (`CommandPromptSubmitter`).

use crc_backend::{
    ArchiveSessionRequest, CommandPromptSubmitter, CreateSessionRequest, PromptSubmissionRequest,
    PromptSubmitOutcome, PromptSubmitter,
};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

fn request() -> PromptSubmissionRequest {
    PromptSubmissionRequest {
        session_id: "session-1".to_string(),
        project: "demo-project".to_string(),
        session_title: "Demo title".to_string(),
        transcript_path: String::new(),
        cwd: String::new(),
        prompt: "hello from test".to_string(),
    }
}

fn setup_dir() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "crc-automation-test-{}-{sequence}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_cmd(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, format!("@echo off\r\n{body}\r\n")).unwrap();
    path
}

#[tokio::test]
async fn parses_adapter_outcomes() {
    let dir = setup_dir();

    let submitted = write_cmd(
        &dir,
        "submitted.cmd",
        r#"echo {"status":"submitted","detail":"entered"}"#,
    );
    let out = CommandPromptSubmitter::new(submitted, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap();
    match out {
        PromptSubmitOutcome::Submitted { detail } => assert_eq!(detail.as_deref(), Some("entered")),
        other => panic!("unexpected outcome: {other:?}"),
    }

    let uncertain = write_cmd(
        &dir,
        "uncertain.cmd",
        r#"echo {"status":"uncertain","detail":"send may have happened"}"#,
    );
    let out = CommandPromptSubmitter::new(uncertain, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap();
    match out {
        PromptSubmitOutcome::Uncertain { detail } => assert_eq!(detail, "send may have happened"),
        other => panic!("unexpected outcome: {other:?}"),
    }

    let failed = write_cmd(
        &dir,
        "failed.cmd",
        r#"echo {"status":"failed","detail":"composer busy"}"#,
    );
    let error = CommandPromptSubmitter::new(failed, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap_err();
    assert_eq!(error, "composer busy");

    let unknown_status = write_cmd(&dir, "unknown.cmd", r#"echo {"status":"weird"}"#);
    let error = CommandPromptSubmitter::new(unknown_status, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap_err();
    assert!(error.contains("unknown status"));

    let non_json_failure = write_cmd(&dir, "bad.cmd", "echo adapter exploded 1>&2\r\nexit /b 1");
    let error = CommandPromptSubmitter::new(non_json_failure, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap_err();
    assert!(error.contains("adapter exploded"));

    let silent_success = write_cmd(&dir, "silent.cmd", "exit /b 0");
    let error = CommandPromptSubmitter::new(silent_success, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap_err();
    assert!(error.contains("no status JSON"));

    let missing = dir.join("does-not-exist.exe");
    let error = CommandPromptSubmitter::new(missing, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap_err();
    assert!(error.contains("failed to start"));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn passes_selection_and_transcript_arguments() {
    let dir = setup_dir();
    let args_file = dir.join("args.txt");
    let script = write_cmd(
        &dir,
        "args.cmd",
        &format!(
            r#"echo %* > "{}"
echo {{"status":"submitted","detail":"ok"}}"#,
            args_file.display()
        ),
    );
    let mut req = request();
    req.transcript_path = r"C:\work\demo\session.jsonl".to_string();
    req.cwd = r"C:\work\demo".to_string();
    let out = CommandPromptSubmitter::new(script, Duration::from_secs(5))
        .submit(req)
        .await
        .unwrap();
    assert!(matches!(out, PromptSubmitOutcome::Submitted { .. }));
    let args = fs::read_to_string(&args_file).unwrap();
    assert!(args.contains("submit-prompt"));
    assert!(args.contains("--session-id session-1"));
    assert!(args.contains("--project demo-project"));
    assert!(args.contains("--session-title \"Demo title\""));
    assert!(args.contains("--select"));
    assert!(args.contains(r"--transcript-path C:\work\demo\session.jsonl"));
    assert!(args.contains(r"--cwd C:\work\demo"));
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn serializes_concurrent_submissions() {
    let dir = setup_dir();
    let log_file = dir.join("order.log");
    let script = write_cmd(
        &dir,
        "serial.cmd",
        &format!(
            r#"echo start >> "{}"
ping -n 2 127.0.0.1 >nul
echo end >> "{}"
echo {{"status":"submitted","detail":"ok"}}"#,
            log_file.display(),
            log_file.display()
        ),
    );
    let submitter = Arc::new(CommandPromptSubmitter::new(script, Duration::from_secs(10)));
    let (first, second) = tokio::join!(submitter.submit(request()), submitter.submit(request()));
    assert!(matches!(
        first.unwrap(),
        PromptSubmitOutcome::Submitted { .. }
    ));
    assert!(matches!(
        second.unwrap(),
        PromptSubmitOutcome::Submitted { .. }
    ));
    let log = fs::read_to_string(&log_file).unwrap();
    let lines: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(lines, vec!["start", "end", "start", "end"]);
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn rejects_submitted_json_on_nonzero_exit_and_times_out_uncertain() {
    let dir = setup_dir();
    let nonzero = write_cmd(
        &dir,
        "nonzero.cmd",
        r#"echo {"status":"submitted","detail":"lied"}
exit /b 3"#,
    );
    let error = CommandPromptSubmitter::new(nonzero, Duration::from_secs(5))
        .submit(request())
        .await
        .unwrap_err();
    assert!(error.contains("exited with"));

    let slow = write_cmd(&dir, "slow.cmd", "ping -n 10 127.0.0.1 >nul");
    let started = std::time::Instant::now();
    let outcome = CommandPromptSubmitter::new(slow, Duration::from_millis(150))
        .submit(request())
        .await
        .unwrap();
    assert!(matches!(outcome, PromptSubmitOutcome::Uncertain { .. }));
    assert!(started.elapsed() < Duration::from_secs(3));
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn invokes_projects_create_and_archive_commands() {
    let dir = setup_dir();
    let projects = write_cmd(
        &dir,
        "projects.cmd",
        r#"echo {"status":"ok","projects":["alpha","beta"]}"#,
    );
    let list = CommandPromptSubmitter::new(projects, Duration::from_secs(5))
        .list_projects()
        .await
        .unwrap();
    assert_eq!(list, vec!["alpha".to_string(), "beta".to_string()]);

    let args_file = dir.join("args.txt");
    let create = write_cmd(
        &dir,
        "create.cmd",
        &format!(
            r#"echo %* > "{}"
echo {{"status":"submitted","detail":"created"}}"#,
            args_file.display()
        ),
    );
    let outcome = CommandPromptSubmitter::new(create, Duration::from_secs(5))
        .create_session(CreateSessionRequest {
            project: "alpha".to_string(),
            prompt: "Build it".to_string(),
        })
        .await
        .unwrap();
    assert!(matches!(outcome, PromptSubmitOutcome::Submitted { .. }));
    let args = fs::read_to_string(&args_file).unwrap();
    assert!(args.contains("create-session --project alpha"));

    let archived = write_cmd(
        &dir,
        "archive.cmd",
        r#"echo {"status":"archived","detail":"removed"}"#,
    );
    let outcome = CommandPromptSubmitter::new(archived, Duration::from_secs(5))
        .archive_session(ArchiveSessionRequest {
            session_id: "session-1".to_string(),
            project: "alpha".to_string(),
            session_title: "Demo".to_string(),
            transcript_path: String::new(),
            cwd: String::new(),
        })
        .await
        .unwrap();
    assert!(matches!(outcome, PromptSubmitOutcome::Submitted { .. }));
    let _ = fs::remove_dir_all(&dir);
}
