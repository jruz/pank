use crate::{
    Module,
    domain::{self, Effect, Event, Facts},
};
use crate::{
    run::{self, Program, Record, Shape, Value},
    worker::diagnostic,
};
use std::rc::Rc;

pub fn variant<const N: usize>(index: usize, fields: [Value; N]) -> Value {
    let shape = Rc::new(Shape { index, arity: N });
    let fields = Box::new(fields);
    let record = Rc::new(Record { fields, shape });
    Value::Record(record)
}

fn identity(name: &str) -> Value {
    let name = name.into();
    let text = Value::Text(name);
    variant(0, [text])
}

fn columns(width: &domain::Columns) -> Value {
    let count: i64 = domain::width(width).into();
    variant(0, [Value::Integer(count)])
}

fn selection(provider: &domain::ProviderId, model: &domain::ModelId) -> [Value; 2] {
    let provider = domain::provider_name(provider);
    let model = domain::model_name(model);
    [identity(provider), identity(model)]
}

pub fn enter(
    program: &Program,
    modules: &[Module],
    name: &str,
    input: Value,
) -> Result<Value, String> {
    let key = ("pank_entry".into(), name.into());
    let function = program
        .get(&key)
        .ok_or_else(|| format!("Missing host entry: {name}"))?;
    let frame = vec![input];
    run::evaluate(program, function, frame).map_err(|error| diagnostic(error, modules))
}

pub fn render(program: &Program, modules: &[Module], data: Facts) -> Result<String, String> {
    let facts = facts(&data);
    let Value::Text(view) = enter(program, modules, "render", facts)? else {
        let error = "Expected a String view".into();
        return Err(error);
    };
    let text = view.to_string();
    Ok(text)
}

fn identifier(record: &Record) -> Result<String, String> {
    match record.fields.as_ref() {
        [Value::Text(name)] if record.shape.index == 0 => {
            let name = name.to_string();
            Ok(name)
        }
        _ => {
            let error = "Invalid identifier".into();
            Err(error)
        }
    }
}

fn effect(value: Value) -> Result<Effect, String> {
    let Value::Record(record) = value else {
        let error = "Expected an effect".into();
        return Err(error);
    };
    match (record.shape.index, record.fields.as_ref()) {
        (0, [Value::Record(provider), Value::Record(model)]) => {
            let provider = identifier(provider)?;
            let model = identifier(model)?;
            let provider = domain::provider(provider).map_err(|error| error.to_string())?;
            let model = domain::model(model).map_err(|error| error.to_string())?;
            let effect = Effect::Select(provider, model);
            Ok(effect)
        }
        (1, [Value::Text(text)]) => {
            let command = text.to_string();
            domain::command(command)
                .map(Effect::Shell)
                .map_err(|error| error.to_string())
        }
        _ => {
            let error = "Invalid effect payload".into();
            Err(error)
        }
    }
}

pub fn update(program: &Program, modules: &[Module], event: Event) -> Result<Effect, String> {
    let input = match event {
        Event::Selected(provider, model) => {
            let fields = selection(&provider, &model);
            variant(0, fields)
        }
        Event::Resized(width) => variant(1, [columns(&width)]),
    };
    let value = enter(program, modules, "update", input)?;
    effect(value)
}

pub fn text(value: &str) -> Value {
    let value = value.into();
    Value::Text(value)
}

pub fn optional<T>(value: Option<T>, convert: impl FnOnce(T) -> Value) -> Value {
    match value {
        None => variant(0, []),
        Some(value) => variant(1, [convert(value)]),
    }
}

pub fn count(value: impl Into<i64>) -> Value {
    let number = value.into();
    Value::Integer(number)
}

fn cell(value: &Value) -> Result<domain::Cell, String> {
    let Value::Record(record) = value else {
        let reason = "Expected a cell".into();
        return Err(reason);
    };
    let (width, body, overflow) = match record.fields.as_ref() {
        [
            Value::Integer(width),
            Value::Text(body),
            Value::Text(overflow),
        ] => {
            let width = u16::try_from(*width).map_err(|error| error.to_string())?;
            (Some(width), body, overflow)
        }
        [Value::Text(body), Value::Text(overflow)] => (None, body, overflow),
        _ => {
            let reason = "Invalid cell".into();
            return Err(reason);
        }
    };
    Ok(domain::Cell {
        width,
        text: body.to_string(),
        overflow: overflow.to_string(),
    })
}

fn row(value: &Value) -> Result<Vec<domain::Cell>, String> {
    let Value::List(cells) = value else {
        let reason = "Expected a row".into();
        return Err(reason);
    };
    run::items(cells).map(cell).collect()
}
pub fn rows(value: Value) -> Result<domain::Rows, String> {
    let Value::List(rows) = value else {
        let reason = "Expected rows".into();
        return Err(reason);
    };
    run::items(&rows).map(row).collect()
}

const FACTS: [crate::schema::Field<Facts>; 3] = [
    ("provider: ProviderId", |data| {
        let name = domain::provider_name(&data.provider);
        identity(name)
    }),
    ("model: ModelId", |data| {
        let name = domain::model_name(&data.model);
        identity(name)
    }),
    ("width: Columns", |data| columns(&data.width)),
];

pub fn facts(data: &Facts) -> Value {
    crate::schema::encode(data, FACTS)
}

pub fn validate_facts(module: &gleam_core::ast::TypedModule) -> Result<(), String> {
    use crate::schema::{record, variants};
    variants(module, "ProviderId", &[("ProviderId", &["String"])])?;
    variants(module, "ModelId", &[("ModelId", &["String"])])?;
    variants(module, "Columns", &[("Columns", &["Int"])])?;
    record(module, "Facts", FACTS)
}
