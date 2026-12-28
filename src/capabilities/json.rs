use serde_json::Value;
use steel::steel_vm::{engine::Engine, register_fn::RegisterFn as _};

pub fn last_chars(text: &str, limit: usize) -> String {
    let skip = text.chars().count().saturating_sub(limit);
    text.chars().skip(skip).collect()
}

pub fn register(engine: &mut Engine) {
    engine.register_fn("string-last-chars", |text: String, limit: usize| {
        last_chars(&text, limit)
    });
    engine.register_fn("json-fields?", |raw: String, fields: String| {
        let mut names = fields
            .split_whitespace()
            .collect::<std::collections::BTreeSet<_>>();
        let Ok(Value::Object(object)) = serde_json::from_str(&raw) else {
            return false;
        };
        if names.is_empty() {
            return object.is_empty();
        }
        let mut rest = raw.trim();
        while !names.is_empty() {
            let Some(entry) = rest.strip_prefix(['{', ',']) else {
                return false;
            };
            let mut keys = serde_json::Deserializer::from_str(entry).into_iter::<String>();
            let Some(Ok(key)) = keys.next() else {
                return false;
            };
            let name = key.as_str();
            if !names.remove(name) {
                return false;
            }
            let offset = keys.byte_offset();
            let Some(after_key) = entry.get(offset..) else {
                return false;
            };
            let Some(value) = after_key.trim_start().strip_prefix(':') else {
                return false;
            };
            let mut values =
                serde_json::Deserializer::from_str(value).into_iter::<serde::de::IgnoredAny>();
            let Some(Ok(_)) = values.next() else {
                return false;
            };
            let value_end = values.byte_offset();
            let Some(after_value) = value.get(value_end..) else {
                return false;
            };
            rest = after_value.trim_start();
        }
        rest == "}"
    });
    engine.register_fn("json-string", |text: String| {
        Value::String(text).to_string()
    });
    engine.register_fn("json-items", |raw: String| {
        serde_json::from_str::<Vec<Value>>(&raw)
            .map(|items| items.iter().map(Value::to_string).collect::<Vec<_>>())
            .map_err(|error| error.to_string())
    });
    engine.register_fn("json-text", |raw: String| {
        serde_json::from_str::<String>(&raw).map_err(|error| error.to_string())
    });
    engine.register_fn(
        "json-at",
        |json: String, path: String| match serde_json::from_str::<Value>(&json) {
            Ok(parsed) => parsed
                .pointer(&path)
                .map_or(Value::Null, Value::clone)
                .to_string(),
            Err(error) => {
                tracing::error!(%error);
                error.to_string()
            }
        },
    );
}
