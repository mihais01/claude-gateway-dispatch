//! Configuration loading: defaults < TOML file < environment overrides.

use crate::automation::CommandPromptSubmitter;
use crate::notifications::{build_notification_provider, NotificationProvider};
use crate::prompts::PromptSubmitter;
use crate::state::Config;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct FileConfig {
    pub bind_local: Option<String>,
    pub bind_remote: Option<String>,
    pub data_dir: Option<String>,
    pub log_dir: Option<String>,
    pub database_path: Option<String>,
    pub log_level: Option<String>,
    pub uia_command: Option<String>,
    pub interaction_ttl_ms: Option<u64>,
    pub pairing_ttl_ms: Option<u64>,
    pub prompt_confirm_timeout_ms: Option<u64>,
    pub automation_submit_timeout_ms: Option<u64>,
    pub event_retention_days: Option<u64>,
    pub pairing_rate_limit_attempts: Option<u32>,
    pub pairing_rate_limit_window_ms: Option<u64>,
    pub pairing_global_rate_limit_attempts: Option<u32>,
    pub notifications_enabled: Option<bool>,
    pub ntfy_url: Option<String>,
    pub ntfy_topic: Option<String>,
    pub ntfy_token: Option<String>,
    pub ntfy_username: Option<String>,
    pub ntfy_password: Option<String>,
    pub notification_reminder_ms: Option<u64>,
    pub notification_quiet_hours_enabled: Option<bool>,
    pub notification_quiet_hours_start_minutes: Option<u32>,
    pub notification_quiet_hours_end_minutes: Option<u32>,
    pub notification_privacy_safe_content: Option<bool>,
    pub notification_include_project_name: Option<bool>,
    pub notification_quiet_hours_bypass_urgent: Option<bool>,
    pub notification_max_attempts: Option<u32>,
    pub notification_retry_base_ms: Option<u64>,
}

#[derive(Clone)]
pub struct EffectiveConfig {
    pub bind_local: String,
    pub bind_remote: Option<String>,
    pub config: Config,
    pub submitter: Arc<dyn PromptSubmitter>,
    pub notifier: Arc<dyn NotificationProvider>,
    pub database_path: PathBuf,
    pub data_dir: PathBuf,
    pub log_dir: PathBuf,
    pub log_level: String,
    pub config_path: Option<PathBuf>,
}

pub type EnvLookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_value(env: EnvLookup<'_>, key: &str) -> Option<String> {
    non_empty(env(key))
}

fn env_parsed<T: std::str::FromStr>(env: EnvLookup<'_>, key: &str) -> Result<Option<T>, String> {
    match env_value(env, key) {
        Some(raw) => raw
            .parse::<T>()
            .map(Some)
            .map_err(|_| format!("invalid value for {key}: {raw}")),
        None => Ok(None),
    }
}

fn env_bool(env: EnvLookup<'_>, key: &str) -> Result<Option<bool>, String> {
    match env_value(env, key) {
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(Some(true)),
            "0" | "false" | "no" | "off" => Ok(Some(false)),
            _ => Err(format!("invalid boolean value for {key}: {raw}")),
        },
        None => Ok(None),
    }
}

fn resolve_path(value: &str, base: Option<&Path>) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        path
    } else if let Some(base) = base {
        base.join(path)
    } else {
        path
    }
}

/// OS-convention directories: (config_dir, data_dir, log_dir).
pub fn default_dirs(env: EnvLookup<'_>) -> (PathBuf, PathBuf, PathBuf) {
    let config_dir = if let Some(appdata) = env_value(env, "APPDATA") {
        PathBuf::from(appdata).join("claude-remote-control")
    } else if let Some(xdg) = env_value(env, "XDG_CONFIG_HOME") {
        PathBuf::from(xdg).join("claude-remote-control")
    } else {
        PathBuf::from(env_value(env, "HOME").unwrap_or_else(|| ".".to_string()))
            .join(".config")
            .join("claude-remote-control")
    };
    let data_dir = if let Some(local) = env_value(env, "LOCALAPPDATA") {
        PathBuf::from(local)
            .join("claude-remote-control")
            .join("data")
    } else if let Some(xdg) = env_value(env, "XDG_DATA_HOME") {
        PathBuf::from(xdg).join("claude-remote-control")
    } else {
        PathBuf::from(env_value(env, "HOME").unwrap_or_else(|| ".".to_string()))
            .join(".local")
            .join("share")
            .join("claude-remote-control")
    };
    let log_dir = if let Some(local) = env_value(env, "LOCALAPPDATA") {
        PathBuf::from(local)
            .join("claude-remote-control")
            .join("logs")
    } else if let Some(xdg) = env_value(env, "XDG_STATE_HOME") {
        PathBuf::from(xdg)
            .join("claude-remote-control")
            .join("logs")
    } else {
        PathBuf::from(env_value(env, "HOME").unwrap_or_else(|| ".".to_string()))
            .join(".local")
            .join("state")
            .join("claude-remote-control")
            .join("logs")
    };
    (config_dir, data_dir, log_dir)
}

