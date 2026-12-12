use crate::{
    Arguments,
    extensions::{self, Extension},
};
use pank::{chat, config, context::Conversation, instructions, jobs, sessions};
use std::{
    io::{self, IsTerminal as _, Read as _, Write as _},
    path::Path,
    process::ExitCode,
};
use tokio::sync::mpsc;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Chat(#[from] chat::Error),
    #[error(transparent)]
    Config(#[from] std::env::VarError),
    #[error("Provide a prompt with -p or pipe text on stdin")]
    Empty,
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error(transparent)]
    Instructions(#[from] instructions::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("Provider error: {0}")]
    Provider(&'static str),
    #[error(transparent)]
    Sessions(#[from] sessions::Error),
    #[error(transparent)]
    Time(#[from] std::time::SystemTimeError),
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

async fn history(root: &Path, project: &str, resume: bool) -> Result<Conversation, Error> {
    if resume {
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

async fn answer(
    conversation: &mut Conversation,
    dir: &Path,
    port: Option<u16>,
) -> Result<(String, chat::Metrics), Error> {
    let mut settings = extensions::settings(dir)?;
    extensions::refresh(&mut settings).await;
    if let Some(reason) = extensions::error(&settings) {
        let failure = Error::Provider(reason);
        return Err(failure);
    }
    let provider = extensions::active(&settings);
    let limit = extensions::configured_limit(dir).await?;
    let policy = reqwest::redirect::Policy::none();
    let client = reqwest::Client::builder().redirect(policy).build()?;
    let registry = jobs::Registry::default();
    let (_, steering) = mpsc::unbounded_channel();
    let name = extensions::file(Extension::Tools);
    let path = dir.join(name);
    let handlers = path.as_path();
    let turn = chat::Turn {
        handlers: Some(handlers),
        limit,
        progress: None,
        registry: &registry,
        steering,
    };
    let (sender, mut receiver) = mpsc::channel(32);
    let request = async move {
        chat::send_with_handlers(&client, port, provider, conversation, &sender, turn).await
    };
    let collect = async {
        let mut reply = String::new();
        while let Some(update) = receiver.recv().await {
            if let chat::Update::Text(text) = update {
                reply.push_str(&text);
            }
        }
        reply
    };
    let (result, text) = tokio::join!(request, collect);
    jobs::shutdown(&registry).await;
    Ok((text, result?))
}

pub async fn run(args: Arguments) -> Result<ExitCode, Error> {
    let bare = args.print.is_none() && !args.json && !args.continue_session;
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
    let mut conversation = history(&root, &project, args.continue_session).await?;
    let (home, codex) = config::instruction_roots()?;
    let cwd = std::env::current_dir()?;
    let name = extensions::file(Extension::Instructions);
    let policy = dir.join(name);
    conversation.instructions = instructions::discover(&home, &codex, &cwd, &policy).await?;
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    let id = elapsed.as_nanos().to_string();
    conversation
        .cache_key
        .get_or_insert_with(|| format!("pank-{id}"));
    let user = serde_json::json!({"role":"user","content":message});
    conversation.history.push(user);
    let (text, metrics) = answer(&mut conversation, &dir, args.local_port).await?;
    sessions::save(&root, &project, &id, &conversation).await?;
    let mut output = io::stdout().lock();
    if args.json {
        let tokens = metrics.usage.as_ref().map(|usage| usage.input_tokens);
        let result = serde_json::json!({"text":text,"session_id":id,"paused":metrics.paused,"input_tokens":tokens});
        writeln!(output, "{result}")?;
    } else {
        writeln!(output, "{text}")?;
    }
    if metrics.paused {
        writeln!(io::stderr(), "Request limit reached. Resume with -c.")?;
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}
