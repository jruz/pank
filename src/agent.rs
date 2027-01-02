use crate::{
    acp,
    context::{self, Attachment, AttachmentSession, Conversation},
    process::{self, Guard, Launch, Phase},
    provider::{self, Provider},
    runtime::{self, Activity, Runtime},
    sessions,
};
use pank_gleam::contracts::provider::{Event as Input, Reply};
use serde::Deserialize as _;
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Acp(#[from] acp::Error),
    #[error("Provider process is not attached")]
    Detached,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Process(#[from] process::Error),
    #[error("{0}")]
    Rejected(String),
    #[error(transparent)]
    Runtime(#[from] runtime::Error),
    #[error(transparent)]
    Storage(#[from] sessions::Error),
}

pub struct Prompt<'prompt> {
    pub completion: Option<&'prompt Value>,
    pub cwd: Option<&'prompt std::path::Path>,
    pub directory: Option<&'prompt std::path::Path>,
    pub instructions: &'prompt str,
    pub note: Option<&'prompt Value>,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Checkpoint {
    mark: context::Mark,
    session: Value,
}

#[derive(serde::Deserialize)]
struct Selection {
    arguments: Vec<String>,
    input: Vec<String>,
}

fn namespace(provider: &Provider) -> String {
    format!("{}.session", provider.name)
}

fn checkpoint(input: &Conversation, provider: &Provider) -> Result<Option<Checkpoint>, Error> {
    let key = namespace(provider);
    let name = key.as_str();
    let owner = Some(name);
    let journal = &input.journal;
    let older = journal.extensions.iter().rev();
    let saved = journal
        .events
        .iter()
        .rev()
        .chain(older)
        .find(|entry| entry.get("namespace").and_then(Value::as_str) == owner)
        .and_then(|entry| entry.get("data"));
    let Some(data) = saved else {
        return Ok(None);
    };
    let found = Checkpoint::deserialize(data)?;
    let current = context::extends(input, &found.mark).then_some(found);
    Ok(current)
}

async fn map_acp_event(
    runtime: &mut Runtime,
    provider: &Provider,
    event: acp::Event,
) -> Result<Activity, Error> {
    let activity = match event {
        acp::Event::Failed { message, settled } => Activity::Failed {
            limit: None,
            message,
            settled,
        },
        acp::Event::Finished {
            items,
            session,
            context,
            metadata,
        } => {
            let turn = if let Some(meta) = metadata {
                match runtime::acp_usage(runtime, provider, meta).await {
                    Ok(counts) => counts,
                    Err(error) => {
                        let runtime::Error::Json(cause) = error else {
                            let failure = Error::Runtime(error);
                            return Err(failure);
                        };
                        tracing::warn!(column = cause.column(), "Invalid optional ACP turn usage");
                        None
                    }
                }
            } else {
                None
            };
            let usage = crate::requests::acp_usage(context, turn)?;
            Activity::Finished {
                output: items,
                session,
                usage,
            }
        }
        acp::Event::Calls(output) => Activity::Calls {
            output,
            usage: None,
        },
        acp::Event::Ignore => Activity::Ignore,
        acp::Event::Reasoning(active) => Activity::Reasoning { active },
        acp::Event::Started => Activity::Started,
        acp::Event::Text(delta) => Activity::Text { delta },
        acp::Event::ToolFailed { call, output } => Activity::ToolFailed { call, output },
        acp::Event::ToolFinished { call, output } => Activity::ToolFinished { call, output },
        acp::Event::ToolLabel { call, label } => Activity::ToolLabel { call, label },
        acp::Event::ToolStarted {
            arguments,
            call,
            name,
        } => Activity::ToolStarted {
            arguments,
            call,
            name,
        },
    };
    Ok(activity)
}

async fn step(
    runtime: &mut Runtime,
    provider: &Provider,
    attachment: &mut Attachment,
    guard: Option<&Guard>,
    cancelling: bool,
) -> Result<Activity, Error> {
    loop {
        let activity = match &mut attachment.session {
            AttachmentSession::Acp(state) => {
                let event = acp::advance(&mut attachment.process, state, cancelling).await?;
                map_acp_event(runtime, provider, event).await?
            }
            AttachmentSession::Process(_) => {
                let line = process::read(&mut attachment.process).await?;
                runtime::activity(runtime, provider, &line).await?
            }
        };
        match &activity {
            Activity::Ignore => continue,
            Activity::Reply { input } => {
                process::write(&attachment.process, input);
                continue;
            }
            Activity::Started => {
                if let Some(phase) = guard {
                    phase.send_replace(Phase::Running);
                }
                continue;
            }
            Activity::Finished { .. } | Activity::Failed { settled: true, .. } => {
                attachment.settled = true;
                if let Some(phase) = guard {
                    phase.send_replace(Phase::Idle);
                }
            }
            Activity::Calls { .. }
            | Activity::Failed { .. }
            | Activity::Limits { .. }
            | Activity::Reasoning { .. }
            | Activity::Message
            | Activity::Ready
            | Activity::Text { .. }
            | Activity::ToolFailed { .. }
            | Activity::ToolFinished { .. }
            | Activity::ToolLabel { .. }
            | Activity::ToolStarted { .. } => {}
        }
        return Ok(activity);
    }
}

pub async fn advance(
    runtime: &mut Runtime,
    provider: &Provider,
    attachment: &mut Attachment,
    guard: Option<&Guard>,
) -> Result<Activity, Error> {
    step(runtime, provider, attachment, guard, false).await
}

pub fn drain_open_tool(attachment: &mut Attachment) -> Option<String> {
    match &mut attachment.session {
        AttachmentSession::Acp(state) => acp::drain_open_tool(state),
        AttachmentSession::Process(_) => None,
    }
}

async fn settle(
    runtime: &mut Runtime,
    provider: &Provider,
    attachment: &mut Attachment,
) -> Result<(), Error> {
    while !attachment.settled {
        step(runtime, provider, attachment, None, true).await?;
    }
    Ok(())
}

async fn launch(
    runtime: &mut Runtime,
    provider: &Provider,
    launch: &Launch,
    mark: context::Mark,
    resume: &[String],
) -> Result<Box<Attachment>, Error> {
    let selected = select(runtime, provider).await?;
    let extra = [selected.arguments.as_slice(), resume].concat();
    let process = process::start(launch, &extra)?;
    let session = launch.clone();
    let started = Attachment {
        mark,
        process,
        provider: provider.clone(),
        session: AttachmentSession::Process(session),
        settled: true,
    };
    let mut attachment = Box::new(started);
    loop {
        match advance(runtime, provider, &mut attachment, None).await? {
            Activity::Ready => return Ok(attachment),
            Activity::Failed { message, .. } => {
                let failure = Error::Rejected(message);
                return Err(failure);
            }
            Activity::Calls { .. }
            | Activity::Finished { .. }
            | Activity::Ignore
            | Activity::Limits { .. }
            | Activity::Reasoning { .. }
            | Activity::Message
            | Activity::Reply { .. }
            | Activity::Started
            | Activity::Text { .. }
            | Activity::ToolFailed { .. }
            | Activity::ToolFinished { .. }
            | Activity::ToolLabel { .. }
            | Activity::ToolStarted { .. } => {}
        }
    }
}

async fn select(runtime: &mut Runtime, provider: &Provider) -> Result<Selection, Error> {
    let level = provider::thinking_text(&provider.effort).to_owned();
    let name = provider.model.clone();
    let event = Input::Select {
        model: pank_gleam::domain::model(name).map_err(runtime::Error::from)?,
        effort: level,
    };
    let Reply::Selection(data) = ({
        let adapter = runtime::policy(runtime);
        runtime::request(adapter, provider, event).await?
    }) else {
        let failure = runtime::Error::Action("selection");
        let error = Error::Runtime(failure);
        return Err(error);
    };
    let selection = serde_json::from_value(data)?;
    Ok(selection)
}

fn lost(error: &Error) -> bool {
    matches!(
        error,
        Error::Rejected(_) | Error::Process(process::Error::Exited(..))
    )
}

async fn resume(
    runtime: &mut Runtime,
    provider: &Provider,
    input: &Conversation,
    settings: &Launch,
) -> Result<Option<Box<Attachment>>, Error> {
    let Some(saved) = checkpoint(input, provider)? else {
        return Ok(None);
    };
    let session = saved.session.clone();
    let event = Input::Resume(session);
    let Reply::Arguments(arguments) = ({
        let adapter = runtime::policy(runtime);
        runtime::request(adapter, provider, event).await?
    }) else {
        let failure = runtime::Error::Action("resume");
        let error = Error::Runtime(failure);
        return Err(error);
    };
    match launch(runtime, provider, settings, saved.mark, &arguments).await {
        Ok(attachment) => {
            let resumed = Some(attachment);
            Ok(resumed)
        }
        Err(error) => {
            if !lost(&error) {
                return Err(error);
            }
            tracing::warn!(event = "process_session_lost", %error);
            Ok(None)
        }
    }
}

async fn reuse(
    runtime: &mut Runtime,
    provider: &Provider,
    input: &Conversation,
    settings: &Launch,
    mut attachment: Box<Attachment>,
) -> Option<Box<Attachment>> {
    let matches_launch = match &attachment.session {
        AttachmentSession::Process(existing) => existing == settings,
        AttachmentSession::Acp(_) => false,
    };
    if !matches_launch
        || attachment.provider.name != provider.name
        || !process::alive(&attachment.process)
        || !context::extends(input, &attachment.mark)
    {
        return None;
    }
    if let Err(error) = settle(runtime, provider, &mut attachment).await {
        tracing::warn!(event = "process_lost", %error);
        return None;
    }
    Some(attachment)
}

async fn reuse_acp(
    runtime: &mut Runtime,
    provider: &Provider,
    input: &Conversation,
    config: &acp::Config,
    instructions: &str,
    mut attachment: Box<Attachment>,
) -> Option<Box<Attachment>> {
    let matches_config = match &attachment.session {
        AttachmentSession::Acp(state) => {
            let definitions = runtime::definitions(runtime);
            acp::compatible(state, config, definitions, instructions)
        }
        AttachmentSession::Process(_) => false,
    };
    if !matches_config
        || attachment.provider.name != provider.name
        || !process::alive(&attachment.process)
        || !context::extends(input, &attachment.mark)
    {
        return None;
    }
    if let Err(error) = settle(runtime, provider, &mut attachment).await {
        tracing::warn!(event = "acp_process_lost", %error);
        return None;
    }
    Some(attachment)
}

fn saved_session(saved: Option<&Checkpoint>) -> Option<&str> {
    saved?.session.get("id")?.as_str()
}

async fn submit_acp(
    runtime: &mut Runtime,
    provider: &Provider,
    input: &mut Conversation,
    guard: &mut Option<Guard>,
    prompt: Prompt<'_>,
) -> Result<(), Error> {
    let phase = guard.as_ref();
    let continued = running(phase);
    let current = input.attachment.take();
    let config = runtime::acp_config(runtime, provider).await?;
    let selection = acp::selection(provider);
    let active = match current {
        Some(attachment) if continued => Some(attachment),
        Some(attachment) => {
            reuse_acp(
                runtime,
                provider,
                input,
                &config,
                prompt.instructions,
                attachment,
            )
            .await
        }
        None => None,
    };
    let (mut attachment, items, mode) = if let Some(mut attachment) = active {
        if attachment.provider != *provider
            && let AttachmentSession::Acp(state) = &mut attachment.session
        {
            acp::apply_selection(&mut attachment.process, state, &selection).await?;
        }
        let items = unsent(input, &attachment.mark);
        (attachment, items, "continue")
    } else {
        let mcp_servers = runtime::acp_mcp_servers(prompt.directory).await?;
        let saved = checkpoint(input, provider)?;
        let previous = saved.as_ref();
        let saved_id = saved_session(previous);
        let current_dir = std::env::current_dir().map_err(process::Error::Io)?;
        let workspace = match prompt.cwd {
            Some(path) => path,
            None => current_dir.as_path(),
        };
        let cwd = workspace.to_string_lossy();
        let definitions = runtime::definitions(runtime);
        let (process, state, resumed) = acp::start(
            config,
            &cwd,
            &mcp_servers,
            &selection,
            saved_id,
            definitions,
            prompt.instructions,
        )
        .await?;
        let mark = match saved {
            Some(entry) if resumed => entry.mark,
            _ => context::mark(input, 0),
        };
        let state = Box::new(state);
        let started = Attachment {
            mark,
            process,
            provider: provider.clone(),
            session: AttachmentSession::Acp(state),
            settled: true,
        };
        let attachment = Box::new(started);
        if resumed {
            let items = unsent(input, &attachment.mark);
            (attachment, items, "continue")
        } else {
            let items = context::working(input);
            (attachment, items, "restore")
        }
    };
    let replay = runtime::replay(runtime, provider, items).await?;
    let owned = replay
        .into_iter()
        .map(std::borrow::Cow::into_owned)
        .collect::<Vec<_>>();
    if !continued {
        let watched = process::guard(&attachment.process);
        watched.send_replace(Phase::Running);
        *guard = Some(watched);
    }
    if let AttachmentSession::Acp(state) = &mut attachment.session {
        acp::submit(
            &attachment.process,
            state,
            mode,
            &owned,
            prompt.note,
            prompt.completion,
        )?;
    }
    attachment.settled = false;
    attachment.provider = provider.clone();
    let length = input.history.len();
    advance_mark(input, &mut attachment, length);
    input.attachment = Some(attachment);
    Ok(())
}

async fn deliver(
    runtime: &mut Runtime,
    provider: &Provider,
    attachment: &Attachment,
    items: Vec<&Value>,
    mode: &str,
    prompt: &Prompt<'_>,
) -> Result<(), Error> {
    if attachment.provider != *provider {
        let selected = select(runtime, provider).await?;
        process::write(&attachment.process, &selected.input);
    }
    let replay = runtime::replay(runtime, provider, items).await?;
    let history = replay
        .into_iter()
        .map(std::borrow::Cow::into_owned)
        .collect();
    let note = serde_json::to_value(prompt.note)?;
    let completion = serde_json::to_value(prompt.completion)?;
    let lines = runtime::process_input(
        runtime,
        provider,
        mode == "restore",
        history,
        note,
        completion,
    )
    .await?;
    process::write(&attachment.process, &lines);
    Ok(())
}

fn unsent<'input>(input: &'input Conversation, mark: &context::Mark) -> Vec<&'input Value> {
    input.history.iter().skip(mark.length).collect()
}

