use crate::commands;
use clap::builder::TypedValueParser as _;
use pank::{modules, sessions};
use tracing::level_filters::LevelFilter;

#[derive(Debug, clap::Parser)]
#[command(version = commands::version::text(), about = "A programmable terminal coding assistant")]
#[command(next_display_order = 2)]
pub struct Arguments {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[arg(
        long,
        value_name = "FILE",
        display_order = 0,
        help = "Read user settings from this file independently of extension discovery"
    )]
    pub config: Option<std::path::PathBuf>,
    #[arg(
        short = 'e',
        long,
        value_name = "PATH",
        help = "Load a Gleam extension, listener (listeners/<id>.gleam), or provider (providers/<id>.gleam)."
    )]
    pub extension: Vec<std::path::PathBuf>,
    #[arg(
        long,
        help = "Discover trusted extensions here instead of PANK_EXTENSIONS_DIR or the config directory"
    )]
    pub extensions_dir: Option<std::path::PathBuf>,
    #[arg(
        long,
        help = "Print one JSON result instead of plain text (requires -p or piped input)"
    )]
    pub json: bool,
    #[arg(long, group = "preview")]
    pub list_models: bool,
    #[arg(
        long,
        help = "Use a local Responses server without sending credentials"
    )]
    pub local_port: Option<u16>,
    #[arg(
        long,
        value_name = "LEVEL",
        default_value = "info",
        value_parser = clap::builder::PossibleValuesParser::new(commands::logs::LEVELS)
            .try_map(|level| level.parse::<LevelFilter>()),
        help = "Set the detail of private local logs. Run `pank logs` for their location"
    )]
    pub log_level: LevelFilter,
    #[arg(
        long,
        help = "Skip extension discovery but keep bundled behavior and explicit -e files"
    )]
    pub no_extensions: bool,
    #[command(flatten)]
    pub options: pank::config::Options,
    #[arg(long, value_parser = pank::phase::parse, help = "Assign a PLAN.md phase (2 or 2.2) instead of a prompt")]
    pub phase: Option<pank::phase::Phase>,
    #[arg(
        short = 'p',
        long = "print",
        num_args = 0..=1,
        default_missing_value = "",
        value_name = "PROMPT",
        help = "Send one prompt with tools enabled, print the reply and exit. Piped stdin also runs one turn."
    )]
    pub print: Option<String>,
    #[command(flatten)]
    pub session: Selectors,
    #[arg(long, group = "preview")]
    pub show_config: bool,
    #[arg(long, group = "preview")]
    pub show_prompt: bool,
}

#[derive(Debug, clap::Args)]
pub struct Selectors {
    #[arg(
        long = "continue",
        short = 'c',
        display_order = 1,
        help = "Resume the latest conversation in this project, or start fresh if none exists"
    )]
    continue_session: bool,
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
}

#[derive(Clone, Copy, Debug, clap::Subcommand)]
pub enum Command {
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

pub fn opening(arguments: &Arguments) -> sessions::Opening {
    let session = &arguments.session;
    if let Some(id) = &session.session_id {
        let selected = id.clone();
        return sessions::Opening::Exact(selected);
    }
    if let Some(id) = &session.resume {
        let selected = id.clone();
        return sessions::Opening::Resume(selected);
    }
    if let Some(id) = &session.reference {
        let selected = id.clone();
        return sessions::Opening::Reference(selected);
    }
    if session.continue_session {
        return sessions::Opening::Latest;
    }
    sessions::Opening::Fresh
}
