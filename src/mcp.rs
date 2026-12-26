use crate::{
    connection::{Connection, Declaration},
    process, secrets, shell,
    transport::{self, Transport},
};
use futures_util::future::BoxFuture;
use rmcp::{
    RoleClient, ServiceExt as _,
    model::{CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, Tool},
    service::{ClientInitializeError, Peer, RunningService, ServiceError},
    transport::{
        StreamableHttpClientTransport,
        streamable_http_client::StreamableHttpClientTransportConfig as Settings,
    },
};
use serde_json::{Map, Value};
use std::{io, time::Duration};
use tokio::time;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Closed(String),
    #[error("{reason}: {line}")]
    Exited { line: String, reason: String },
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Set {0} to use this server")]
    Key(String),
    #[error(transparent)]
    Secret(#[from] secrets::Error),
    #[error("Cannot start {command}: {reason}")]
    Start { command: String, reason: io::Error },
    #[error("No answer within {} seconds", .0.as_secs())]
    Timeout(Duration),
    #[error(transparent)]
    Transport(transport::Error),
}

type Service = RunningService<RoleClient, ClientConfig>;
pub type Answer = BoxFuture<'static, Result<Value, Error>>;

pub struct Client {
    request: Box<dyn Fn(String, Map<String, Value>) -> Answer + Send + Sync>,
    tools: Vec<Tool>,
}

fn unopened(error: &ClientInitializeError) -> Error {
    let reason = if let ClientInitializeError::TransportError { error: cause, .. } = error {
        cause.error.to_string()
    } else {
        error.to_string()
    };
    Error::Closed(reason)
}

fn refused(error: &ServiceError) -> Error {
    let reason = if let ServiceError::McpError(cause) = error {
        cause.message.to_string()
    } else if let ServiceError::TransportSend(cause) = error {
        cause.error.to_string()
    } else {
        error.to_string()
    };
    Error::Closed(reason)
}

fn unprepared(error: transport::Error) -> Error {
    if let transport::Error::Key(variable) = error {
        return Error::Key(variable);
    }
    Error::Transport(error)
}

fn identity() -> ClientConfig {
    let name = env!("CARGO_PKG_NAME");
    let version = env!("CARGO_PKG_VERSION");
    let implementation = Implementation::new(name, version);
    let capabilities = ClientCapabilities::default();
    ClientConfig::new(capabilities, implementation)
}

async fn environment(keys: &[String]) -> Result<Vec<(String, String)>, Error> {
    let mut variables = Vec::new();
    for key in keys {
        let name = key.clone();
        let Some(value) = secrets::find(key).await? else {
            let missing = Error::Key(name);
            return Err(missing);
        };
        variables.push((name, value));
    }
    Ok(variables)
}

async fn local(command: &str, arguments: &[String], keys: &[String]) -> Result<Service, Error> {
    let variables = environment(keys).await?;
    let (transport, stderr) =
        shell::server(command, arguments, variables).map_err(|reason| Error::Start {
            command: command.to_owned(),
            reason,
        })?;
    let reading = process::last_line(stderr);
    let errors = tokio::spawn(reading);
    let failure = match identity().serve(transport).await {
        Ok(service) => return Ok(service),
        Err(error) => unopened(&error),
    };
    let line = errors.await.map_err(io::Error::other)??;
    if line.is_empty() {
        return Err(failure);
    }
    let reason = failure.to_string();
    Err(Error::Exited { line, reason })
}

async fn remote(transport: &Transport) -> Result<Service, Error> {
    let client = reqwest::Client::new();
    let headers = transport::headers(&client, transport, false, false)
        .await
        .map_err(unprepared)?;
    let custom = headers
        .into_iter()
        .filter_map(|(name, value)| name.map(|key| (key, value)))
        .collect();
    let endpoint = transport.endpoint.as_str();
    let settings = Settings::with_uri(endpoint).custom_headers(custom);
    let connection = StreamableHttpClientTransport::from_config(settings);
    let service = identity()
        .serve(connection)
        .await
        .map_err(|error| unopened(&error))?;
    Ok(service)
}

fn request(peer: Peer<RoleClient>, tool: String, arguments: Map<String, Value>) -> Answer {
    let params = CallToolRequestParams::new(tool).with_arguments(arguments);
    Box::pin(async move {
        let result = peer
            .call_tool(params)
            .await
            .map_err(|error| refused(&error))?;
        let value = serde_json::to_value(result)?;
        Ok(value)
    })
}

async fn equip(service: Service) -> Result<Client, Error> {
    let tools = service
        .list_all_tools()
        .await
        .map_err(|error| refused(&error))?;
    let request = Box::new(move |tool, arguments| {
        let peer = service.peer().clone();
        request(peer, tool, arguments)
    });
    Ok(Client { request, tools })
}

async fn open(connection: &Connection) -> Result<Client, Error> {
    let service = match connection {
        Connection::Process {
            arguments,
            command,
            keys,
        } => local(command, arguments, keys).await?,
        Connection::Remote(transport) => remote(transport).await?,
    };
    equip(service).await
}

pub async fn connect(declaration: &Declaration) -> Result<Client, Error> {
    let limit = declaration.startup;
    let opening = open(&declaration.connection);
    tokio::select! {
        opened = opening => opened,
        () = time::sleep(limit) => Err(Error::Timeout(limit)),
    }
}

#[must_use]
pub fn tools(client: &Client) -> &[Tool] {
    &client.tools
}

pub fn call(client: &Client, tool: String, arguments: Map<String, Value>) -> Answer {
    (client.request)(tool, arguments)
}
