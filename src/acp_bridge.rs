use crate::identity;
use http_body_util::{BodyExt as _, Limited};
use hyper::{
    Method, Request, Response, StatusCode, body::Incoming, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{convert::Infallible, io, sync::Arc, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot, watch},
    task::JoinSet,
    time::timeout,
};

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
pub struct McpServer {
    pub args: Option<Vec<String>>,
    pub command: Option<String>,
    pub headers: Option<Vec<(String, String)>>,
    pub name: String,
    pub url: Option<String>,
}

#[derive(Debug)]
pub struct Bridge {
    active: watch::Sender<Option<mpsc::Sender<Call>>>,
    definitions: Value,
    incoming: mpsc::Receiver<Call>,
    pending: Option<(String, oneshot::Sender<Value>)>,
}

#[derive(Debug)]
struct Call {
    answer: oneshot::Sender<Value>,
    arguments: String,
    name: String,
}

struct Access {
    active: watch::Receiver<Option<mpsc::Sender<Call>>>,
    authorization: String,
    tools: Vec<Value>,
}

pub fn matches(bridge: &Bridge, definitions: &Value) -> bool {
    bridge.definitions == *definitions
}

pub fn begin(bridge: &mut Bridge) {
    let (sender, receiver) = mpsc::channel(8);
    bridge.incoming = receiver;
    bridge.active.send_replace(Some(sender));
}

pub fn end(bridge: &mut Bridge) {
    bridge.active.send_replace(None);
    bridge.incoming = mpsc::channel(1).1;
    bridge.pending = None;
}

pub async fn receive(bridge: &mut Bridge) -> io::Result<Value> {
    loop {
        let Some(call) = bridge.incoming.recv().await else {
            return Err(io::Error::other("ACP tool bridge closed"));
        };
        if call.answer.is_closed() {
            continue;
        }
        let id = identity::create().map_err(io::Error::other)?;
        let item = json!({"type":"function_call", "name":call.name, "arguments":call.arguments, "call_id":id});
        bridge.pending = Some((id, call.answer));
        return Ok(item);
    }
}

pub fn respond(bridge: &mut Bridge, items: &[Value]) -> bool {
    let Some((id, answer)) = bridge.pending.take() else {
        return false;
    };
    let value = items.iter().find(|item| {
        item.get("call_id").and_then(Value::as_str) == Some(&id) && item.get("output").is_some()
    });
    let result = match value.and_then(|item| item.get("output")) {
        Some(Value::String(text)) => json!({"content":[{"type":"text","text":text}]}),
        Some(parts @ Value::Array(_)) => json!({"content":parts}),
        Some(other) => json!({"content":[{"type":"text","text":other.to_string()}]}),
        None => json!({"isError":true,"content":[{"type":"text","text":"Tool cancelled"}]}),
    };
    if answer.send(result).is_err() {
        tracing::debug!("ACP tool client disconnected");
    }
    true
}

fn tool(definition: &Value) -> io::Result<Value> {
    let mut fields = definition
        .as_object()
        .cloned()
        .ok_or_else(|| io::Error::other("Invalid tool definition"))?;
    fields.remove("type");
    fields.remove("strict");
    let schema = fields
        .remove("parameters")
        .ok_or_else(|| io::Error::other("Missing tool schema"))?;
    fields.insert("inputSchema".into(), schema);
    Ok(Value::Object(fields))
}

pub async fn start(definitions: &Value) -> io::Result<(Bridge, McpServer)> {
    let tools = definitions
        .as_array()
        .ok_or_else(|| io::Error::other("Expected a tool list"))?
        .iter()
        .map(tool)
        .collect::<io::Result<Vec<_>>>()?;
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
    let url = format!("http://{}/mcp/", listener.local_addr()?);
    let token = identity::create().map_err(io::Error::other)?;
    let authorization = format!("Bearer {token}");
    let server = McpServer {
        name: "pank".into(),
        url: Some(url),
        headers: Some(vec![("Authorization".into(), authorization.clone())]),
        command: None,
        args: None,
    };
    let (active, receiver) = watch::channel(None);
    let access = Arc::new(Access {
        authorization,
        tools,
        active: receiver,
    });
    tokio::spawn(serve(listener, access));
    let bridge = Bridge {
        definitions: definitions.clone(),
        active,
        incoming: mpsc::channel(1).1,
        pending: None,
    };
    Ok((bridge, server))
}

