use super::{json, render};
use crate::{
    catalogs, config,
    connection::{Connection, Declaration},
    events, peers, provider_endpoints,
    transport::Authentication,
};
use pank_gleam::contracts::config::{McpAuth, McpConnection, McpServer};
use serde_json::Value;
use std::{
    io,
    sync::{
        self,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use steel::{
    rvals::SteelVal,
    steel_vm::{engine::Engine, register_fn::RegisterFn as _},
};
use tokio::sync::watch;

static CAN_CONTINUE: AtomicBool = AtomicBool::new(false);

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
pub enum Behavior {
    Local(SteelVal),
    Remote {
        authentication: Authentication,
        prepare: SteelVal,
        receive: SteelVal,
    },
}

#[derive(Clone)]
pub struct Tool {
    pub behavior: Behavior,
    pub definition: Value,
    pub name: String,
}

#[derive(Clone)]
pub struct Server {
    pub declaration: Declaration,
    pub describe: SteelVal,
    pub prefix: String,
    pub receive: SteelVal,
}

#[derive(Clone, Default)]
pub struct Registrations {
    pub handlers: Vec<Handler>,
    pub servers: Vec<Server>,
    pub tools: Vec<Tool>,
}

pub fn publish(facts: &Value) {
    let has_input = matches!(
        facts
            .get("session")
            .and_then(|session| session.get("has-user-input"))
            .and_then(Value::as_bool),
        Some(true)
    );
    let no_pauses = facts
        .get("pauses")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    CAN_CONTINUE.store(has_input && no_pauses, Ordering::Relaxed);
    let data = render::data(facts);
    FACTS.send_replace(data);
}

#[must_use]
pub fn can_continue() -> bool {
    CAN_CONTINUE.load(Ordering::Relaxed)
}

fn steel_text(value: &str) -> SteelVal {
    let text = value.to_owned().into();
    SteelVal::StringV(text)
}

fn steel_pair(key: &str, value: SteelVal) -> SteelVal {
    let name = key.into();
    let symbol = SteelVal::SymbolV(name);
    let items = vec![symbol, value].into();
    SteelVal::ListV(items)
}

fn steel_strings(items: &[String]) -> SteelVal {
    let values = items.iter().map(|item| steel_text(item)).collect();
    SteelVal::ListV(values)
}

fn steel_header(key: &str, value: &str) -> SteelVal {
    let left = steel_text(key);
    let right = steel_text(value);
    let pair = vec![left, right].into();
    SteelVal::ListV(pair)
}

fn steel_auth(authentication: &McpAuth) -> SteelVal {
    let items = match authentication {
        McpAuth::None => vec![steel_text("none")],
        McpAuth::Bearer(env) => vec![steel_text("bearer"), steel_text(env)],
        McpAuth::Header { name, env } => {
            vec![steel_text("header"), steel_text(name), steel_text(env)]
        }
    };
    let list = items.into();
    SteelVal::ListV(list)
}

#[must_use]
pub fn mcp_servers_value(servers: &[McpServer]) -> SteelVal {
    let encoded = servers
        .iter()
        .map(|server| {
            let server_name = steel_text(&server.name);
            let mut fields = vec![steel_pair("name", server_name)];
            match &server.connection {
                McpConnection::Process { command, keys } => {
                    let cmd = steel_strings(command);
                    let env_keys = steel_strings(keys);
                    let cmd_pair = steel_pair("command", cmd);
                    let keys_pair = steel_pair("keys", env_keys);
                    fields.push(cmd_pair);
                    fields.push(keys_pair);
                }
                McpConnection::Remote {
                    url,
                    authentication,
                    headers,
                } => {
                    let endpoint = steel_text(url);
                    let auth = steel_auth(authentication);
                    let pairs = headers
                        .iter()
                        .map(|(key, value)| steel_header(key, value))
                        .collect();
                    let header_list = SteelVal::ListV(pairs);
                    let url_pair = steel_pair("url", endpoint);
                    let auth_pair = steel_pair("authentication", auth);
                    let headers_pair = steel_pair("headers", header_list);
                    fields.push(url_pair);
                    fields.push(auth_pair);
                    fields.push(headers_pair);
                }
            }
            let list = fields.into();
            SteelVal::ListV(list)
        })
        .collect();
    SteelVal::ListV(encoded)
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

fn tool(name: String, raw: &str, behavior: Behavior) -> Result<Tool, String> {
    if name.is_empty() {
        let reason = "Expected a tool name".to_owned();
        return Err(reason);
    }
    let definition = serde_json::from_str(raw)
        .map_err(|error| format!("Invalid parameters for tool {name}: {error}"))?;
    Ok(Tool {
        behavior,
        definition,
        name,
    })
}

fn authentication(name: &str, raw: &str) -> Result<Authentication, String> {
    serde_json::from_str(raw)
        .map_err(|error| format!("Invalid authentication for tool {name}: {error}"))
}

fn add_tool(registrations: &watch::Sender<Registrations>, definition: Tool) {
    registrations.send_modify(|current| {
        current.tools.retain(|known| known.name != definition.name);
        current.tools.push(definition);
    });
}

fn register_tools(engine: &mut Engine, registrations: &watch::Sender<Registrations>) {
    let local = registrations.clone();
    engine.register_fn(
        "register-tool-definition",
        move |name: String, raw: String, function: SteelVal| {
            let behavior = Behavior::Local(function);
            let definition = tool(name, &raw, behavior)?;
            add_tool(&local, definition);
            Ok::<bool, String>(true)
        },
    );
    let remote = registrations.clone();
    engine.register_fn(
        "register-request-tool-definition",
        move |name: String, raw: String, strategy: String, prepare: SteelVal, receive: SteelVal| {
            let behavior = Behavior::Remote {
                authentication: authentication(&name, &strategy)?,
                prepare,
                receive,
            };
            let definition = tool(name, &raw, behavior)?;
            add_tool(&remote, definition);
            Ok::<bool, String>(true)
        },
    );
}

fn declaration(name: String, milliseconds: &str, raw: &str) -> Result<Declaration, String> {
    let connection: Connection = serde_json::from_str(raw)
        .map_err(|error| format!("Invalid connection for MCP server {name}: {error}"))?;
    let startup = milliseconds
        .parse()
        .map_err(|error| format!("Invalid startup time for MCP server {name}: {error}"))?;
    Ok(Declaration {
        connection,
        name,
        startup: Duration::from_millis(startup),
    })
}

fn add_server(registrations: &watch::Sender<Registrations>, server: Server) -> Result<(), String> {
    let name = &server.declaration.name;
    let repeated = registrations
        .borrow()
        .servers
        .iter()
        .any(|known| known.declaration.name == *name);
    if repeated {
        return Err(format!("Duplicate MCP server: {name}"));
    }
    registrations.send_modify(|current| current.servers.push(server));
    Ok(())
}

fn register_servers(engine: &mut Engine, registrations: &watch::Sender<Registrations>) {
    let servers = registrations.clone();
    engine.register_fn(
        "register-mcp-server-definition",
        move |name: String,
              prefix: String,
              startup: String,
              connection: String,
              describe: SteelVal,
              receive: SteelVal| {
            if crate::config::options().no_mcp {
                return Ok(false);
            }
            let server = Server {
                declaration: declaration(name, &startup, &connection)?,
                describe,
                prefix,
                receive,
            };
            add_server(&servers, server)?;
            Ok::<bool, String>(true)
        },
    );
}

fn local_peers(name: &str) -> Result<SteelVal, peers::Error> {
    let directory = peers::directory(name)?;
    let found = peers::list(&directory)?;
    let value = serde_json::to_value(found)?;
    let data = render::data(&value);
    Ok(data)
}

fn local_peer(name: &str, session: String) -> Result<SteelVal, peers::Error> {
    let directory = peers::directory(name)?;
    let id = peers::id(session)?;
    let found = peers::find(&directory, &id)?;
    let value = serde_json::to_value(found)?;
    let data = render::data(&value);
    Ok(data)
}

fn send_peer(name: &str, draft: &str) -> Result<SteelVal, peers::Error> {
    let directory = peers::directory(name)?;
    let message = peers::send(&directory, draft)?;
    let value = serde_json::to_value(message)?;
    let data = render::data(&value);
    Ok(data)
}

fn register_peers(engine: &mut Engine) {
    engine.register_fn("peer-list", |directory: String| {
        local_peers(&directory).map_err(|error| error.to_string())
    });
    engine.register_fn("peer-find", |directory: String, session: String| {
        local_peer(&directory, session).map_err(|error| error.to_string())
    });
    engine.register_fn("peer-send", |directory: String, draft: String| {
        send_peer(&directory, &draft).map_err(|error| error.to_string())
    });
}

fn saved_models(provider: &str) -> Result<SteelVal, catalogs::Error> {
    let models = catalogs::read(provider)?;
    let value = serde_json::json!(models);
    let data = render::data(&value);
    Ok(data)
}

fn register_endpoints(engine: &mut Engine) {
    engine.register_fn("saved-provider-base", |provider: String| {
        let saved = provider_endpoints::read(&provider).map_err(|error| error.to_string())?;
        let value = serde_json::json!(saved);
        let data = render::data(&value);
        Ok::<SteelVal, String>(data)
    });
    engine.register_fn("save-provider-base", |provider: String, text: String| {
        provider_endpoints::save(&provider, &text).map_err(|error| error.to_string())
    });
    engine.register_fn("reset-provider-base", |provider: String| {
        provider_endpoints::reset(&provider).map_err(|error| error.to_string())
    });
}

fn register_catalogs(engine: &mut Engine) {
    engine.register_fn("saved-provider-models", |provider: String| {
        saved_models(&provider).map_err(|error| error.to_string())
    });
    engine.register_fn(
        "save-provider-models",
        |provider: String, models: String| {
            catalogs::save(&provider, &models).map_err(|error| error.to_string())
        },
    );
}

pub fn prepare(engine: &mut Engine) -> io::Result<watch::Receiver<Registrations>> {
    json::register(engine);
    engine.register_fn("plan-phase", |value: String| {
        crate::phase::parse(&value)
            .map(crate::phase::label)
            .map_err(|error| error.to_string())
    });
    render::register(engine);
    register_catalogs(engine);
    register_endpoints(engine);
    register_peers(engine);
    engine.register_fn("ui-measurements", facts);
    engine.register_fn("ui-snapshot", facts);
    let empty = Registrations::default();
    let (handlers, registrations) = watch::channel(empty);
    register_tools(engine, &handlers);
    register_servers(engine, &handlers);
    engine.register_fn("on", move |event: String, function: SteelVal| {
        let subscription = handler(event, function)?;
        handlers.send_modify(|current| current.handlers.push(subscription));
        Ok::<bool, String>(true)
    });
    for text in [include_str!("ui.scm"), include_str!("api.scm")] {
        let script = config::embedded(text);
        config::evaluate(engine, script)?;
    }
    Ok(registrations)
}
