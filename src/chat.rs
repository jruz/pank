use crate::{auth, tools};
use eventsource_stream::Eventsource as _;
use futures_util::StreamExt as _;
use serde::Deserialize as _;
use tokio::sync::mpsc;

pub const MODEL: &str = "gpt-6.3-astra";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Auth(#[from] auth::Error),
    #[error("Codex stopped: {0}")]
    Failed(String),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("Stream ended before completion")]
    Interrupted,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Tool round limit reached")]
    Limit,
    #[error(transparent)]
    Receiver(#[from] mpsc::error::SendError<String>),
    #[error(transparent)]
    Stream(#[from] eventsource_stream::EventStreamError<reqwest::Error>),
}

#[derive(serde::Deserialize)]
struct Invocation {
    arguments: String,
    call_id: String,
    name: String,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type")]
enum Event {
    #[serde(rename = "response.completed")]
    Completed { response: Response },
    #[serde(rename = "response.output_text.delta")]
    Delta { delta: String },
    #[serde(rename = "response.failed", alias = "response.incomplete")]
    Failed { response: serde_json::Value },
    #[serde(rename = "error")]
    Failure { message: String },
    #[serde(other)]
    Metadata,
}

#[derive(serde::Deserialize)]
struct Response {
    output: Vec<serde_json::Value>,
}

async fn post(
    request: reqwest::RequestBuilder,
    body: &serde_json::Value,
) -> Result<reqwest::Response, Error> {
    let reply = request
        .header("Accept", "text/event-stream")
        .json(body)
        .send()
        .await?;
    Ok(reply)
}

async fn request(
    client: &reqwest::Client,
    local_port: Option<u16>,
    input: &[serde_json::Value],
) -> Result<reqwest::Response, Error> {
    let body = serde_json::json!({
        "model": MODEL, "instructions": "You are Pank, a coding assistant. Work in the current project. Follow AGENTS.md. Never display credentials.",
        "input":input,"tools":tools::definitions(),"store":false,"stream":true,"reasoning":{"effort":"medium"}
    });
    let reply = if let Some(port) = local_port {
        let builder = client.post(format!("http://127.0.0.1:{port}/codex/responses"));
        post(builder, &body).await?
    } else {
        let builder = auth::codex(client, false).await?;
        let first = post(builder, &body).await?;
        if first.status() == reqwest::StatusCode::UNAUTHORIZED {
            let retry = auth::codex(client, true).await?;
            post(retry, &body).await?
        } else {
            first
        }
    };
    let success = reply.error_for_status()?;
    Ok(success)
}

async fn stream(
    reply: reqwest::Response,
    output: &mpsc::Sender<String>,
) -> Result<Vec<serde_json::Value>, Error> {
    let mut events = reply.bytes_stream().eventsource();
    loop {
        let event = events.next().await.ok_or(Error::Interrupted)??;
        match serde_json::from_str(&event.data)? {
            Event::Delta { delta } => output.send(delta).await?,
            Event::Completed { response } => break Ok(response.output),
            Event::Failure { message } => {
                let failure = Error::Failed(message);
                break Err(failure);
            }
            Event::Failed { response } => {
                let message = response.to_string();
                let failure = Error::Failed(message);
                break Err(failure);
            }
            Event::Metadata => {}
        }
    }
}

async fn run(call: Invocation, output: &mpsc::Sender<String>) -> Result<serde_json::Value, Error> {
    let label = format!("\n[{}]\n", call.name);
    output.send(label).await?;
    let result = match tools::execute(&call.name, &call.arguments).await {
        Ok(text) => text,
        Err(error) => format!("Tool failed: {error}"),
    };
    let item =
        serde_json::json!({"type":"function_call_output","call_id":call.call_id,"output":result});
    Ok(item)
}

#[tracing::instrument(skip_all)]
pub async fn send(
    client: &reqwest::Client,
    local_port: Option<u16>,
    input: &mut Vec<serde_json::Value>,
    output: &mpsc::Sender<String>,
) -> Result<(), Error> {
    let limit: usize = 64;
    for round in 0..=limit {
        if round == limit {
            return Err(Error::Limit);
        }
        let reply = request(client, local_port, input).await?;
        let items = stream(reply, output).await?;
        let calls = items
            .iter()
            .filter(|item| {
                item.get("type").and_then(serde_json::Value::as_str) == Some("function_call")
            })
            .map(Invocation::deserialize)
            .collect::<Result<Vec<_>, _>>()?;
        input.extend(items);
        if calls.is_empty() {
            break;
        }
        for call in calls {
            let result = run(call, output).await?;
            input.push(result);
        }
    }
    Ok(())
}
