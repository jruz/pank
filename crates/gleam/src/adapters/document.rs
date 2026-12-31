use crate::{
    boundary::{count, text, variant},
    run::{self, Value},
    schema,
};
use serde_json::Value as Json;

pub(super) fn validate(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    schema::variants(
        module,
        "Json",
        &[
            ("Null", &[]),
            ("Str", &["String"]),
            ("Num", &["Int"]),
            ("Real", &["Float"]),
            ("Flag", &["Bool"]),
            ("Arr", &["List(Json)"]),
            ("Obj", &["List(Field)"]),
            ("Encoded", &["Json"]),
            ("Parsed", &["String"]),
        ],
    )?;
    schema::variants(module, "Field", &[("Field", &["String", "Json"])])
}

pub(super) fn encode(data: &Json) -> Result<Value, String> {
    let result = match data {
        Json::Null => variant(0, []),
        Json::String(s) => variant(1, [text(s)]),
        Json::Number(n) => {
            if let Some(i) = n.as_i64() {
                let number = variant(2, [count(i)]);
                return Ok(number);
            }
            if n.is_f64()
                && let Some(f) = n.as_f64()
            {
                let number = variant(3, [Value::Float(f)]);
                return Ok(number);
            }
            {
                let reason = "JSON integer exceeds Gleam range".into();
                return Err(reason);
            }
        }
        Json::Bool(b) => variant(4, [Value::Boolean(*b)]),
        Json::Array(xs) => {
            let items = xs.iter().map(encode).collect::<Result<Vec<_>, _>>()?;
            let values = items.into_iter();
            variant(5, [run::list(values, None)])
        }
        Json::Object(map) => {
            let fields = map
                .iter()
                .map(|(name, data)| {
                    let item = encode(data)?;
                    let field = variant(0, [text(name), item]);
                    Ok(field)
                })
                .collect::<Result<Vec<_>, String>>()?;
            let values = fields.into_iter();
            variant(6, [run::list(values, None)])
        }
    };
    Ok(result)
}

pub(super) fn record(value: &Value) -> Result<(usize, &[Value]), String> {
    let Value::Record(r) = value else {
        return {
            let reason = "Expected a record".into();
            Err(reason)
        };
    };
    let parts = (r.shape.index, r.fields.as_ref());
    Ok(parts)
}

pub(super) fn decode(value: &Value) -> Result<Json, String> {
    match record(value)? {
        (0, []) => {
            let result = Json::Null;
            Ok(result)
        }
        (1, [Value::Text(s)]) => {
            let value = s.to_string();
            let result = Json::String(value);
            Ok(result)
        }
        (2, [Value::Integer(i)]) => {
            let result = Json::from(*i);
            Ok(result)
        }
        (3, [Value::Float(f)]) if f.is_finite() => {
            let result = Json::from(*f);
            Ok(result)
        }
        (4, [Value::Boolean(b)]) => {
            let result = Json::Bool(*b);
            Ok(result)
        }
        (5, [Value::List(xs)]) => run::items(xs)
            .map(decode)
            .collect::<Result<Vec<_>, _>>()
            .map(Json::Array),
        (6, [Value::List(xs)]) => {
            let mut fields = serde_json::Map::new();
            for field in run::items(xs) {
                let (0, [Value::Text(name), data]) = record(field)? else {
                    return {
                        let reason = "Invalid object field".into();
                        Err(reason)
                    };
                };
                let key = name.to_string();
                let item = decode(data)?;
                if fields.insert(key, item).is_some() {
                    return Err(format!("Duplicate field: {name}"));
                }
            }
            let object = Json::Object(fields);
            Ok(object)
        }
        (7, [item]) => {
            let encoded = decode(item)?.to_string();
            let result = Json::String(encoded);
            Ok(result)
        }
        (8, [Value::Text(s)]) => serde_json::from_str(s).map_err(|error| error.to_string()),
        _ => {
            let reason = "Invalid JSON document".into();
            Err(reason)
        }
    }
}
