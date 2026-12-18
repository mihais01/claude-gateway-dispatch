//! Prompt submitter that invokes the external UI Automation helper (`crc-uia`).

use crate::prompts::{
    ArchiveSessionRequest, CreateSessionRequest, PromptSubmissionRequest, PromptSubmitOutcome,
    PromptSubmitter, UnavailablePromptSubmitter,
};
use crate::state::Config;
use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Mutex;

const MAX_DETAIL_CHARS: usize = 500;

pub struct CommandPromptSubmitter {
    command: PathBuf,
    timeout: Duration,
    lock: Arc<Mutex<()>>,
}

impl CommandPromptSubmitter {
    pub fn new(command: PathBuf, timeout: Duration) -> Self {
        Self {
            command,
            timeout,
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Uses an explicitly configured command, otherwise a sibling `crc-uia` binary.
    pub fn resolve(explicit: Option<&str>, timeout: Duration) -> Arc<dyn PromptSubmitter> {
        let explicit = explicit
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let command = explicit.or_else(|| {
            let exe = std::env::current_exe().ok()?;
            let dir = exe.parent()?;
            for name in ["crc-uia.exe", "crc-uia"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            None
        });
        match command {
            Some(command) => Arc::new(Self {
                command,
                timeout,
                lock: Arc::new(Mutex::new(())),
            }),
            None => Arc::new(UnavailablePromptSubmitter),
        }
    }

    /// Uses `CRC_UIA_COMMAND` when set, otherwise a sibling `crc-uia` binary.
    pub fn from_env(config: &Config) -> Arc<dyn PromptSubmitter> {
        let explicit = std::env::var("CRC_UIA_COMMAND").ok();
        Self::resolve(
            explicit.as_deref(),
            Duration::from_millis(config.automation_submit_timeout_ms),
        )
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

enum HelperRun {
    Finished {
        success: bool,
        stdout: String,
        stderr: String,
    },
    TimedOut,
}

impl CommandPromptSubmitter {
    async fn run_helper(
        &self,
        args: Vec<String>,
        stdin_data: Option<String>,
    ) -> Result<HelperRun, String> {
        let started = Instant::now();
        let _guard = match tokio::time::timeout(self.timeout, self.lock.lock()).await {
            Ok(guard) => guard,
            Err(_) => {
                return Err(
                    "another UI automation operation is in progress; request was not sent"
                        .to_string(),
                )
            }
        };
        let remaining = self.timeout.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(
                "timed out waiting for UI automation adapter lock; request was not sent"
                    .to_string(),
            );
        }
        let mut command = Command::new(&self.command);
        command.args(&args);
        if stdin_data.is_some() {
            command.stdin(Stdio::piped());
        }
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("failed to start UI automation adapter: {e}"))?;
        if let (Some(mut stdin), Some(data)) = (child.stdin.take(), stdin_data) {
            stdin
                .write_all(data.as_bytes())
                .await
                .map_err(|e| format!("failed to pass data to UI automation adapter: {e}"))?;
        }
        match tokio::time::timeout(remaining, child.wait_with_output()).await {
            Ok(Ok(output)) => Ok(HelperRun::Finished {
                success: output.status.success(),
                stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            }),
            Ok(Err(error)) => Err(format!("UI automation adapter failed: {error}")),
            Err(_) => Ok(HelperRun::TimedOut),
        }
    }
}

fn parse_action_outcome(run: HelperRun) -> Result<PromptSubmitOutcome, String> {
    let HelperRun::Finished {
        success,
        stdout,
        stderr,
    } = run
    else {
        return Ok(PromptSubmitOutcome::Uncertain {
            detail: "UI automation adapter timed out".to_string(),
        });
    };
    if let Ok(value) = serde_json::from_str::<Value>(&stdout) {
        let status = value.get("status").and_then(Value::as_str).unwrap_or("");
        let detail = value
            .get("detail")
            .and_then(Value::as_str)
            .map(|s| truncate(s, MAX_DETAIL_CHARS));
        match status {
            "submitted" | "archived" => {
                if !success {
                    return Err(format!(
                        "UI automation adapter exited unsuccessfully after reporting {status}"
                    ));
                }
                return Ok(PromptSubmitOutcome::Submitted { detail });
            }
            "uncertain" => {
                return Ok(PromptSubmitOutcome::Uncertain {
                    detail: detail.unwrap_or_else(|| {
                        "automation adapter reported uncertain result".to_string()
                    }),
                });
            }
            "failed" => {
                return Err(
                    detail.unwrap_or_else(|| "automation adapter reported failure".to_string())
                );
            }
            _ => {
                return Err(format!(
                    "UI automation adapter returned unknown status: {}",
                    truncate(&stdout, 200)
                ));
            }
        }
    }
    if success {
        return Err("UI automation adapter returned no status JSON".to_string());
    }
    let message = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        "UI automation adapter exited unsuccessfully".to_string()
    };
    Err(truncate(&message, MAX_DETAIL_CHARS))
}

impl PromptSubmitter for CommandPromptSubmitter {
    fn submit<'a>(
        &'a self,
        request: PromptSubmissionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            // Serialize UI-mutating adapter invocations in-process; the helper
            // also takes a named Windows mutex for cross-process safety.
            let started = Instant::now();
            let _guard =
                match tokio::time::timeout(self.timeout, self.lock.lock()).await {
                    Ok(guard) => guard,
                    Err(_) => return Err(
                        "another UI automation operation is in progress; prompt was not submitted"
                            .to_string(),
                    ),
                };
            let remaining = self.timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(
                    "timed out waiting for UI automation adapter lock; prompt was not submitted"
                        .to_string(),
                );
            }
            let mut command = Command::new(&self.command);
            command
                .arg("submit-prompt")
                .arg("--session-id")
                .arg(&request.session_id)
                .arg("--project")
                .arg(&request.project)
                .arg("--session-title")
                .arg(&request.session_title)
                .arg("--select");
            if !request.transcript_path.trim().is_empty() {
                command
                    .arg("--transcript-path")
                    .arg(&request.transcript_path);
            }
            if !request.cwd.trim().is_empty() {
                command.arg("--cwd").arg(&request.cwd);
            }
            let mut child = command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("failed to start UI automation adapter: {e}"))?;

            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(request.prompt.as_bytes())
                    .await
                    .map_err(|e| format!("failed to pass prompt to UI automation adapter: {e}"))?;
            }

            let output = match tokio::time::timeout(remaining, child.wait_with_output()).await {
                Ok(Ok(output)) => output,
                Ok(Err(error)) => {
                    return Err(format!("UI automation adapter failed: {error}"));
                }
                Err(_) => {
                    return Ok(PromptSubmitOutcome::Uncertain {
                        detail: "UI automation adapter timed out".to_string(),
                    });
                }
            };

            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

            if let Ok(value) = serde_json::from_str::<Value>(&stdout) {
                let status = value.get("status").and_then(Value::as_str).unwrap_or("");
                let detail = value
                    .get("detail")
                    .and_then(Value::as_str)
                    .map(|s| truncate(s, MAX_DETAIL_CHARS));
                match status {
                    "submitted" => {
                        if !output.status.success() {
                            return Err(format!(
                                "UI automation adapter exited with {} after reporting submitted",
                                output.status
                            ));
                        }
                        return Ok(PromptSubmitOutcome::Submitted { detail });
                    }
                    "uncertain" => {
                        return Ok(PromptSubmitOutcome::Uncertain {
                            detail: detail.unwrap_or_else(|| {
                                "automation adapter reported uncertain delivery".to_string()
                            }),
                        });
                    }
                    "failed" => {
                        return Err(detail
                            .unwrap_or_else(|| "automation adapter reported failure".to_string()));
                    }
                    _ => {
                        return Err(format!(
                            "UI automation adapter returned unknown status: {}",
                            truncate(&stdout, 200)
                        ));
                    }
                }
            }

            if output.status.success() {
                return Err("UI automation adapter returned no status JSON".to_string());
            }
            let message = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                format!("UI automation adapter exited with {}", output.status)
            };
            Err(truncate(&message, MAX_DETAIL_CHARS))
        })
    }

    fn list_projects<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, String>> + Send + 'a>> {
        Box::pin(async move {
            let run = self
                .run_helper(vec!["list-projects".to_string()], None)
                .await?;
            let HelperRun::Finished {
                success,
                stdout,
                stderr,
            } = run
            else {
                return Err("UI automation adapter timed out listing projects".to_string());
            };
            if let Ok(value) = serde_json::from_str::<Value>(&stdout) {
                if success && value.get("status").and_then(Value::as_str) == Some("ok") {
                    return Ok(value
                        .get("projects")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default());
                }
                if let Some(detail) = value.get("detail").and_then(Value::as_str) {
                    return Err(truncate(detail, MAX_DETAIL_CHARS));
                }
            }
            let message = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                "UI automation adapter returned no project list".to_string()
            };
            Err(truncate(&message, MAX_DETAIL_CHARS))
        })
    }

    fn create_session<'a>(
        &'a self,
        request: CreateSessionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            let run = self
                .run_helper(
                    vec![
                        "create-session".to_string(),
                        "--project".to_string(),
                        request.project,
                    ],
                    Some(request.prompt),
                )
                .await?;
            parse_action_outcome(run)
        })
    }

    fn archive_session<'a>(
        &'a self,
        request: ArchiveSessionRequest,
    ) -> Pin<Box<dyn Future<Output = Result<PromptSubmitOutcome, String>> + Send + 'a>> {
        Box::pin(async move {
            let mut args = vec![
                "archive-session".to_string(),
                "--session-id".to_string(),
                request.session_id.clone(),
                "--project".to_string(),
                request.project.clone(),
                "--session-title".to_string(),
                request.session_title.clone(),
            ];
            if !request.transcript_path.trim().is_empty() {
                args.push("--transcript-path".to_string());
                args.push(request.transcript_path);
            }
            if !request.cwd.trim().is_empty() {
                args.push("--cwd".to_string());
                args.push(request.cwd);
            }
            let run = self.run_helper(args, None).await?;
            parse_action_outcome(run)
        })
    }
}
