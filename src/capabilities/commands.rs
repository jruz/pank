use crate::{
    capabilities::appearance::source,
    config, extensions, handoff, live,
    modules::{self, Extension},
    peers, provider,
};
use pank_gleam::{
    self as gleam,
    contracts::{self, commands},
};
use serde_json::Value;
use std::{io, path::Path, sync::Arc};

pub type Registry = live::View<(), Option<Arc<commands::Active>>>;
pub type Help = live::View<(), Option<Arc<commands::HelpView>>>;
pub type Preview = live::View<(), Option<Arc<commands::PreviewActive>>>;

#[derive(serde::Deserialize)]
struct Mailbox {
    acknowledged: u64,
    directory: String,
    received: u64,
    recent: Vec<String>,
    sent: u64,
    session: String,
    unread: u64,
}

fn missing(error: Option<String>) -> io::Error {
    match error {
        Some(reason) => io::Error::other(reason),
        None => io::Error::other("Missing command view reply"),
    }
}

pub async fn start_registry(session: &gleam::Session, root: &Path) -> io::Result<Registry> {
    let source = source(root, Extension::Commands);
    let mut view = live::start(session, source, &commands::REGISTRY)?;
    live::update(&view, ());
    live::changed(&mut view).await?;
    if live::value(&view).is_none() {
        let reason = live::error(&view, "Commands");
        let error = missing(reason);
        return Err(error);
    }
    Ok(view)
}

pub async fn start_help(session: &gleam::Session, root: &Path) -> io::Result<Help> {
    let source = source(root, Extension::Help);
    let mut view = live::start(session, source, &commands::HELP)?;
    live::update(&view, ());
    live::changed(&mut view).await?;
    if live::value(&view).is_none() {
        let reason = live::error(&view, "Help");
        let error = missing(reason);
        return Err(error);
    }
    Ok(view)
}

pub async fn start_preview(session: &gleam::Session, root: &Path) -> io::Result<Preview> {
    let source = source(root, Extension::Preview);
    let mut view = live::start(session, source, &commands::PREVIEW_LOAD)?;
    live::update(&view, ());
    live::changed(&mut view).await?;
    if live::value(&view).is_none() {
        let reason = live::error(&view, "Preview");
        let error = missing(reason);
        return Err(error);
    }
    Ok(view)
}

pub async fn transform(
    session: &gleam::Session,
    active: &commands::Active,
    draft: String,
) -> Result<commands::InputDecision, gleam::Error> {
    let mut session = session.clone();
    let code = commands::active_source(active);
    let mut feature = contracts::load(&mut session, &commands::TRANSFORM, code).await?;
    contracts::request(&mut feature, draft).await
}

pub async fn execute(
    session: &gleam::Session,
    active: &commands::Active,
    id: commands::CommandId,
    args: String,
    context: commands::Context,
) -> Result<String, gleam::Error> {
    let mut session = session.clone();
    let code = commands::active_source(active);
    let mut feature = contracts::load(&mut session, &commands::EXECUTE, code).await?;
    let request = commands::ExecuteRequest { id, args, context };
    contracts::request(&mut feature, request).await
}

pub async fn subagent_report(
    session: &gleam::Session,
    active: &commands::Active,
    entries: &[Value],
) -> Result<String, gleam::Error> {
    let agents = entries.iter().map(parse_subagent).collect();
    let mut session = session.clone();
    let code = commands::active_source(active);
    let mut feature = contracts::load(&mut session, &commands::SUBAGENTS, code).await?;
    contracts::request(&mut feature, agents).await
}

pub async fn render_preview(
    session: &gleam::Session,
    active: &commands::PreviewActive,
    state: String,
) -> Result<commands::PreviewResult, gleam::Error> {
    let mut session = session.clone();
    let code = commands::preview_source(active);
    let mut feature = contracts::load(&mut session, &commands::PREVIEW_RENDER, code).await?;
    contracts::request(&mut feature, state).await
}

async fn preview_source_from_disk(directory: &Path) -> io::Result<String> {
    let name = modules::file(Extension::Preview);
    if let Some(path) = config::gleam(name) {
        return tokio::fs::read_to_string(path).await;
    }
    if config::discover() {
        let path = directory.join(name);
        if let Some(body) = config::optional(&path).await? {
            return Ok(body);
        }
    }
    let bundled = modules::source(Extension::Preview).to_owned();
    Ok(bundled)
}

pub async fn preview_from_disk(directory: Option<&Path>, state: &str) -> String {
    let Some(directory) = directory else {
        return "Preview requires an interactive session".to_owned();
    };
    let code = match preview_source_from_disk(directory).await {
        Ok(code) => code,
        Err(error) => return format!("preview.gleam: {error}"),
    };
    let worker = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => return format!("preview.gleam: {error}"),
    };
    let mut session = handoff::session(&worker);
    let mut feature = match contracts::load(&mut session, &commands::PREVIEW_RENDER, &code).await {
        Ok(feature) => feature,
        Err(error) => return format!("preview.gleam: {error}"),
    };
    let argument = state.to_owned();
    match contracts::request(&mut feature, argument).await {
        Ok(commands::PreviewResult::Card(card)) => card,
        Ok(commands::PreviewResult::Unknown) => {
            "Choose pending, running, failure or monitoring-error".to_owned()
        }
        Err(error) => format!("preview.gleam: {error}"),
    }
}

