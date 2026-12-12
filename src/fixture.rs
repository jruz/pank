use serde_json::{Value, json};
use std::{io, path::Path, sync::atomic};
use tokio::io::AsyncWriteExt as _;

static CLAIMED: atomic::AtomicBool = atomic::AtomicBool::new(false);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

fn scalar(value: &Value) -> Value {
    match value {
        Value::Number(_) | Value::Null => value.clone(),
        Value::String(_) => json!("unknown"),
        Value::Array(_) => json!([]),
        Value::Object(_) => json!({}),
        Value::Bool(_) => json!(false),
    }
}

fn project(value: &Value, fields: &[&str]) -> Value {
    if !value.is_object() {
        return scalar(value);
    }
    let mut result = serde_json::Map::new();
    for &field in fields {
        if let Some(item) = value.get(field) {
            let key = field.to_owned();
            let clean = scalar(item);
            result.insert(key, clean);
        }
    }
    Value::Object(result)
}

fn usage(value: &Value) -> Value {
    let mut result = project(value, &["input_tokens", "output_tokens", "total_tokens"]);
    if let Value::Object(fields) = &mut result
        && let Some(details) = value.get("input_tokens_details")
    {
        let key = "input_tokens_details".to_owned();
        let clean = project(details, &["cached_tokens", "cache_write_tokens"]);
        fields.insert(key, clean);
    }
    result
}

pub fn limits(value: &Value) -> Value {
    let mut result = serde_json::Map::new();
    for name in ["primary", "secondary"] {
        if let Some(window) = value.get(name) {
            let key = name.to_owned();
            let clean = project(window, &["window_minutes", "used_percent", "reset_at"]);
            result.insert(key, clean);
        }
    }
    Value::Object(result)
}

pub fn quota(headers: &reqwest::header::HeaderMap) -> Value {
    let mut result = serde_json::Map::new();
    for name in ["primary", "secondary"] {
        for field in ["window-minutes", "used-percent", "reset-at"] {
            let key = format!("x-codex-{name}-{field}");
            if let Some(raw) = headers.get(&key) {
                let cleaned = match raw.to_str() {
                    Ok(text)
                        if text.len() <= 24
                            && text
                                .bytes()
                                .all(|byte| byte.is_ascii_digit() || byte == b'.') =>
                    {
                        text
                    }
                    _ => "unknown",
                };
                let clean = json!(cleaned);
                result.insert(key, clean);
            }
        }
    }
    Value::Object(result)
}

pub async fn save(
    path: &Path,
    headers: Value,
    windows: Option<Value>,
    counts: Option<&Value>,
) -> Result<(), Error> {
    let usage = counts.map(usage);
    let fixture = json!({"headers":headers,"usage":usage,"rate_limits":windows});
    let bytes = serde_json::to_vec_pretty(&fixture)?;
    if !CLAIMED.swap(true, atomic::Ordering::Relaxed) {
        let mut file = tokio::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .await?;
        file.write_all(&bytes).await?;
        file.write_all(b"\n").await?;
        file.flush().await?;
    }
    Ok(())
}