fn running(guard: Option<&Guard>) -> bool {
    guard.is_some_and(|phase| *phase.borrow() != Phase::Idle)
}

pub async fn submit(
    runtime: &mut Runtime,
    provider: &Provider,
    input: &mut Conversation,
    guard: &mut Option<Guard>,
    prompt: Prompt<'_>,
) -> Result<(), Error> {
    if runtime::is_acp(runtime, provider)? {
        return submit_acp(runtime, provider, input, guard, prompt).await;
    }
    let phase = guard.as_ref();
    let continued = running(phase);
    let current = input.attachment.take();
    let settings = runtime::launch(runtime, provider, prompt.instructions).await?;
    let active = match current {
        Some(attachment) if continued => Some(attachment),
        Some(attachment) => reuse(runtime, provider, input, &settings, attachment).await,
        None => None,
    };
    let (mut attachment, items, mode) = if let Some(attachment) = active {
        let items = unsent(input, &attachment.mark);
        (attachment, items, "continue")
    } else if let Some(attachment) = resume(runtime, provider, input, &settings).await? {
        let items = unsent(input, &attachment.mark);
        (attachment, items, "restore")
    } else {
        let mark = context::mark(input, 0);
        let attachment = launch(runtime, provider, &settings, mark, &[]).await?;
        (attachment, context::working(input), "restore")
    };
    if !continued {
        let watched = process::guard(&attachment.process);
        *guard = Some(watched);
    }
    deliver(runtime, provider, &attachment, items, mode, &prompt).await?;
    attachment.settled = false;
    attachment.provider = provider.clone();
    let length = input.history.len();
    advance_mark(input, &mut attachment, length);
    input.attachment = Some(attachment);
    Ok(())
}

fn advance_mark(input: &Conversation, attachment: &mut Attachment, length: usize) {
    let omitted = std::mem::take(&mut attachment.mark.omitted);
    attachment.mark = context::Mark {
        omitted,
        ..context::mark(input, length)
    };
}

pub fn finish(input: &mut Conversation, provider: &Provider, session: Value) -> Result<(), Error> {
    let mut attachment = input.attachment.take().ok_or(Error::Detached)?;
    let length = input.history.len();
    advance_mark(input, &mut attachment, length);
    let saved = Checkpoint {
        mark: attachment.mark.clone(),
        session,
    };
    input.attachment = Some(attachment);
    let data = serde_json::to_value(saved)?;
    let key = namespace(provider);
    sessions::extension(input, &key, &data)?;
    Ok(())
}

pub async fn close(input: &mut Conversation) -> Result<(), Error> {
    if let Some(attachment) = input.attachment.take() {
        process::close(attachment.process).await?;
    }
    Ok(())
}
