#![recursion_limit = "256"]

mod commands;
mod headless;
mod preview;
mod utils;
use std::io::{IsTerminal as _, Write as _};

use std::process::ExitCode;

use clap::{CommandFactory as _, FromArgMatches as _, Parser as _, builder::TypedValueParser as _};
use commands::version;
use pank::{logs, modules, sessions, terminal};
use tracing::level_filters::LevelFilter;
use utils::output::Output;

const EXIT_LIMIT: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error(transparent)]
    Configuration(#[from] std::io::Error),
    #[error(transparent)]
    Headless(#[from] headless::Error),
    #[error(transparent)]
    Terminal(#[from] terminal::Error),
}

#[derive(Debug, clap::Parser)]
#[command(version = version::text(), about = "A programmable terminal coding assistant")]
struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,
    #[arg(
        long,
        value_name = "FILE",
        help = "Read user settings from this file independently of extension discovery"
    )]
    config: Option<std::path::PathBuf>,
    #[arg(
        long = "continue",
        short = 'c',
        help = "Resume the latest conversation in this project, or start fresh if none exists"
    )]
    continue_session: bool,
    #[arg(
        short = 'e',
        long,
        value_name = "PATH",
        help = "Load a Gleam view (theme.gleam), a listener (listeners/<id>.gleam), a provider (providers/<id>.gleam), or a trusted Scheme extension. Scheme files run in argument order."
    )]
    extension: Vec<std::path::PathBuf>,
    #[arg(
        long,
        help = "Discover trusted extensions here instead of PANK_EXTENSIONS_DIR or the config directory"
    )]
    extensions_dir: Option<std::path::PathBuf>,
    #[arg(
        long,
        help = "Print one JSON result instead of plain text (requires -p or piped input)"
    )]
    json: bool,
    #[arg(long, group = "preview")]
    list_models: bool,
    #[arg(
        long,
        help = "Use a local Responses server without sending credentials"
    )]
    local_port: Option<u16>,
    #[arg(
        long,
        value_name = "LEVEL",
        default_value = "info",
        value_parser = clap::builder::PossibleValuesParser::new(commands::logs::LEVELS)
            .try_map(|level| level.parse::<LevelFilter>()),
        help = "Set the detail of private local logs. Run `pank logs` for their location"
    )]
    log_level: LevelFilter,
    #[arg(
        long,
        help = "Skip extension discovery but keep bundled behavior and explicit -e files"
    )]
    no_extensions: bool,
    #[command(flatten)]
    options: pank::config::Options,
    #[arg(long, value_parser = pank::phase::parse, help = "Assign a PLAN.md phase (2 or 2.2) instead of a prompt")]
    phase: Option<pank::phase::Phase>,
    #[arg(
        short = 'p',
        long = "print",
        num_args = 0..=1,
        default_missing_value = "",
        value_name = "PROMPT",
        help = "Send one prompt with tools enabled, print the reply and exit. Piped stdin also runs one turn."
    )]
    print: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        num_args = 0..=1,
        default_missing_value = "",
        conflicts_with_all = ["continue_session", "resume"],
        help = "Pick a saved conversation in this project and start a new one that can read it, or use the one with this ID"
    )]
    reference: Option<String>,
    #[arg(
        long,
        value_name = "ID",
        num_args = 0..=1,
        default_missing_value = "",
        conflicts_with = "continue_session",
        help = "Pick a saved conversation in this project, or resume the one with this ID"
    )]
    resume: Option<String>,
    #[arg(long, value_name = "UUID", value_parser = sessions::identifier, conflicts_with_all = ["continue_session", "reference", "resume"], help = "Create or resume this exact conversation")]
    session_id: Option<sessions::Identifier>,
    #[arg(long, group = "preview")]
    show_config: bool,
    #[arg(long, group = "preview")]
    show_prompt: bool,
}

#[derive(Clone, Copy, Debug, clap::Subcommand)]
enum Command {
    #[command(about = "Copy a bundled extension into your configuration without overwriting edits")]
    Eject {
        #[arg(value_enum)]
        extension: modules::Extension,
    },
    #[command(about = "Show where private local logs are stored and how to change their detail")]
    Logs,
    #[command(about = "Show version and build metadata")]
    Version,
}

fn opening(arguments: &Arguments) -> sessions::Opening {
    if let Some(id) = &arguments.session_id {
        let selected = id.clone();
        return sessions::Opening::Exact(selected);
    }
    if let Some(id) = &arguments.resume {
        let selected = id.clone();
        return sessions::Opening::Resume(selected);
    }
    if let Some(id) = &arguments.reference {
        let selected = id.clone();
        return sessions::Opening::Reference(selected);
    }
    if arguments.continue_session {
        return sessions::Opening::Latest;
    }
    sessions::Opening::Fresh
}

fn run(command: Command) -> Output {
    match command {
        Command::Eject { extension } => commands::eject::run(extension),
        Command::Logs => commands::logs::run(),
        Command::Version => version::run(),
    }
}

