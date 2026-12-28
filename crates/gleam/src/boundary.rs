use crate::{
    Module,
    domain::{self, Effect, Event, Facts},
};
use crate::{
    run::{self, Program, Record, Shape, Value},
    worker::diagnostic,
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

fn text(value: impl Into<Rc<str>>) -> Value {
    let value = value.into();
    Value::Text(value)
}

fn optional<T>(value: Option<T>, convert: impl FnOnce(T) -> Value) -> Value {
    match value {
        None => variant(0, []),
        Some(value) => variant(1, [convert(value)]),
    }
}

fn count(value: impl Into<i64>) -> Value {
    let number = value.into();
    Value::Integer(number)
}

fn usage(data: domain::Usage) -> Value {
    variant(
        0,
        [
            optional(data.input, count),
            optional(data.cached, count),
            Value::Boolean(data.missed),
        ],
    )
}

fn window(data: domain::Window) -> Value {
    let used = (data.used * 1_000_000.0).round() as i64;
    variant(0, [count(used), optional(data.minutes, count)])
}

fn plan(data: domain::Plan) -> Value {
    variant(
        0,
        [
            text(data.state),
            optional(data.completed, count),
            optional(data.total, count),
        ],
    )
}

fn hook(value: Option<domain::Hook>) -> Value {
    match value {
        None => variant(0, []),
        Some(domain::Hook::Pending(name)) => variant(1, [text(name)]),
        Some(domain::Hook::Success(name)) => variant(2, [text(name)]),
        Some(domain::Hook::Failure(name)) => variant(3, [text(name)]),
    }
}

fn status_data(data: domain::Status) -> Result<Value, String> {
    use unicode_segmentation::UnicodeSegmentation as _;
    let [provider, model] = selection(&data.facts.provider, &data.facts.model);
    let width = columns(&data.facts.width);
    let facts = variant(0, [provider, model, width]);
    let parts = domain::model_name(&data.facts.model).split('-');
    let letters = data.effort.graphemes(true).map(text);
    let letters = run::list(letters, None);
    let folders = data.path.rsplit('/').filter(|part| !part.is_empty());
    let folders = folders.map(text);
    let folders = run::list(folders, None);
    let modes = data.modes.into_iter().map(text);
    let modes = run::list(modes, None);
    let watches = data.watches.into_iter().map(Value::Boolean);
    let watches = run::list(watches, None);
    let parts = parts.map(text);
    let status = variant(
        0,
        [
            facts,
            text(data.label),
            text(data.effort),
            letters,
            modes,
            optional(data.context, count),
            optional(data.usage, usage),
            optional(data.short, window),
            optional(data.long, window),
            text(data.state),
            text(data.phase),
            text(data.path),
            folders,
            Value::Boolean(data.has_input),
            jobs(data.processes)?,
            jobs(data.worker_jobs)?,
            jobs(data.agents)?,
            hook(data.hook),
            optional(data.account, text),
            optional(data.unread, count),
            watches,
            optional(data.plan, plan),
            run::list(parts, None),
        ],
    );
    Ok(status)
}

fn jobs(value: usize) -> Result<Value, String> {
    i64::try_from(value)
        .map(count)
        .map_err(|error| error.to_string())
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
pub fn status(
    program: &Program,
    modules: &[Module],
    data: domain::Status,
) -> Result<domain::Rows, String> {
    let input = status_data(data)?;
    let Value::List(rows) = enter(program, modules, "render", input)? else {
        let reason = "Expected rows".into();
        return Err(reason);
    };
    run::items(&rows).map(row).collect()
}