pub fn parse_file_config(text: &str) -> Result<FileConfig, String> {
    toml::from_str::<FileConfig>(text).map_err(|e| format!("invalid config TOML: {e}"))
}

/// Resolves defaults, optional file values, and environment overrides.
pub fn resolve_config(file: FileConfig, env: EnvLookup<'_>) -> Result<EffectiveConfig, String> {
    let defaults = Config::default();
    let (_, default_data_dir, default_log_dir) = default_dirs(env);

    let bind_local = env_value(env, "CRC_BIND_LOCAL")
        .or(file.bind_local)
        .unwrap_or_else(|| "127.0.0.1:8787".to_string());
    let local_addr: std::net::SocketAddr = bind_local
        .parse()
        .map_err(|_| format!("bind_local must be a loopback IP:port address (got {bind_local})"))?;
    if !local_addr.ip().is_loopback() {
        return Err(format!(
            "bind_local must bind a loopback address; refusing {bind_local}"
        ));
    }
    let bind_remote = env_value(env, "CRC_BIND_REMOTE").or(file.bind_remote);
    let bind_remote = non_empty(bind_remote);
    if let Some(remote) = bind_remote.as_deref() {
        let remote_addr: std::net::SocketAddr = remote.parse().map_err(|_| {
            format!("bind_remote must be an IP:port address on a private interface (got {remote})")
        })?;
        if remote_addr.ip().is_unspecified() {
            return Err(
                "bind_remote must be a specific private interface address, not 0.0.0.0/[::]"
                    .to_string(),
            );
        }
    }

    let data_dir = env_value(env, "CRC_DATA_DIR")
        .or(file.data_dir)
        .map(PathBuf::from)
        .unwrap_or(default_data_dir);
    let log_dir = env_value(env, "CRC_LOG_DIR")
        .or(file.log_dir)
        .map(PathBuf::from)
        .unwrap_or(default_log_dir);

    let database_path = match env_value(env, "CRC_DATABASE_PATH").or(file.database_path) {
        Some(raw) => resolve_path(&raw, Some(&data_dir)),
        None => data_dir.join("claude-remote-control.sqlite3"),
    };
    let log_level = env_value(env, "CRC_LOG_LEVEL")
        .or(file.log_level)
        .unwrap_or_else(|| "info".to_string());
    let uia_command = env_value(env, "CRC_UIA_COMMAND").or(file.uia_command);

    let config = Config {
        interaction_ttl_ms: env_parsed(env, "CRC_INTERACTION_TTL_MS")?
            .or(file.interaction_ttl_ms)
            .unwrap_or(defaults.interaction_ttl_ms),
        pairing_ttl_ms: env_parsed(env, "CRC_PAIRING_TTL_MS")?
            .or(file.pairing_ttl_ms)
            .unwrap_or(defaults.pairing_ttl_ms),
        prompt_confirm_timeout_ms: env_parsed(env, "CRC_PROMPT_CONFIRM_TIMEOUT_MS")?
            .or(file.prompt_confirm_timeout_ms)
            .unwrap_or(defaults.prompt_confirm_timeout_ms),
        automation_submit_timeout_ms: env_parsed(env, "CRC_PROMPT_SUBMIT_TIMEOUT_MS")?
            .or(file.automation_submit_timeout_ms)
            .unwrap_or(defaults.automation_submit_timeout_ms),
        event_retention_days: env_parsed(env, "CRC_EVENT_RETENTION_DAYS")?
            .or(file.event_retention_days)
            .unwrap_or(defaults.event_retention_days),
        pairing_rate_limit_attempts: env_parsed(env, "CRC_PAIRING_RATE_LIMIT_ATTEMPTS")?
            .or(file.pairing_rate_limit_attempts)
            .unwrap_or(defaults.pairing_rate_limit_attempts),
        pairing_rate_limit_window_ms: env_parsed(env, "CRC_PAIRING_RATE_LIMIT_WINDOW_MS")?
            .or(file.pairing_rate_limit_window_ms)
            .unwrap_or(defaults.pairing_rate_limit_window_ms),
        pairing_global_rate_limit_attempts: env_parsed(
            env,
            "CRC_PAIRING_GLOBAL_RATE_LIMIT_ATTEMPTS",
        )?
        .or(file.pairing_global_rate_limit_attempts)
        .unwrap_or(defaults.pairing_global_rate_limit_attempts),
        notifications_enabled: env_bool(env, "CRC_NOTIFICATIONS_ENABLED")?
            .or(file.notifications_enabled)
            .unwrap_or(defaults.notifications_enabled),
        ntfy_url: env_value(env, "CRC_NTFY_URL").or(file.ntfy_url),
        ntfy_topic: env_value(env, "CRC_NTFY_TOPIC").or(file.ntfy_topic),
        ntfy_token: env_value(env, "CRC_NTFY_TOKEN").or(file.ntfy_token),
        ntfy_username: env_value(env, "CRC_NTFY_USERNAME").or(file.ntfy_username),
        ntfy_password: env_value(env, "CRC_NTFY_PASSWORD").or(file.ntfy_password),
        notification_reminder_ms: env_parsed(env, "CRC_NOTIFICATION_REMINDER_MS")?
            .or(file.notification_reminder_ms)
            .unwrap_or(defaults.notification_reminder_ms),
        notification_quiet_hours_enabled: env_bool(env, "CRC_NOTIFICATION_QUIET_HOURS_ENABLED")?
            .or(file.notification_quiet_hours_enabled)
            .unwrap_or(defaults.notification_quiet_hours_enabled),
        notification_quiet_hours_start_minutes: env_parsed(
            env,
            "CRC_NOTIFICATION_QUIET_START_MINUTES",
        )?
        .or(file.notification_quiet_hours_start_minutes)
        .unwrap_or(defaults.notification_quiet_hours_start_minutes),
        notification_quiet_hours_end_minutes: env_parsed(
            env,
            "CRC_NOTIFICATION_QUIET_END_MINUTES",
        )?
        .or(file.notification_quiet_hours_end_minutes)
        .unwrap_or(defaults.notification_quiet_hours_end_minutes),
        notification_privacy_safe_content: env_bool(env, "CRC_NOTIFICATION_PRIVACY_SAFE_CONTENT")?
            .or(file.notification_privacy_safe_content)
            .unwrap_or(defaults.notification_privacy_safe_content),
        notification_include_project_name: env_bool(env, "CRC_NOTIFICATION_INCLUDE_PROJECT_NAME")?
            .or(file.notification_include_project_name)
            .unwrap_or(defaults.notification_include_project_name),
        notification_quiet_hours_bypass_urgent: env_bool(env, "CRC_NOTIFICATION_BYPASS_URGENT")?
            .or(file.notification_quiet_hours_bypass_urgent)
            .unwrap_or(defaults.notification_quiet_hours_bypass_urgent),
        notification_max_attempts: env_parsed(env, "CRC_NOTIFICATION_MAX_ATTEMPTS")?
            .or(file.notification_max_attempts)
            .unwrap_or(defaults.notification_max_attempts),
        notification_retry_base_ms: env_parsed(env, "CRC_NOTIFICATION_RETRY_BASE_MS")?
            .or(file.notification_retry_base_ms)
            .unwrap_or(defaults.notification_retry_base_ms),
        uploads_dir: None,
    };
    let mut config = config;
    config.uploads_dir = Some(data_dir.join("uploads"));
    if config.notification_quiet_hours_start_minutes > 1439
        || config.notification_quiet_hours_end_minutes > 1439
    {
        return Err("notification quiet hours minutes must be between 0 and 1439".to_string());
    }
    if config.notification_max_attempts == 0 || config.notification_max_attempts > 10 {
        return Err("notification_max_attempts must be between 1 and 10".to_string());
    }
    let submitter = CommandPromptSubmitter::resolve(
        uia_command.as_deref(),
        std::time::Duration::from_millis(config.automation_submit_timeout_ms),
    );
    let notifier = build_notification_provider(&config)?;

    Ok(EffectiveConfig {
        bind_local,
        bind_remote,
        config,
        submitter,
        notifier,
        database_path,
        data_dir,
        log_dir,
        log_level,
        config_path: None,
    })
}

