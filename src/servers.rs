use crate::{
    connection::Declaration,
    mcp::{self, Client},
};
use rmcp::model::Tool;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use tokio::{sync::mpsc, task};

enum State {
    Connecting(task::AbortHandle),
    Failed,
    Ready(Client),
}

struct Server {
    declaration: Declaration,
    state: State,
}

struct Target {
    server: String,
    tool: String,
}

pub struct Connected {
    pub declaration: Declaration,
    pub outcome: Result<Client, mcp::Error>,
}

pub struct Servers {
    connected: mpsc::UnboundedSender<Connected>,
    offered: BTreeMap<String, Target>,
    running: BTreeMap<String, Server>,
}

#[must_use]
pub fn new() -> (Servers, mpsc::UnboundedReceiver<Connected>) {
    let (connected, settled) = mpsc::unbounded_channel();
    let servers = Servers {
        connected,
        offered: BTreeMap::new(),
        running: BTreeMap::new(),
    };
    (servers, settled)
}

fn start(servers: &Servers, declaration: &Declaration) -> task::AbortHandle {
    let connected = servers.connected.clone();
    let requested = declaration.clone();
    let connection = async move {
        let settled = Connected {
            outcome: mcp::connect(&requested).await,
            declaration: requested,
        };
        if let Err(error) = connected.send(settled) {
            tracing::debug!(%error);
        }
    };
    tokio::spawn(connection).abort_handle()
}

fn stop(server: Server) {
    if let State::Connecting(task) = server.state {
        task.abort();
    }
}

fn launch(servers: &mut Servers, declaration: Declaration) {
    let name = declaration.name.clone();
    let task = start(servers, &declaration);
    let server = Server {
        declaration,
        state: State::Connecting(task),
    };
    servers.running.insert(name, server);
}

pub fn reconcile(servers: &mut Servers, declared: Vec<Declaration>) {
    let running = std::mem::take(&mut servers.running);
    let (kept, dropped): (BTreeMap<_, _>, BTreeMap<_, _>) = running
        .into_iter()
        .partition(|(_, server)| declared.contains(&server.declaration));
    dropped.into_values().for_each(stop);
    servers.running = kept;
    for declaration in declared {
        if !servers.running.contains_key(&declaration.name) {
            launch(servers, declaration);
        }
    }
}

pub fn settle(servers: &mut Servers, connected: Connected) -> Option<mcp::Error> {
    let Connected {
        declaration,
        outcome,
    } = connected;
    let server = servers
        .running
        .get_mut(&declaration.name)
        .filter(|server| server.declaration == declaration)?;
    match outcome {
        Ok(client) => {
            server.state = State::Ready(client);
            None
        }
        Err(error) => {
            server.state = State::Failed;
            Some(error)
        }
    }
}

pub fn connecting(servers: &Servers) -> bool {
    servers
        .running
        .values()
        .any(|server| matches!(server.state, State::Connecting(_)))
}

fn ready<'servers>(servers: &'servers Servers, name: &str) -> Option<&'servers Client> {
    match &servers.running.get(name)?.state {
        State::Ready(client) => Some(client),
        State::Connecting(_) | State::Failed => None,
    }
}

pub fn tools<'servers>(servers: &'servers Servers, name: &str) -> Option<&'servers [Tool]> {
    ready(servers, name).map(mcp::tools)
}

pub fn withdraw(servers: &mut Servers) {
    servers.offered.clear();
}

pub fn offer(servers: &mut Servers, server: &str, tool: String, name: String) {
    let target = Target {
        server: server.to_owned(),
        tool,
    };
    servers.offered.insert(name, target);
}

pub fn provider<'servers>(servers: &'servers Servers, name: &str) -> Option<&'servers str> {
    servers
        .offered
        .get(name)
        .map(|target| target.server.as_str())
}

pub fn call(servers: &Servers, name: &str, arguments: Map<String, Value>) -> Option<mcp::Answer> {
    let target = servers.offered.get(name)?;
    let client = ready(servers, &target.server)?;
    let tool = target.tool.clone();
    let answer = mcp::call(client, tool, arguments);
    Some(answer)
}
