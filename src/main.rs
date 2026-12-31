#![recursion_limit = "256"]

mod cli;
mod commands;
mod headless;
mod preview;
mod utils;
use std::io::{IsTerminal as _, Write as _};

use std::process::ExitCode;

use clap::Parser as _;
use cli::{Arguments, Command};
use pank::{logs, modules, terminal};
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

fn run(command: Command) -> Output {
    match command {
        Command::Eject { extension } => commands::eject::run(extension),
        Command::Logs => commands::logs::run(),
        Command::Version => commands::version::run(),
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
        files.insert(name, source);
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

#[cfg(not(target_os = "linux"))]
async fn snapshot_worker() -> std::io::Result<(tempfile::TempDir, std::path::PathBuf)> {
    let executable = std::env::current_exe()?;
    let directory = tempfile::tempdir()?;
    let worker = directory.path().join("pank-gleam");
    tokio::fs::copy(executable, &worker).await?;
    Ok((directory, worker))
}

async fn converse(mut arguments: Arguments) -> Result<ExitCode, Error> {
    #[cfg(target_os = "linux")]
    let worker = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let (_directory, worker) = snapshot_worker().await?;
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
    let opening = cli::opening(&arguments);
    terminal::run(
        &worker,
        arguments.local_port,
        arguments.extensions_dir,
        opening,
    )
    .await?;
    Ok(ExitCode::SUCCESS)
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
    let arguments = Arguments::parse();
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
