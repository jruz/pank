use crate::Arguments;
use pank::{chat, config, context::Conversation, instructions, sessions};
use pank::{
    events::Notice,
    extensions, host,
    modules::{self, Extension},
    orchestration, reference, roles, session, watch,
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
    #[error("config.scm: {0}")]
    Roles(#[from] roles::Error),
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
    let name = modules::file(Extension::Handoff);
    let handoff = dir.join(name);
    let request = reference::prompt(location, &handoff, id, &message).await?;
    Ok(request)
}

async fn answer(
    state: &mut session::Session,
    dir: &Path,
    port: Option<u16>,
    roles: roles::Roles,
    message: String,
) -> Result<(String, chat::Metrics), Error> {
    let mut settings = extensions::settings_in(dir)?;
    extensions::refresh(&mut settings).await;
    if let Some(reason) = extensions::error(&settings) {
        let description = reason.to_owned();
        let failure = Error::Provider(description);
        return Err(failure);
    }
    let provider = extensions::active(&settings);
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let tools = modules::file(Extension::Tools);
    let policy_file = modules::file(Extension::Instructions);
    let handlers = dir.join(tools);
    let instructions = dir.join(policy_file);
    let context = extensions::model_details(&settings).context;
    let parent = orchestration::parent(roles, context, &client, port, &handlers, &instructions)?;
    let response = session::answer(state, &provider, &parent, message).await?;
    Ok(response)
}

fn report(notices: &mut host::Notices) -> io::Result<()> {
    let mut errors = io::stderr().lock();
    loop {
        match notices.try_recv() {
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
    let opening = crate::opening(&args);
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
    let directory = config::directory()?;
    let root = directory.join("sessions");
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
    let mut settings = extensions::connected(&dir, Extension::Config, &changes)?;
    extensions::initialize(&mut settings).await?;
    let profile = extensions::profile(&settings)?;
    let name = modules::file(Extension::Instructions);
    let policy = dir.join(name);
    conversation.instructions = instructions::load(&profile, &policy).await?;
    let mut state = session::new(root, project, conversation)?;
    let roles = extensions::roles(&mut settings)?;
    let (bus, mut notices) = host::start(&dir, &changes, args.local_port);
    session::connect(&mut state, bus);
    let response = answer(&mut state, &dir, args.local_port, roles, message).await;
    report(&mut notices)?;
    let (text, metrics) = response?;
    let id = state.id;
    let mut output = io::stdout().lock();
    if args.json {
        let tokens = metrics.usage.as_ref().map(|usage| usage.input_tokens);
        let result = serde_json::json!({"text":text,"session_id":id,"input_tokens":tokens});
        writeln!(output, "{result}")?;
    } else {
        writeln!(output, "{text}")?;
    }
    Ok(ExitCode::SUCCESS)
}
