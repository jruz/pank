mod capabilities;
mod commands;
mod editor;
mod extensions;
mod footer;
mod headless;
mod herdr;
mod highlight;
mod modal;
mod orchestration;
mod roles;
mod session;
mod terminal;
mod theme;
mod tool_log;
mod transcript;
mod ui;
mod utils;
mod workers;
use std::io::IsTerminal as _;

use std::process::ExitCode;

use clap::Parser as _;
use commands::version;
use utils::output::Output;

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
        help = "Load a trusted Scheme file by extension name, for example custom-theme.scm. Repeatable; files for the same extension run in argument order."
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
    #[arg(
        long,
        help = "Use a local Responses server without sending credentials"
    )]
    local_port: Option<u16>,
    #[arg(
        long,
        help = "Skip extension discovery but keep bundled behavior and explicit -e files"
    )]
    no_extensions: bool,
    #[arg(
        short = 'p',
        long = "print",
        value_name = "PROMPT",
        help = "Send one prompt with tools enabled, print the reply and exit. Piped stdin also runs one turn."
    )]
    print: Option<String>,
}

#[derive(Clone, Copy, Debug, clap::Subcommand)]
enum Command {
    #[command(about = "Copy a bundled extension into your configuration without overwriting edits")]
    Eject {
        #[arg(value_enum)]
        extension: extensions::Extension,
    },
    #[command(about = "Show version and build metadata")]
    Version,
}

fn run(command: Command) -> Output {
    match command {
        Command::Eject { extension } => commands::eject::run(extension),
        Command::Version => version::run(),
    }
}

async fn configure(args: &mut Arguments) -> std::io::Result<()> {
    let mut files = std::collections::BTreeMap::new();
    for path in &args.extension {
        let name = extensions::explicit(path)?;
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
    let sources = pank::config::Sources {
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

#[tokio::main]
async fn main() -> ExitCode {
    let mut arguments = Arguments::parse();
    let Some(command) = arguments.command else {
        if let Err(error) = configure(&mut arguments).await {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
        if arguments.print.is_some() || arguments.json || !std::io::stdin().is_terminal() {
            return match headless::run(arguments).await {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        if let Err(error) = terminal::run(
            arguments.local_port,
            arguments.extensions_dir,
            arguments.continue_session,
        )
        .await
        {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    };
    let output = run(command);
    print!("{}", output.text);
    if output.success {
        return ExitCode::SUCCESS;
    }
    ExitCode::FAILURE
}