async fn configure(args: &mut Arguments) -> std::io::Result<()> {
    let mut files = std::collections::BTreeMap::new();
    for path in &args.extension {
        let name = modules::explicit(path)?;
        let metadata = tokio::fs::metadata(path).await.map_err(|error| {
            let message = format!("{}: {error}", path.display());
            std::io::Error::other(message)
        })?;
        if !metadata.is_file() {
            let message = format!("Not an extension file: {}", path.display());
            let failure = std::io::Error::other(message);
            return Err(failure);
        }
        let source = path.clone();
        files.entry(name).or_insert_with(Vec::new).push(source);
    }
    let hashes = &mut args.options.prompt_files;
    for value in args
        .options
        .system_prompt
        .iter_mut()
        .chain(&mut args.options.append_system_prompt)
    {
        *value = pank::instructions::cli_prompt(value, hashes)
            .await
            .map_err(std::io::Error::other)?;
    }
    let sources = pank::config::Sources {
        options: std::mem::take(&mut args.options),
        config: args.config.take(),
        discover: !args.no_extensions,
        files,
    };
    pank::config::configure(sources)?;
    if args.extensions_dir.is_none() {
        args.extensions_dir = pank::config::variable("PANK_EXTENSIONS_DIR");
    }
    if !args.no_extensions
        && let Some(directory) = &args.extensions_dir
    {
        let metadata = tokio::fs::metadata(directory).await.map_err(|error| {
            let message = format!("{}: {error}", directory.display());
            std::io::Error::other(message)
        })?;
        if !metadata.is_dir() {
            let message = format!("Not an extension directory: {}", directory.display());
            let error = std::io::Error::other(message);
            return Err(error);
        }
    }
    Ok(())
}

async fn converse(mut arguments: Arguments) -> Result<ExitCode, Error> {
    let worker = std::env::current_exe()?;
    pank::runtime::initialize(&worker);
    configure(&mut arguments).await?;
    if let Some(phase) = arguments.phase.take() {
        if arguments
            .print
            .as_ref()
            .is_some_and(|text| !text.is_empty())
        {
            let error = std::io::Error::other("Use --phase or a prompt, not both");
            let failure = Error::Configuration(error);
            return Err(failure);
        }
        let assignment = preview::assignment(&arguments, phase).await?;
        arguments.print = Some(assignment);
    }
    if arguments.show_config || arguments.show_prompt || arguments.list_models {
        let text = preview::run(&arguments).await?;
        let mut output = std::io::stdout().lock();
        writeln!(output, "{text}")?;
        return Ok(ExitCode::SUCCESS);
    }
    if arguments.print.is_some() || arguments.json || !std::io::stdin().is_terminal() {
        let code = headless::run(arguments).await?;
        return Ok(code);
    }
    let opening = opening(&arguments);
    terminal::run(arguments.local_port, arguments.extensions_dir, opening).await?;
    Ok(ExitCode::SUCCESS)
}

fn discovery() -> Arguments {
    let mut args = std::env::args_os();
    let executable = args.next();
    let mut selected = Vec::from_iter(executable);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--") => break,
            Some("--extension" | "-e" | "--extensions-dir") => {
                selected.push(arg);
                let value = args.next();
                selected.extend(value);
            }
            Some("--no-extensions" | "--no-mcp") => selected.push(arg),
            Some(key)
                if key.starts_with("--extension=")
                    || key.starts_with("--extensions-dir=")
                    || key.starts_with("-e") =>
            {
                selected.push(arg);
            }
            _ => {}
        }
    }
    Arguments::parse_from(selected)
}

async fn parse() -> std::io::Result<Arguments> {
    let base = Arguments::command();
    if std::env::args_os().nth(1).is_some_and(|first| {
        matches!(first.to_str(), Some("-V" | "--version"))
            || base
                .get_subcommands()
                .any(|command| first == command.get_name())
    }) {
        let arguments = Arguments::parse();
        return Ok(arguments);
    }
    let selection = discovery();
    let directory = if selection.no_extensions {
        None
    } else if let Some(dir) = selection
        .extensions_dir
        .or_else(|| pank::config::variable("PANK_EXTENSIONS_DIR"))
    {
        Some(dir)
    } else {
        let root = pank::config::directory().map_err(std::io::Error::other)?;
        Some(root)
    };
    let root = directory.as_deref();
    let flags = modules::flags(root, &selection.extension, selection.options.no_mcp).await?;
    let command = pank::flags::extend(base, &flags)?;
    let mut matches = command.get_matches();
    let mut args = match Arguments::from_arg_matches_mut(&mut matches) {
        Ok(args) => args,
        Err(error) => error.exit(),
    };
    args.options.flags = pank::flags::settings(flags, &mut matches);
    Ok(args)
}

fn main() -> ExitCode {
    if std::env::args_os()
        .next()
        .is_some_and(|name| name == "pank-gleam")
    {
        return match pank_gleam::worker() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let parsing = parse();
    let arguments = match runtime.block_on(parsing) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(command) = arguments.command {
        let output = run(command);
        print!("{}", output.text);
        if output.success {
            return ExitCode::SUCCESS;
        }
        return ExitCode::FAILURE;
    }
    let context = runtime.enter();
    let journal = if arguments.list_models || arguments.show_prompt || arguments.show_config {
        None
    } else {
        match logs::start(arguments.log_level) {
            Ok(journal) => Some(journal),
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::FAILURE;
            }
        }
    };
    let session = converse(arguments);
    let result = runtime.block_on(session);
    if let Some(journal) = journal
        && let Err(error) = logs::finish(&journal)
    {
        eprintln!("{error}");
    }
    drop(context);
    runtime.shutdown_timeout(EXIT_LIMIT);
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
