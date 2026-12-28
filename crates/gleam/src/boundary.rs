use crate::{
    diagnostic,
    run::{self, Program, Record, Shape, Value},
};
use pank_gleam::{
    Module,
    domain::{self, Effect, Event, Facts},
};
use std::rc::Rc;

fn variant<const N: usize>(index: usize, fields: [Value; N]) -> Value {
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

fn enter(program: &Program, modules: &[Module], name: &str, input: Value) -> Result<Value, String> {
    let key = ("pank_entry".into(), name.into());
    let function = program
        .get(&key)
        .ok_or_else(|| format!("Missing host entry: {name}"))?;
    let frame = vec![input];
    run::evaluate(program, function, frame).map_err(|error| diagnostic(error, modules))
}

pub fn render(program: &Program, modules: &[Module], data: Facts) -> Result<String, String> {
    let [provider, model] = selection(&data.provider, &data.model);
    let width = columns(&data.width);
    let facts = variant(0, [provider, model, width]);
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
