//! Tests for the external UI automation adapter protocol (`CommandPromptSubmitter`).

use crc_backend::{
    CommandPromptSubmitter, PromptSubmissionRequest, PromptSubmitOutcome, PromptSubmitter,
};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

fn request() -> PromptSubmissionRequest {
    PromptSubmissionRequest {
        session_id: "session-1".to_string(),
        project: "demo-project".to_string(),
        session_title: "Demo title".to_string(),
        prompt: "hello from test".to_string(),
    }
}

fn setup_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("crc-automation-test-{}", std::process::id()));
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