fn text_field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn optional_text_field(value: &Value, key: &str) -> Option<String> {
    match value.get(key) {
        Some(Value::String(text)) if !text.is_empty() => {
            let owned = text.clone();
            Some(owned)
        }
        Some(Value::Number(number)) => {
            let owned = number.to_string();
            Some(owned)
        }
        _ => None,
    }
}

fn optional_int_field(value: &Value, key: &str) -> Option<i64> {
    match value.get(key) {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(text)) => match text.parse::<i64>() {
            Ok(parsed) => Some(parsed),
            Err(error) => {
                tracing::warn!(%error);
                None
            }
        },
        _ => None,
    }
}

fn string_list_field(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
}

fn parse_subagent(entry: &Value) -> commands::Subagent {
    commands::Subagent {
        id: text_field(entry, "id"),
        role: text_field(entry, "role"),
        message: text_field(entry, "message"),
        state: text_field(entry, "state"),
        session: optional_text_field(entry, "session"),
        cwd: optional_text_field(entry, "cwd"),
    }
}

fn setting_entry(provider: &provider::Provider, key: &str) -> Option<commands::Setting> {
    let setting = provider.settings.get(key)?;
    Some(commands::Setting {
        value: setting.value.clone(),
        source: setting.source.clone(),
    })
}

fn model_info(settings: &extensions::Settings) -> commands::ModelInfo {
    let active = extensions::active(settings);
    let details = extensions::model_details(settings);
    commands::ModelInfo {
        provider: active.name.clone(),
        name: active.model.clone(),
        effort: provider::thinking_text(&active.effort).to_owned(),
        effort_source: active.effort_source.clone(),
        reasoning_summary: setting_entry(&active, "reasoning-summary"),
        verbosity: setting_entry(&active, "verbosity"),
        service_tier: setting_entry(&active, "service-tier"),
        context: details.context.map(|value| value.to_string()),
        maximum: active.maximum,
    }
}

fn peer_info(peer: peers::Peer) -> commands::Peer {
    match peer {
        peers::Peer::Online(agent) => {
            let status = match agent.status {
                peers::Status::Busy => "busy",
                peers::Status::Idle => "idle",
            };
            commands::Peer::Online {
                id: peers::into_text(agent.id),
                project_path: agent.project_path,
                status: status.to_owned(),
            }
        }
        peers::Peer::Unreachable { id, error } => commands::Peer::Unreachable {
            id: peers::into_text(id),
            error,
        },
    }
}

fn messenger_info(status: Value) -> io::Result<commands::Messenger> {
    let mailbox: Mailbox = serde_json::from_value(status)?;
    if mailbox.directory.is_empty() {
        let error = io::Error::other("Missing messenger directory");
        return Err(error);
    }
    let path = peers::directory(&mailbox.directory).map_err(io::Error::other)?;
    let found = peers::list(&path).map_err(io::Error::other)?;
    let messenger = commands::Messenger {
        session: mailbox.session,
        directory: mailbox.directory,
        unread: mailbox.unread.to_string(),
        received: mailbox.received.to_string(),
        sent: mailbox.sent.to_string(),
        acknowledged: mailbox.acknowledged.to_string(),
        peers: found.into_iter().map(peer_info).collect(),
        recent: mailbox.recent,
    };
    Ok(messenger)
}

fn woodpecker_info(status: &Value) -> Option<commands::Woodpecker> {
    if status.is_null() {
        return None;
    }
    let watches = status
        .get("watches")
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .map(|watch| commands::Watch {
                    label: text_field(watch, "label"),
                    state: text_field(watch, "state"),
                    checked: optional_int_field(watch, "checked"),
                    pipelines: string_list_field(watch, "pipelines"),
                })
                .collect()
        });
    let recent = status
        .get("recent")
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(|row| {
                    let time = optional_int_field(row, "time")?;
                    Some(commands::RecentEvent {
                        time,
                        text: text_field(row, "text"),
                    })
                })
                .collect()
        });
    Some(commands::Woodpecker { watches, recent })
}

pub fn context(
    target: &commands::ResolvedTarget,
    session_id: Option<&str>,
    published: &serde_json::Map<String, Value>,
    now: i64,
    settings: &extensions::Settings,
) -> impl std::future::Future<Output = io::Result<commands::Context>> + use<> {
    let status = published
        .get("messenger")
        .filter(|value| matches!(target, commands::ResolvedTarget::PeerNotice) && !value.is_null())
        .cloned();
    let woodpecker = published.get("woodpecker").and_then(woodpecker_info);
    let model = model_info(settings);
    let session_id = match session_id {
        Some(value) => value.to_owned(),
        None => String::new(),
    };
    async move {
        let messenger = match status {
            Some(value) => {
                let worker = tokio::task::spawn_blocking(move || messenger_info(value));
                let info = worker.await.map_err(io::Error::other)??;
                Some(info)
            }
            None => None,
        };
        let context = commands::Context {
            session_id,
            now,
            model,
            messenger,
            woodpecker,
        };
        Ok(context)
    }
}
