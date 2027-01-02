use crate::cli::{self, Arguments};
use pank::{config, context::Conversation, experiment, instructions, sessions};
use pank::{
    events::Notice,
    extensions, host,
    modules::{self, Extension},
    orchestration, reference, session, watch,
};
use std::{
    io::{self, IsTerminal as _, Read as _, Write as _},
    path::Path,
    process::ExitCode,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("Provide a prompt with -p or pipe text on stdin")]
    Empty,
    #[error(transparent)]
    Handoff(#[from] pank::handoff::Error),
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("Provide a session ID with --resume or --reference when printing a reply")]
    Identity,
    #[error(transparent)]
    Instructions(#[from] instructions::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Orchestration(#[from] orchestration::Error),
    #[error("Provider error: {0}")]
    Provider(String),
    #[error(transparent)]
    Reference(#[from] reference::Error),
    #[error(transparent)]
    Runtime(#[from] pank::runtime::Error),
    #[error(transparent)]
    Session(#[from] session::Error),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error(transparent)]
    Watch(#[from] watch::Error),
}

fn prompt(input: Option<String>) -> Result<String, Error> {
    let text = match input {
        Some(value) => value,
        None if io::stdin().is_terminal() => return Err(Error::Empty),
        None => {
            let mut body = String::new();
            io::stdin().read_to_string(&mut body)?;
            body
        }
    };
    Ok(text)
}

async fn history(
    root: &Path,
    project: &str,
    opening: &sessions::Opening,
) -> Result<Conversation, Error> {
    if let sessions::Opening::Exact(id) = opening {
        let saved = sessions::exact(root, project, id).await?;
        return Ok(saved);
    }
    if let sessions::Opening::Resume(id) = opening {
        if id.is_empty() {
            return Err(Error::Identity);
        }
        let saved = sessions::load(root, project, id).await?;
        return Ok(saved);
    }
    if matches!(opening, sessions::Opening::Latest) {
        match sessions::resume(root, project).await {
            Ok(saved) => return Ok(saved),
            Err(error) => {
                if !matches!(error, sessions::Error::NotFound) {
                    let failure = Error::Sessions(error);
                    return Err(failure);
                }
            }
        }
    }
    let fresh = Conversation::default();
    Ok(fresh)
}

async fn opened(
    location: (&Path, &str),
    dir: &Path,
    opening: &sessions::Opening,
    message: String,
) -> Result<String, Error> {
    let sessions::Opening::Reference(id) = opening else {
        return Ok(message);
    };
    if id.is_empty() {
        return Err(Error::Identity);
    }
    let name = pank::handoff::FILE;
    let handoff = dir.join(name);
    let request = reference::prompt(location, &handoff, id, &message).await?;
    Ok(request)
}

pub async fn settings(
    dir: &Path,
    request: Option<&pank::requests::Record>,
) -> Result<extensions::Settings, Error> {
    let mut settings = extensions::settings_in(dir).await?;
    extensions::refresh(&mut settings).await;
    if let Some(reason) = extensions::error(&settings) {
        let description = reason.to_owned();
        let failure = Error::Provider(description);
        return Err(failure);
    }
    let choice = extensions::conversation_choice(&settings, request)?;
    extensions::open_conversation(&mut settings, choice)?;
    Ok(settings)
}

fn launch(
    settings: &mut extensions::Settings,
    dir: &Path,
    port: Option<u16>,
) -> Result<orchestration::Parent, Error> {
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let tools = modules::file(Extension::Tools);
    let policy_file = modules::file(Extension::Instructions);
    let handlers = dir.join(tools);
    let instructions = dir.join(policy_file);
    let mut parent = orchestration::configured(settings, &client, port, &handlers, &instructions)?;
    parent.launch.resume_after_limit = false;
    Ok(parent)
}

fn plain(node: &pank_gleam::contracts::chat::Node) -> String {
    use pank_gleam::contracts::chat::Node;
    match node {
        Node::Empty => String::new(),
        Node::Text(text) | Node::Highlight { code: text, .. } => text.clone(),
        Node::Row(items) => items.iter().map(plain).collect(),
        Node::Column(items) => items.iter().map(plain).collect::<Vec<_>>().join("\n"),
        Node::Target { child, .. }
        | Node::Style { child, .. }
        | Node::Fill(child)
        | Node::Fit { child, .. }
        | Node::Hyperlink { child, .. } => plain(child),
        Node::Grid { rows, bar, .. } => rows
            .iter()
            .map(|row| row.iter().map(plain).collect::<Vec<_>>().join(bar))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn report(notices: &mut host::Notices, execution: &session::Execution) -> io::Result<()> {
    let mut errors = io::stderr().lock();
    for failure in session::listener_errors(execution) {
        writeln!(errors, "{failure}")?;
    }
    loop {
        match notices.try_recv() {
            Ok(Notice::Cards(_, rows)) => {
                for row in rows {
                    let text = plain(&row);
                    writeln!(errors, "{text}")?;
                }
            }
            Ok(Notice::Subscriptions(_)) => tracing::trace!("browser login status"),
            Ok(Notice::Fact(name, _) | Notice::Quotas(name)) => tracing::trace!(%name),
            Ok(Notice::Feedback(text) | Notice::Submit(text) | Notice::Tool(text)) => {
                writeln!(errors, "{text}")?;
            }
            Err(error) => {
                tracing::trace!(%error);
                break;
            }
        }
    }
    Ok(())
}

pub async fn run(args: Arguments) -> Result<ExitCode, Error> {
    let opening = cli::opening(&args);
    let fresh = matches!(opening, sessions::Opening::Fresh);
    let bare = args.print.is_none() && !args.json && fresh;
    let message = prompt(args.print)?;
    if bare && message.is_empty() {
        let code = ExitCode::SUCCESS;
        return Ok(code);
    }
    if message.trim().is_empty() {
        return Err(Error::Empty);
    }
    let started = std::time::Instant::now();
    let directory = config::directory()?;
    let root = sessions::root(&directory);
    let dir = match args.extensions_dir {
        Some(path) => path,
        None => directory,
    };
    let project = match args.local_port {
        Some(port) => format!("fixture-{port}"),
        None => config::project()?,
    };
    let mut conversation = history(&root, &project, &opening).await?;
    let message = opened((&root, &project), &dir, &opening, message).await?;
    let changes = watch::extensions(&dir)?;
    let request = conversation.journal.requests.last();
    let mut settings = settings(&dir, request).await?;
    let mut parent = launch(&mut settings, &dir, args.local_port)?;
    let profile = extensions::preview_profile(&settings)?;
    conversation.instructions = instructions::load(&profile, &parent.launch.instructions).await?;
    let (sender, events) = tokio::sync::mpsc::unbounded_channel();
    let sources = if args.json {
        let delegated = sender.clone();
        parent.launch.experiment = Some(delegated);
        conversation.experiment = Some(sender);
        experiment::sources(&conversation.instructions).await?
    } else {
        Vec::new()
    };
    let resumed = conversation.saved_id.is_some();
    let mut state = session::new(root, project, conversation)?;
    let session = pank::gleam_session::current()?;
    let (bus, mut notices) = host::start(&dir, &changes, args.local_port, &session);
    let role = extensions::role(&settings);
    let reason = if resumed {
        pank::events::StartReason::Resume
    } else {
        pank::events::StartReason::Startup
    };
    session::connect(&mut state, bus, role, reason);
    let provider = extensions::active(&settings);
    let response = session::answer(&mut state, &provider, &parent, message).await;
    report(&mut notices, &state.execution)?;
    let (text, metrics) = response?;
    let id = state.id;
    if args.json {
        let tokens = metrics.usage.as_ref().and_then(pank::requests::input);
        let mut result = experiment::report(events, &sources).await;
        let saved = state.conversation.saved_id.map(|key| {
            sessions::directory(&state.root, &state.project).join(format!("{key}.jsonl"))
        });
        let model = format!("{}/{}", provider.name, provider.model);
        let metadata = serde_json::json!({"text":text,"session_id":id,"input_tokens":tokens,
            "edit_strategy":extensions::edit_strategy(&settings),
            "session_path":saved,"elapsed_ms":started.elapsed().as_millis(),
            "model":model,"effort":pank::provider::thinking_text(&provider.effort),"fast":pank::provider::fast(&provider),
            "role":role.map(|named| &named.name),"instruction_files":state.conversation.instructions.hashes
        });
        if let (serde_json::Value::Object(fields), serde_json::Value::Object(extra)) =
            (&mut result, metadata)
        {
            fields.extend(extra);
        }
        writeln!(io::stdout().lock(), "{result}")?;
    } else {
        writeln!(io::stdout().lock(), "{text}")?;
    }
    Ok(ExitCode::SUCCESS)
}