async fn serve(listener: TcpListener, access: Arc<Access>) {
    let mut tasks = JoinSet::new();
    let mut lifetime = access.active.clone();
    loop {
        tokio::select! {
            change = lifetime.changed() => if change.is_err() { return; },
            Some(Err(error)) = tasks.join_next(), if !tasks.is_empty() => tracing::warn!(%error,"ACP connection failed"),
            accepted = listener.accept(), if tasks.len() < 32 => {
                let (stream, _) = match accepted {
                    Ok(connection) => connection,
                    Err(error) => { tracing::error!(%error,"ACP listener failed"); return; }
                };
                let shared = Arc::clone(&access);
                tasks.spawn(connection(stream, shared));
            }
        }
    }
}

async fn connection(stream: tokio::net::TcpStream, shared: Arc<Access>) {
    let service = service_fn(|request| handle(&shared, request));
    let connection = http1::Builder::new()
        .timer(hyper_util::rt::TokioTimer::new())
        .header_read_timeout(Duration::from_secs(10))
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service);
    if let Err(error) = connection.await {
        tracing::debug!(%error, "ACP connection closed");
    }
}

fn empty(status: StatusCode) -> Response<String> {
    let mut response = Response::new(String::new());
    *response.status_mut() = status;
    response
}

async fn handle(
    access: &Access,
    request: Request<Incoming>,
) -> Result<Response<String>, Infallible> {
    let headers = request.headers();
    if request.uri().path() != "/mcp/"
        || headers.contains_key("origin")
        || headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            != Some(&access.authorization)
    {
        return Ok(empty(StatusCode::FORBIDDEN));
    }
    if request.method() != Method::POST {
        return Ok(empty(StatusCode::METHOD_NOT_ALLOWED));
    }
    let turn = access.active.borrow().clone();
    let body = Limited::new(request.into_body(), 4 * 1024 * 1024);
    let Ok(Ok(bytes)) = timeout(Duration::from_secs(15), body.collect()).await else {
        return Ok(empty(StatusCode::BAD_REQUEST));
    };
    let Ok(message) = serde_json::from_slice::<Value>(&bytes.to_bytes()) else {
        return Ok(empty(StatusCode::BAD_REQUEST));
    };
    let Some(id) = message.get("id") else {
        return Ok(empty(StatusCode::ACCEPTED));
    };
    let mut response = Response::new(
        match rpc(&access.tools, turn, &message).await {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err((code, reason)) => {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":reason}})
            }
        }
        .to_string(),
    );
    Response::<String>::headers_mut(&mut response).insert(
        "content-type",
        hyper::header::HeaderValue::from_static("application/json"),
    );
    Ok(response)
}

async fn rpc(
    tools: &[Value],
    turn: Option<mpsc::Sender<Call>>,
    message: &Value,
) -> Result<Value, (i32, &'static str)> {
    match message.get("method").and_then(Value::as_str) {
        Some("initialize") => {
            let version = match message
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
            {
                Some("2025-03-26") => "2025-03-26",
                Some("2025-06-18") => "2025-06-18",
                _ => "2025-11-25",
            };
            Ok(
                json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"pank","version":env!("CARGO_PKG_VERSION")}}),
            )
        }
        Some("ping") => Ok(json!({})),
        Some("tools/list") => Ok(json!({"tools":tools})),
        Some("tools/call") => {
            let invalid = (-32_602_i32, "Unknown or invalid Pank tool");
            let name = message
                .pointer("/params/name")
                .and_then(Value::as_str)
                .ok_or(invalid)?;
            if !tools
                .iter()
                .any(|tool| tool.get("name").and_then(Value::as_str) == Some(name))
            {
                return Err(invalid);
            }
            let arguments = match message.pointer("/params/arguments") {
                Some(value @ Value::Object(_)) => value.to_string(),
                None => "{}".into(),
                Some(_) => return Err(invalid),
            };
            let closed = (-32_000_i32, "Pank turn is inactive");
            let (answer, response) = oneshot::channel();
            let call = Call {
                name: name.to_owned(),
                arguments,
                answer,
            };
            turn.ok_or(closed)?
                .send(call)
                .await
                .map_err(|_error| closed)?;
            response.await.map_err(|_error| closed)
        }
        _ => Err((-32_601_i32, "Method not found")),
    }
}
