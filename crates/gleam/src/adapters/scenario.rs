use super::{
    cache,
    catalog::{Catalog, Preview, Surface},
    chat, commands, context, input, interface, layout, panel, status, theme, tools,
};
use crate::{
    boundary,
    primitives::Module,
    run::{self, Value},
};
fn populated<T>(value: Option<T>) -> Result<T, String> {
    value.ok_or_else(|| "Missing scenario output".into())
}

fn with_text(data: Value) -> Result<(Vec<String>, Value), String> {
    let Value::Tuple(pair) = data else {
        let reason = "Expected a snapshot with text".into();
        return Err(reason);
    };
    let [Value::List(lines), snapshot] = pair.as_ref() else {
        let reason = "Expected text and snapshot".into();
        return Err(reason);
    };
    let text = run::items(lines)
        .map(|line| match line {
            Value::Text(body) => {
                let text = body.to_string();
                Ok(text)
            }
            _ => {
                let reason = "Expected text".to_owned();
                Err(reason)
            }
        })
        .collect::<Result<_, _>>()?;
    Ok((text, snapshot.clone()))
}

fn project(
    program: &run::Program,
    modules: &[Module],
    surface: &Surface,
    data: Value,
) -> Result<Preview, String> {
    match surface {
        Surface::Activity => chat::activity(program, modules, data).map(Preview::Activity),
        Surface::Cache => cache::snapshot(program, modules, data).map(Preview::Cache),
        Surface::Context => context::sample(program, modules, data).map(Preview::Context),
        Surface::Conversation => {
            let (text, input) = with_text(data)?;
            let output = chat::conversation(program, modules, input)?;
            if text.len() != output.items.len() {
                let reason = "Missing conversation text".into();
                return Err(reason);
            }
            let preview = Preview::Conversation(text, output);
            Ok(preview)
        }
        Surface::Help => commands::render_help(program, modules)
            .and_then(populated)
            .map(Preview::Help),
        Surface::Input(facts) => {
            let (draft, input) = with_text(data)?;
            let view = input::snapshot(program, modules, input, facts)?;
            let view = Box::new(view);
            let preview = Preview::Input(draft, view);
            Ok(preview)
        }
        Surface::Interface => interface::snapshot(program, modules, data)
            .and_then(populated)
            .map(Box::new)
            .map(Preview::Interface),
        Surface::Layout => {
            let size = layout::dimensions(&data)?;
            let layout = layout::snapshot(program, modules, data).and_then(populated)?;
            let preview = Preview::Layout(size, layout);
            Ok(preview)
        }
        Surface::Log => {
            let (lines, event) = with_text(data)?;
            let heading = tools::handle(program, modules, event)?;
            let heading = serde_json::from_value(heading).map_err(|error| error.to_string())?;
            Ok(Preview::Log {
                heading,
                text: lines.join("\n"),
            })
        }
        Surface::Messages => chat::messages(program, modules, data).map(Preview::Messages),
        Surface::Panel => panel::snapshot(program, modules, data).map(Preview::Panel),
        Surface::Status => status::snapshot(program, modules, data).map(Preview::Status),
        Surface::Theme => theme::render(program, modules)
            .and_then(populated)
            .map(Preview::Theme),
        Surface::Tools => chat::tools(program, modules, data).map(Preview::Tools),
    }
}

fn collect(
    catalog: &mut Catalog,
    values: Value,
    render: impl Fn(Value) -> Result<Preview, String>,
) -> Result<(), String> {
    let Value::List(items) = values else {
        let reason = "Expected scenarios".into();
        return Err(reason);
    };
    let before = catalog.len();
    for item in run::items(&items) {
        let Value::Record(record) = item else {
            let reason = "Expected a scenario".into();
            return Err(reason);
        };
        let [Value::Text(name), data] = record.fields.as_ref() else {
            let reason = "Expected a named scenario".into();
            return Err(reason);
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            let reason = format!("Invalid scenario name: {name:?}");
            return Err(reason);
        }
        let data = data.clone();
        let output = render(data).map_err(|reason| format!("Scenario {name}: {reason}"))?;
        let key = name.to_string();
        if catalog.insert(key, output).is_some() {
            let reason = format!("Duplicate scenario: {name}");
            return Err(reason);
        }
    }
    if catalog.len() == before {
        let reason = "Provide at least one UI scenario".into();
        return Err(reason);
    }
    Ok(())
}

pub fn render(
    program: &run::Program,
    modules: &[Module],
    surface: &Surface,
) -> Result<Catalog, String> {
    let mut catalog = Catalog::new();
    let values = boundary::enter(program, modules, "scenarios", Value::Nil)?;
    collect(&mut catalog, values, |input| {
        project(program, modules, surface, input)
    })?;
    let notice = match surface {
        Surface::Context => context::notice,
        Surface::Interface => interface::notice,
        _ => return Ok(catalog),
    };
    let notices = boundary::enter(program, modules, "notices", Value::Nil)?;
    collect(&mut catalog, notices, |input| {
        notice(program, modules, input).map(Preview::Notice)
    })?;
    Ok(catalog)
}
