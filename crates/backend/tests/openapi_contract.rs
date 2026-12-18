//! Contract test: docs/openapi.yaml must describe every implemented API operation
//! and mark protected operations with the expected security schemes.

use serde_json::Value;
use std::collections::BTreeSet;

const OPENAPI: &str = include_str!("../../../docs/openapi.yaml");

const EXPECTED_OPERATIONS: &[(&str, &str)] = &[
    ("/api/v1/health", "get"),
    ("/api/v1/auth/status", "get"),
    ("/api/v1/pair/complete", "post"),
    ("/api/v1/pairing/challenges", "post"),
    ("/api/v1/hooks/ingest", "post"),
    ("/api/v1/sessions", "get"),
    ("/api/v1/sessions", "post"),
    ("/api/v1/projects", "get"),
    ("/api/v1/sessions/{id}/archive", "post"),
    ("/api/v1/sessions/{id}", "get"),
    ("/api/v1/sessions/{id}/conversation", "get"),
    ("/api/v1/sessions/{id}/attachments", "post"),
    ("/api/v1/sessions/{id}/attachments/{attachment_id}", "get"),
    ("/api/v1/sessions/{id}/media/{media_id}", "get"),
    ("/api/v1/sessions/{id}/prompts", "get"),
    ("/api/v1/sessions/{id}/prompts", "post"),
    ("/api/v1/prompts/{id}", "get"),
    ("/api/v1/interactions", "get"),
    ("/api/v1/interactions/{id}", "get"),
    ("/api/v1/interactions/{id}/respond", "post"),
    ("/api/v1/events", "get"),
    ("/api/v1/ws", "get"),
    ("/api/v1/devices", "get"),
    ("/api/v1/devices/{id}", "delete"),
    ("/api/v1/audit", "get"),
    ("/api/v1/notifications", "get"),
    ("/api/v1/notifications/settings", "get"),
    ("/api/v1/notifications/settings", "put"),
    ("/api/v1/notifications/test", "post"),
    ("/api/v1/sessions/{id}/notifications", "put"),
];

