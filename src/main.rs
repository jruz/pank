mod commands;
mod editor;
mod extensions;
mod footer;
mod herdr;
mod highlight;
mod modal;
mod terminal;
mod theme;
mod transcript;
mod utils;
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
        long = "continue",
        short = 'c',
        help = "Resume the latest conversation in this project, or start fresh if none exists"
    )]
    continue_session: bool,
    #[arg(
        long,
        help = "Watch this trusted extension directory instead of the user configuration"
    )]
    extensions_dir: Option<std::path::PathBuf>,
    #[arg(
        long,
        help = "Use a local Responses server without sending credentials"
    )]
    local_port: Option<u16>,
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

#[tokio::main]
async fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let Some(command) = arguments.command else {
        if std::io::stdin().is_terminal()
            && let Err(error) = terminal::run(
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
