use crate::transcript::{self, Row};
use pank::{chat, context::Conversation, instructions, jobs, provider::Provider};
use std::{collections::BTreeMap, num::NonZeroUsize, path::PathBuf};
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Worker {0} is no longer running")]
    Closed(usize, #[source] mpsc::error::SendError<String>),
    #[error("Invalid worker number: {0}")]
    Invalid(#[from] std::num::ParseIntError),
    #[error("Unknown worker {0}")]
    Missing(usize),
    #[error("Usage: /worker ID or /worker-steer ID message")]
    Usage,
}

pub struct Launch {
    pub client: reqwest::Client,
    pub handlers: PathBuf,
    pub instructions: instructions::Snapshot,
    pub limit: NonZeroUsize,
    pub port: Option<u16>,
    pub provider: Provider,
}

#[derive(Default)]
pub struct Pool {
    entries: BTreeMap<usize, Worker>,
    owner: String,
    tasks: tokio::task::JoinSet<Completion>,
}

struct Worker {
    completion: Option<Completion>,
    delivered: bool,
    owner: String,
    steering: mpsc::UnboundedSender<String>,
}

struct Completion {
    id: usize,
    result: String,
    transcript: String,
}

async fn execute(
    id: usize,
    launch: Launch,
    mut history: Conversation,
    steering: mpsc::UnboundedReceiver<String>,
) -> Completion {
    let registry = jobs::Registry::default();
    let path = launch.handlers.as_path();
    let turn = chat::Turn {
        handlers: Some(path),
        limit: launch.limit,
        progress: None,
        registry: &registry,
        steering,
    };
    let (sender, mut receiver) = mpsc::channel(32);
    let run = async {
        let result = chat::send_with_handlers(
            &launch.client,
            launch.port,
            &launch.provider,
            &mut history,
            &sender,
            turn,
        )
        .await;
        drop(sender);
        result
    };
    let drain = async {
        let mut output = String::new();
        while let Some(update) = receiver.recv().await {
            match update {
                chat::Update::Text(text) => output.push_str(&text),
                chat::Update::Steered(_) => output.clear(),
                chat::Update::Started { .. }
                | chat::Update::Finished(_)
                | chat::Update::Tool(_) => {}
            }
        }
        output
    };
    let (outcome, output) = tokio::join!(run, drain);
    jobs::shutdown(&registry).await;
    let result = match outcome {
        Ok(metrics) if metrics.paused => format!("request limit reached: {output}"),
        Ok(_) => format!("done: {output}"),
        Err(error) => format!("failed: {error}"),
    };
    let transcript = transcript::replay(&history.history)
        .into_iter()
        .map(|row| match row {
            Row::User(value) => format!("User: {value}"),
            Row::Assistant(value) => format!("Assistant: {value}"),
            Row::Notice(value) => value,
        })
        .collect::<Vec<_>>()
        .join("\n");
    Completion {
        id,
        result,
        transcript,
    }
}

pub fn start(pool: &mut Pool, mut launch: Launch, prompt: &str) -> String {
    let id = pool.entries.len() + 1;
    let (sender, steering) = mpsc::unbounded_channel();
    let owner = pool.owner.clone();
    let key = format!("{owner}-worker-{id}");
    let user = serde_json::json!({"role":"user","content":prompt});
    let history = Conversation {
        cache_key: Some(key),
        history: vec![user],
        instructions: std::mem::take(&mut launch.instructions),
        ..Conversation::default()
    };
    let task = execute(id, launch, history, steering);
    let runtime = tokio::runtime::Handle::current();
    pool.tasks.spawn_on(task, &runtime);
    let worker = Worker {
        completion: None,
        delivered: false,
        owner,
        steering: sender,
    };
    pool.entries.insert(id, worker);
    format!("Worker {id} started")
}

pub fn running(pool: &Pool) -> usize {
    pool.tasks.len()
}

pub fn select(pool: &mut Pool, owner: &str) {
    owner.clone_into(&mut pool.owner);
}

pub async fn advance(pool: &mut Pool) -> Result<(), tokio::task::JoinError> {
    if let Some(done) = pool.tasks.join_next().await.transpose()?
        && let Some(worker) = pool.entries.get_mut(&done.id)
    {
        worker.completion = Some(done);
    }
    Ok(())
}

pub fn deliver(pool: &mut Pool, view: &mut transcript::Transcript) {
    for (id, worker) in &mut pool.entries {
        if worker.owner == pool.owner
            && !worker.delivered
            && let Some(done) = &worker.completion
        {
            let notice = format!("\nWorker {id} {}\n", done.result);
            transcript::text(view, &notice);
            worker.delivered = true;
        }
    }
}

pub fn command(pool: &Pool, action: &str, args: &str) -> Result<String, Error> {
    if action == "workers" {
        let mut lines = vec!["Session workers:".to_owned()];
        for (id, worker) in &pool.entries {
            if worker.owner == pool.owner {
                let state = if worker.completion.is_some() {
                    "finished"
                } else {
                    "running"
                };
                lines.push(format!("Worker {id} {state}"));
            }
        }
        let list = lines.join("\n");
        return Ok(list);
    }
    let mut parts = args.splitn(2, char::is_whitespace);
    let number = parts.next().ok_or(Error::Usage)?;
    let id = number.parse::<usize>()?;
    let missing = Error::Missing(id);
    let worker = pool
        .entries
        .get(&id)
        .filter(|entry| entry.owner == pool.owner)
        .ok_or(missing)?;
    match (action, parts.next()) {
        ("worker", None) => match &worker.completion {
            Some(done) => {
                let text = done.transcript.clone();
                Ok(text)
            }
            None => Ok(format!("Worker {id} running")),
        },
        ("worker-steer", Some(message)) if !message.trim().is_empty() => {
            let text = message.to_owned();
            worker
                .steering
                .send(text)
                .map_err(|error| Error::Closed(id, error))?;
            Ok(format!("Steering worker {id}"))
        }
        _ => Err(Error::Usage),
    }
}