/// Loads configuration from CLI (`--config <path>`), file, and environment.
pub fn load_config(args: &[String], env: EnvLookup<'_>) -> Result<EffectiveConfig, String> {
    let mut explicit_config: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--config" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "missing value for --config".to_string())?;
                explicit_config = Some(PathBuf::from(value));
                index += 2;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let (default_config_dir, _, _) = default_dirs(env);
    let candidate = explicit_config
        .clone()
        .or_else(|| env_value(env, "CRC_CONFIG_PATH").map(PathBuf::from))
        .unwrap_or_else(|| default_config_dir.join("config.toml"));
    let (file, config_path) = if candidate.is_file() {
        let text = std::fs::read_to_string(&candidate)
            .map_err(|e| format!("failed to read config {}: {e}", candidate.display()))?;
        (parse_file_config(&text)?, Some(candidate))
    } else if explicit_config.is_some() || env_value(env, "CRC_CONFIG_PATH").is_some() {
        return Err(format!("config file not found: {}", candidate.display()));
    } else {
        (FileConfig::default(), None)
    };

    let mut effective = resolve_config(file, env)?;
    effective.config_path = config_path;
    Ok(effective)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn os_directories_follow_platform_conventions() {
        let env = env_from(&[
            ("APPDATA", r"C:\Users\demo\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\demo\AppData\Local"),
        ]);
        let (config, data, logs) = default_dirs(&env);
        assert!(config.ends_with("claude-remote-control"));
        assert!(config.starts_with(r"C:\Users\demo\AppData\Roaming"));
        assert!(data.ends_with(r"claude-remote-control\data"));
        assert!(logs.ends_with(r"claude-remote-control\logs"));

        let xdg = env_from(&[("HOME", "/home/demo")]);
        let (config, data, logs) = default_dirs(&xdg);
        assert!(config.ends_with("claude-remote-control"));
        assert!(config.to_string_lossy().contains(".config"));
        assert!(data.to_string_lossy().contains(".local"));
        assert!(data.to_string_lossy().contains("claude-remote-control"));
        assert!(logs.ends_with("logs"));
        assert!(logs.to_string_lossy().contains("claude-remote-control"));
    }

    #[test]
    fn file_config_parses_and_merges_with_env_precedence() {
        let file = parse_file_config(
            r#"
bind_local = "127.0.0.1:9000"
bind_remote = "203.0.113.10:9000"
data_dir = "custom-data"
log_level = "debug"
interaction_ttl_ms = 30000
pairing_rate_limit_attempts = 4
"#,
        )
        .unwrap();
        assert_eq!(file.interaction_ttl_ms, Some(30000));

        let env = env_from(&[
            ("LOCALAPPDATA", r"C:\Users\demo\AppData\Local"),
            ("CRC_BIND_LOCAL", "127.0.0.1:9999"),
            ("CRC_INTERACTION_TTL_MS", "45000"),
        ]);
        let effective = resolve_config(file, &env).unwrap();
        assert_eq!(effective.bind_local, "127.0.0.1:9999");
        assert_eq!(effective.bind_remote.as_deref(), Some("203.0.113.10:9000"));
        assert_eq!(effective.config.interaction_ttl_ms, 45000);
        assert_eq!(effective.config.pairing_rate_limit_attempts, 4);
        assert_eq!(effective.log_level, "debug");
        assert_eq!(effective.data_dir, PathBuf::from("custom-data"));
        assert_eq!(
            effective.database_path,
            PathBuf::from("custom-data").join("claude-remote-control.sqlite3")
        );
    }

    #[test]
    fn shipped_config_templates_parse() {
        parse_file_config(include_str!("../../../config/default.toml")).unwrap();
        parse_file_config(include_str!("../../../config/example.toml")).unwrap();
    }

    #[test]
    fn database_path_override_and_validation() {
        let env = env_from(&[
            ("LOCALAPPDATA", r"C:\Users\demo\AppData\Local"),
            ("CRC_DATABASE_PATH", "state/test.sqlite3"),
        ]);
        let effective = resolve_config(FileConfig::default(), &env).unwrap();
        assert!(effective.database_path.starts_with(
            PathBuf::from(r"C:\Users\demo\AppData\Local")
                .join("claude-remote-control")
                .join("data")
        ));
        assert!(effective.database_path.ends_with("state/test.sqlite3"));

        let bad = env_from(&[("CRC_PAIRING_TTL_MS", "not-a-number")]);
        assert!(resolve_config(FileConfig::default(), &bad).is_err());
        assert!(parse_file_config("unknown_field = 1").is_err());
    }

    #[test]
    fn rejects_non_loopback_local_listener_and_unspecified_remote() {
        let exposed = env_from(&[("CRC_BIND_LOCAL", "0.0.0.0:8787")]);
        let error = resolve_config(FileConfig::default(), &exposed)
            .err()
            .unwrap();
        assert!(error.contains("loopback"));
        let lan = env_from(&[("CRC_BIND_LOCAL", "192.0.2.10:8787")]);
        assert!(resolve_config(FileConfig::default(), &lan).is_err());
        let invalid = env_from(&[("CRC_BIND_LOCAL", "localhost:8787")]);
        assert!(resolve_config(FileConfig::default(), &invalid).is_err());
        let remote_wild = env_from(&[
            ("LOCALAPPDATA", r"C:\Users\demo\AppData\Local"),
            ("CRC_BIND_REMOTE", "0.0.0.0:8787"),
        ]);
        let error = resolve_config(FileConfig::default(), &remote_wild)
            .err()
            .unwrap();
        assert!(error.contains("bind_remote"));
        let v6 = env_from(&[
            ("LOCALAPPDATA", r"C:\Users\demo\AppData\Local"),
            ("CRC_BIND_LOCAL", "[::1]:8787"),
        ]);
        assert!(resolve_config(FileConfig::default(), &v6).is_ok());
    }
}