fn yaml_to_json(node: &yaml_rust2::Yaml) -> Value {
    use yaml_rust2::Yaml;
    match node {
        Yaml::Null => Value::Null,
        Yaml::Boolean(value) => Value::Bool(*value),
        Yaml::Integer(value) => Value::from(*value),
        Yaml::Real(text) => {
            serde_json::from_str::<Value>(text).unwrap_or_else(|_| Value::String(text.clone()))
        }
        Yaml::String(text) => Value::String(text.clone()),
        Yaml::Array(items) => Value::Array(items.iter().map(yaml_to_json).collect()),
        Yaml::Hash(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let key = match key {
                        Yaml::String(text) => text.clone(),
                        Yaml::Integer(number) => number.to_string(),
                        other => format!("{other:?}"),
                    };
                    (key, yaml_to_json(value))
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}

fn spec() -> Value {
    let documents = yaml_rust2::YamlLoader::load_from_str(OPENAPI).expect("valid OpenAPI YAML");
    yaml_to_json(documents.first().expect("one YAML document"))
}

#[test]
fn openapi_describes_exactly_the_implemented_operations() {
    let doc = spec();
    let version = doc["openapi"].as_str().expect("openapi version");
    assert!(
        version.starts_with("3."),
        "unexpected OpenAPI version {version}"
    );
    assert!(doc["info"]["title"].as_str().is_some());
    assert!(doc["info"]["version"].as_str().is_some());
    assert!(!doc["servers"].as_array().unwrap().is_empty());

    let paths = doc["paths"].as_object().expect("paths object");
    let mut documented: BTreeSet<(String, String)> = BTreeSet::new();
    for (path, item) in paths {
        let methods = item.as_object().expect("path item object");
        for method in ["get", "post", "put", "patch", "delete"] {
            if methods.contains_key(method) {
                documented.insert((path.clone(), method.to_string()));
            }
        }
    }
    let expected: BTreeSet<(String, String)> = EXPECTED_OPERATIONS
        .iter()
        .map(|(path, method)| (path.to_string(), method.to_string()))
        .collect();
    assert_eq!(
        documented, expected,
        "OpenAPI paths/methods drifted from implemented operations"
    );
}

#[test]
fn operations_have_responses_and_expected_security() {
    let doc = spec();
    let public_operations = [
        ("/api/v1/health", "get"),
        ("/api/v1/pair/complete", "post"),
        ("/api/v1/pairing/challenges", "post"),
        ("/api/v1/hooks/ingest", "post"),
    ];
    for (path, method) in EXPECTED_OPERATIONS {
        let operation = &doc["paths"][path][method];
        assert!(operation.is_object(), "missing operation {method} {path}");
        assert!(
            operation["responses"].as_object().is_some(),
            "missing responses for {method} {path}"
        );
        assert!(
            operation.get("summary").and_then(Value::as_str).is_some(),
            "missing summary for {method} {path}"
        );

        let is_public = public_operations.contains(&(*path, *method));
        let security = operation.get("security");
        if is_public {
            assert_eq!(
                security,
                Some(&Value::Array(Vec::new())),
                "public operation {method} {path} must set security: []"
            );
        } else {
            let schemes: BTreeSet<&str> = security
                .and_then(Value::as_array)
                .unwrap_or_else(|| panic!("security array required for {method} {path}"))
                .iter()
                .flat_map(|entry| entry.as_object().expect("security entry").keys())
                .map(String::as_str)
                .collect();
            assert!(
                schemes.contains("bearerAuth") && schemes.contains("cookieAuth"),
                "protected operation {method} {path} must accept bearerAuth and cookieAuth"
            );
        }

        if *path == "/api/v1/ws" {
            assert!(operation["responses"].get("101").is_some());
        } else {
            let has_success = ["200", "201", "202", "204"]
                .iter()
                .any(|code| operation["responses"].get(*code).is_some());
            assert!(has_success, "no success response for {method} {path}");
        }
    }
}

#[test]
fn path_parameters_are_declared_and_schemas_present() {
    let doc = spec();
    for (path, item) in doc["paths"].as_object().unwrap() {
        let mut extracted = Vec::new();
        let mut rest = path.as_str();
        while let Some(start) = rest.find('{') {
            rest = &rest[start + 1..];
            let end = rest.find('}').expect("closing brace");
            extracted.push(rest[..end].to_string());
            rest = &rest[end + 1..];
        }
        if extracted.is_empty() {
            continue;
        }
        for (method, operation) in item.as_object().unwrap() {
            let mut declared: BTreeSet<String> = BTreeSet::new();
            if let Some(params) = operation.get("parameters").and_then(Value::as_array) {
                for param in params {
                    if let Some(name) = param.get("name").and_then(Value::as_str) {
                        declared.insert(name.to_string());
                    } else if let Some(reference) = param.get("$ref").and_then(Value::as_str) {
                        // Resolve "#/components/parameters/<Name>" -> name property.
                        if let Some(pointer) = reference.strip_prefix("#/") {
                            let mut value = &doc;
                            for segment in pointer.split('/') {
                                value = &value[segment];
                            }
                            if let Some(name) = value.get("name").and_then(Value::as_str) {
                                declared.insert(name.to_string());
                            }
                        }
                    }
                }
            }
            for placeholder in &extracted {
                assert!(
                    declared.contains(placeholder),
                    "{method} {path} does not declare path parameter {placeholder}"
                );
            }
        }
    }

    let schemes = doc["components"]["securitySchemes"].as_object().unwrap();
    assert!(schemes.contains_key("bearerAuth"));
    assert!(schemes.contains_key("cookieAuth"));

    let schemas = doc["components"]["schemas"].as_object().unwrap();
    for required in [
        "Error",
        "Health",
        "Session",
        "SessionState",
        "ConversationBlock",
        "ConversationItem",
        "ConversationPage",
        "AttachmentInfo",
        "MediaRef",
        "Event",
        "Interaction",
        "PromptRecord",
        "AuditEntry",
        "PermissionHookDecision",
        "NotificationRecord",
        "NotificationSettings",
        "NotificationSettingsResponse",
        "SessionNotificationPrefs",
    ] {
        assert!(schemas.contains_key(required), "missing schema {required}");
    }
}
