use crate::{
    connection::{Connection, Declaration},
    events::Offer,
    mcp::{self, Client},
    tool_policy,
    transport::{Authentication, Transport},
};
use futures_util::future::BoxFuture;
use pank_gleam::contracts::{
    self,
    config::{McpAuth, McpConnection, McpServer},
    tools::Event,
};
use serde_json::Value;
use std::{collections::BTreeMap, io, sync::Arc, time::Duration};
use tokio::sync::Mutex;

struct Target {
    client: Arc<Client>,
    definition: Value,
    original: String,
    server: String,
}
pub struct Catalog {
    config: Vec<McpServer>,
    policy: Arc<Mutex<tool_policy::Policy>>,
    registration: crate::events::Registration,
    source: String,
    targets: BTreeMap<String, Target>,
}
#[derive(Default)]
pub struct Servers {
    active: Option<Catalog>,
    candidate: Option<Catalog>,
    pending: Option<BoxFuture<'static, io::Result<Catalog>>>,
}
fn connection(input: &McpConnection) -> io::Result<Connection> {
    let result = match input {
        McpConnection::Process { command, keys } => {
            let (command, args) = command
                .split_first()
                .ok_or_else(|| io::Error::other("Missing MCP command"))?;
            Connection::Process {
                command: command.clone(),
                arguments: args.to_vec(),
                keys: keys.clone(),
            }
        }
        McpConnection::Remote {
            url,
            authentication,
            headers,
        } => {
            let authentication = match authentication {
                McpAuth::None => Authentication::None,
                McpAuth::Bearer(key) => {
                    let variable = key.clone();
                    Authentication::Bearer(variable)
                }
                McpAuth::Header { name, env } => Authentication::Header {
                    name: name.clone(),
                    variable: env.clone(),
                },
            };
            let transport = Transport {
                authentication,
                endpoint: url.clone(),
                headers: headers.clone(),
                session_headers: Vec::new(),
            };
            Connection::Remote(transport)
        }
    };
    Ok(result)
}
async fn prepare(server: &McpServer, startup: Duration) -> io::Result<Arc<Client>> {
    let declaration = Declaration {
        name: server.name.clone(),
        connection: connection(&server.connection)?,
        startup,
    };
    let client = mcp::connect(&declaration)
        .await
        .map_err(|error| io::Error::other(format!("{}: {error}", server.name)))?;
    let active = Arc::new(client);
    Ok(active)
}
async fn reconcile(config: Vec<McpServer>, source: String) -> io::Result<Catalog> {
    let mut policy = tool_policy::load(&source).await?;
    let reply = contracts::request(&mut policy, Event::Startup)
        .await
        .map_err(io::Error::other)?;
    let millis = reply
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| io::Error::other("Expected a positive MCP startup timeout"))?;
    let startup = Duration::from_millis(millis);
    let mut targets = BTreeMap::new();
    let connections = config.iter().map(|server| prepare(server, startup));
    let clients = futures_util::future::try_join_all(connections).await?;
    for (server, client) in config.iter().zip(clients) {
        for tool in mcp::tools(&client) {
            let event = Event::Describe {
                server: server.name.clone(),
                tool: serde_json::to_value(tool)?,
            };
            let mut definition = contracts::request(&mut policy, event)
                .await
                .map_err(io::Error::other)?;
            let name = definition
                .get("name")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| io::Error::other("Missing MCP tool name"))?;
            let name = name.replace(
                |ch: char| !ch.is_ascii_alphanumeric() && ch != '_' && ch != '-',
                "_",
            );
            if targets.contains_key(&name)
                || definition.get("type").and_then(Value::as_str) != Some("function")
                || !definition.get("parameters").is_some_and(Value::is_object)
            {
                let reason = format!("Duplicate or invalid MCP tool: {name}");
                let error = io::Error::other(reason);
                return Err(error);
            }
            let key = name.clone();
            let field = definition
                .get_mut("name")
                .ok_or_else(|| io::Error::other("Missing name"))?;
            *field = Value::String(key);
            let target = Target {
                server: server.name.clone(),
                original: tool.name.to_string(),
                definition,
                client: Arc::clone(&client),
            };
            targets.insert(name, target);
        }
    }
    let policy = Mutex::new(policy);
    Ok(Catalog {
        registration: crate::events::registration(),
        config,
        source,
        targets,
        policy: Arc::new(policy),
    })
}
pub fn invalidate(servers: &mut Servers) {
    servers.pending = None;
    servers.candidate = None;
}
pub fn publish(
    servers: &mut Servers,
    reserved: &std::collections::BTreeSet<String>,
) -> Result<(), String> {
    if let Some(candidate) = servers.candidate.take() {
        if let Some(name) = candidate
            .targets
            .keys()
            .find(|name| reserved.contains(*name))
        {
            return Err(format!("Tool already registered: {name}"));
        }
        servers.active = Some(candidate);
    }
    Ok(())
}
pub fn configure(servers: &mut Servers, config: Vec<McpServer>, source: String) {
    servers.pending = None;
    if config.is_empty() {
        servers.active = None;
        return;
    }
    if servers
        .active
        .as_ref()
        .is_some_and(|active| active.source == source && active.config == config)
    {
        return;
    }
    let task = reconcile(config, source);
    let candidate = Box::pin(task);
    servers.pending = Some(candidate);
}
pub async fn settle(servers: &mut Servers) -> io::Result<()> {
    let Some(task) = servers.pending.as_mut() else {
        return std::future::pending().await;
    };
    let outcome = task.await;
    servers.pending = None;
    let catalog = outcome?;
    servers.candidate = Some(catalog);
    Ok(())
}
pub const fn connecting(servers: &Servers) -> bool {
    servers.pending.is_some() && servers.active.is_none()
}
pub fn offers(servers: &Servers) -> impl Iterator<Item = Offer> + '_ {
    servers.active.iter().flat_map(|catalog| {
        catalog
            .targets
            .iter()
            .map(move |(name, target)| Offer::Tool {
                registration: catalog.registration,
                name: name.clone(),
                definition: target.definition.clone(),
            })
    })
}
pub fn call(
    servers: &Servers,
    registration: crate::events::Registration,
    name: &str,
    arguments: &Value,
) -> Option<BoxFuture<'static, Result<String, String>>> {
    let catalog = servers
        .active
        .as_ref()
        .filter(|catalog| catalog.registration == registration)?;
    let target = catalog.targets.get(name)?;
    let policy = Arc::clone(&catalog.policy);
    let client = Arc::clone(&target.client);
    let original = target.original.clone();
    let server = target.server.clone();
    let data = arguments.clone();
    let task = async move {
        let fields = serde_json::from_value(data).map_err(|error| error.to_string())?;
        let response = mcp::call(&client, original, fields)
            .await
            .map_err(|error| format!("{server}: {error}"))?;
        let event = Event::Received {
            server: server.clone(),
            response,
        };
        let mut registered = policy.lock().await;
        let reply = contracts::request(&mut registered, event)
            .await
            .map_err(|error| error.to_string())?;
        drop(registered);
        let result: Result<String, String> =
            serde_json::from_value(reply).map_err(|error| error.to_string())?;
        let text = result.map_err(|reason| format!("{server}: {reason}"))?;
        if !crate::bounded::fits(&text) {
            let reason = "Remote tool output exceeds 65536 bytes".into();
            return Err(reason);
        }
        Ok(text)
    };
    let response = Box::pin(task);
    Some(response)
}
