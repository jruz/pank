mod commands;
mod terminal;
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
        long,
        help = "Use a local Responses server without sending credentials"
    )]
    local_port: Option<u16>,
}

#[derive(Clone, Copy, Debug, clap::Subcommand)]
enum Command {
    #[command(about = "Show version and build metadata")]
    Version,
}

fn run(command: Command) -> Output {
    match command {
        Command::Version => version::run(),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let Some(command) = arguments.command else {
        if std::io::stdin().is_terminal()
            && let Err(error) = terminal::run(arguments.local_port).await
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
