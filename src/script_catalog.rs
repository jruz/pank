use serde_json::Value;

#[derive(Clone, serde::Serialize)]
pub struct Tool {
    pub arguments: String,
    pub description: Option<String>,
    pub name: String,
}

pub fn read() -> Tool {
    let description = "Read text or a PNG/JPEG image block.".to_owned();
    Tool {
        name: "read".to_owned(),
        description: Some(description),
        arguments: "path: string, start?: integer, end?: integer, ranges?: {start: integer, end: integer}[], tail?: integer, pattern?: string, context?: integer, after?: string".to_owned(),
    }
}

pub fn describe(name: &str, definition: &Value) -> Tool {
    let description = definition.get("description").and_then(Value::as_str);
    let parameters = definition.get("parameters");
    Tool {
        name: name.to_owned(),
        description: description.map(str::to_owned),
        arguments: arguments(parameters),
    }
}

fn arguments(parameters: Option<&Value>) -> String {
    let Some(schema) = parameters else {
        return String::new();
    };
    let properties = schema.get("properties").and_then(Value::as_object);
    let required = schema.get("required").and_then(Value::as_array);
    properties
        .into_iter()
        .flatten()
        .map(|(key, field)| {
            let mandatory = required.is_some_and(|keys| keys.iter().any(|entry| entry == key));
            let optional = if mandatory { "" } else { "?" };
            match field.get("type").and_then(Value::as_str) {
                Some(kind) => format!("{key}{optional}: {kind}"),
                None => format!("{key}{optional}"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn install(ctx: &rquickjs::Ctx<'_>, enabled: &[Tool]) -> rquickjs::Result<()> {
    let init: rquickjs::Function<'_> = ctx.eval(include_str!("script_catalog.js"))?;
    let encoded = serde_json::to_string(enabled).map_err(|error| {
        let reason = error.to_string();
        rquickjs::Exception::throw_message(ctx, &reason)
    })?;
    let catalog = ctx.json_parse(encoded)?;
    init.call((catalog,))
}
