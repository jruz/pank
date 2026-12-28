use crate::{digest, instructions, operation::Status, requests, skills};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};
use tokio::{fs, sync::mpsc};

pub type Recorder = mpsc::UnboundedSender<Event>;

#[derive(Debug)]
pub enum Event {
    Read(Read),
    Request(Request),
    Tool(Tool),
}

#[derive(Debug, serde::Serialize)]
pub struct Request {
    cached_input_tokens: Option<u64>,
    input_tokens: Option<u64>,
    model: String,
    output_tokens: Option<u64>,
    prompt_hash: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct Tool {
    call_id: String,
    elapsed_ms: u128,
    name: String,
    status: Status,
}

#[derive(Debug, serde::Serialize)]
pub struct Read {
    call_id: String,
    hash: String,
    path: PathBuf,
}

#[derive(serde::Serialize)]
pub struct Skill {
    references: BTreeMap<PathBuf, String>,
    #[serde(skip)]
    resolved: PathBuf,
    #[serde(flatten)]
    source: skills::Source,
}

fn emit(observer: &Recorder, event: Event) {
    if let Err(error) = observer.send(event) {
        tracing::debug!(%error);
    }
}

pub fn request(observer: &Recorder, record: &requests::Record) {
    let usage = record.usage.as_ref();
    let count = |key: &str| usage?.get(key)?.as_u64();
    let cached = usage
        .and_then(|value| value.get("input_tokens_details"))
        .and_then(|details| details.get("cached_tokens"))
        .and_then(Value::as_u64);
    let request = Request {
        prompt_hash: requests::prompt_hash(record),
        model: format!("{}/{}", record.provider, record.model),
        input_tokens: count("input_tokens"),
        cached_input_tokens: cached,
        output_tokens: count("output_tokens"),
    };
    let event = Event::Request(request);
    emit(observer, event);
}

pub fn tool(observer: &Recorder, id: &str, name: &str, status: Status, elapsed_ms: u128) {
    let call = Tool {
        call_id: id.to_owned(),
        name: name.to_owned(),
        status,
        elapsed_ms,
    };
    let event = Event::Tool(call);
    emit(observer, event);
}

pub async fn read(observer: Option<&Recorder>, id: &str, path: &Path, text: &str) {
    let Some(sender) = observer else { return };
    let path = match fs::canonicalize(path).await {
        Ok(resolved) => resolved,
        Err(error) => {
            tracing::debug!(%error);
            path.to_owned()
        }
    };
    let file = Read {
        call_id: id.to_owned(),
        path,
        hash: digest::text(text),
    };
    let event = Event::Read(file);
    emit(sender, event);
}

pub async fn sources(snapshot: &instructions::Snapshot) -> io::Result<Vec<Skill>> {
    let mut skills = Vec::new();
    for source in &snapshot.skills {
        let source_path = skills::path(source);
        let resolved = fs::canonicalize(source_path).await?;
        let directory = resolved
            .parent()
            .ok_or_else(|| io::Error::other("Missing skill directory"))?;
        let mut references = BTreeMap::new();
        for relative in &source.references {
            let path = directory.join(relative);
            if !fs::try_exists(&path).await? {
                continue;
            }
            let file = fs::canonicalize(&path).await?;
            if !file.starts_with(directory)
                || file == resolved
                || references.contains_key(&file)
                || !fs::metadata(&file).await?.is_file()
            {
                continue;
            }
            let hash = digest::file(&file).await?;
            references.insert(file, hash);
        }
        skills.push(Skill {
            source: source.clone(),
            resolved,
            references,
        });
    }
    Ok(skills)
}

pub async fn report(mut events: mpsc::UnboundedReceiver<Event>, sources: &[Skill]) -> Value {
    let mut requests = Vec::new();
    let mut tools = Vec::new();
    let mut reads = Vec::new();
    events.close();
    while let Some(event) = events.recv().await {
        match event {
            Event::Tool(call) => tools.push(call),
            Event::Request(row) => requests.push(row),
            Event::Read(file) => reads.push(file),
        }
    }
    let failures = tools
        .iter()
        .filter(|call| !matches!(call.status, Status::Success))
        .count();
    let advertised = sources
        .iter()
        .filter(|skill| !skill.source.injected)
        .map(|skill| &skill.source.name)
        .collect::<Vec<_>>();
    let injected = sources
        .iter()
        .filter(|skill| skill.source.injected)
        .map(|skill| &skill.source.name)
        .collect::<Vec<_>>();
    let observed = reads.iter().filter_map(|file| {
        let skill = sources.iter().find(|skill| file.path == skill.resolved || skill.references.contains_key(&file.path))?;
        let row = serde_json::json!({"skill":skill.source.name,"call_id":file.call_id,"path":file.path,"hash":file.hash});
        Some(row)
    }).collect::<Vec<_>>();
    serde_json::json!({
        "requests":requests, "request_count": requests.len(),
        "prompt_hash": requests.first().and_then(|row| row.prompt_hash.as_ref()),
        "totals": {
            "input_tokens": requests.iter().map(|row| row.input_tokens).sum::<Option<u64>>(),
            "cached_input_tokens": requests.iter().map(|row| row.cached_input_tokens).sum::<Option<u64>>(),
            "output_tokens": requests.iter().map(|row| row.output_tokens).sum::<Option<u64>>()
        },
        "tool_calls":tools,"tool_call_count":tools.len(),"tool_failures":failures,
        "skills":sources, "advertised_skills":advertised, "injected_skills":injected,"skill_reads":observed
    })
}
