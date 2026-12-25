use super::{json, render};
use crate::{config, events};
use serde_json::Value;
use std::{io, sync};
use steel::{
    rvals::SteelVal,
    steel_vm::{engine::Engine, register_fn::RegisterFn as _},
};
use tokio::sync::watch;

static FACTS: sync::LazyLock<watch::Sender<SteelVal>> = sync::LazyLock::new(|| {
    let empty = SteelVal::BoolV(false);
    watch::Sender::new(empty)
});

#[derive(Clone)]
pub struct Handler {
    pub event: String,
    pub function: SteelVal,
}

#[derive(Clone)]
pub struct Tool {
    pub definition: Value,
    pub function: SteelVal,
    pub name: String,
}

#[derive(Clone, Default)]
pub struct Registrations {
    pub handlers: Vec<Handler>,
    pub tools: Vec<Tool>,
}

pub fn publish(facts: &Value) {
    let data = render::data(facts);
    FACTS.send_replace(data);
}

pub fn facts() -> SteelVal {
    FACTS.borrow().clone()
}

fn handler(event: String, function: SteelVal) -> Result<Handler, String> {
    if !events::known(&event) {
        return Err(format!("Unknown event: {event}"));
    }
    Ok(Handler { event, function })
}

fn tool(name: String, raw: &str, function: SteelVal) -> Result<Tool, String> {
    if name.is_empty() {
        let reason = "Expected a tool name".to_owned();
        return Err(reason);
    }
    let definition = serde_json::from_str(raw)
        .map_err(|error| format!("Invalid parameters for tool {name}: {error}"))?;
    Ok(Tool {
        definition,
        function,
        name,
    })
}

pub fn prepare(engine: &mut Engine) -> io::Result<watch::Receiver<Registrations>> {
    json::register(engine);
    render::register(engine);
    engine.register_fn("ui-measurements", || FACTS.borrow().clone());
    let empty = Registrations::default();
    let (handlers, registrations) = watch::channel(empty);
    let tools = handlers.clone();
    engine.register_fn("on", move |event: String, function: SteelVal| {
        let subscription = handler(event, function)?;
        handlers.send_modify(|current| current.handlers.push(subscription));
        Ok::<bool, String>(true)
    });
    engine.register_fn(
        "register-tool-definition",
        move |name: String, raw: String, function: SteelVal| {
            let definition = tool(name, &raw, function)?;
            tools.send_modify(|current| {
                current.tools.retain(|known| known.name != definition.name);
                current.tools.push(definition);
            });
            Ok::<bool, String>(true)
        },
    );
    for text in [
        include_str!("ui.scm"),
        include_str!("../../extensions/measurements.scm"),
        include_str!("api.scm"),
    ] {
        let script = config::embedded(text);
        config::evaluate(engine, script)?;
    }
    Ok(registrations)
}
