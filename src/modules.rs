use crate::config;
use clap::ValueEnum as _;
use std::{ffi, io, path};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Extension {
    Accounts,
    Activityline,
    Agent,
    Block,
    Cache,
    Commands,
    Config,
    Conversation,
    Exa,
    Facts,
    Goal,
    Help,
    Input,
    Instructions,
    Interface,
    Keybindings,
    Layout,
    Lifecycle,
    Mcp,
    Messages,
    Messenger,
    Models,
    Mouse,
    Statusline,
    Stop,
    Theme,
    ToolView,
    Tools,
    Woodpecker,
}

#[must_use]
pub fn file(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => "activityline.gleam",
        Extension::Accounts => "accounts.gleam",
        Extension::Agent => "agent.gleam",
        Extension::Block => "block.gleam",
        Extension::Cache => "cache.gleam",
        Extension::Commands => "commands.gleam",
        Extension::Conversation => "conversation.gleam",
        Extension::Config => "config.gleam",
        Extension::Exa => "listeners/exa.gleam",
        Extension::Goal => "listeners/goal.gleam",
        Extension::Facts => "facts.gleam",
        Extension::Help => "help.gleam",
        Extension::Input => "input.gleam",
        Extension::Instructions => "instructions.gleam",
        Extension::Interface => "interface.gleam",
        Extension::Keybindings => "keybindings.gleam",
        Extension::Lifecycle => "lifecycle.gleam",
        Extension::Layout => "layout.gleam",
        Extension::Mcp => "mcp.gleam",
        Extension::Messages => "messages.gleam",
        Extension::Messenger => "listeners/messenger.gleam",
        Extension::Models => "models.gleam",
        Extension::Mouse => "mouse.gleam",
        Extension::Statusline => "statusline.gleam",
        Extension::Stop => "stop.gleam",
        Extension::Theme => "theme.gleam",
        Extension::ToolView => "tool_view.gleam",
        Extension::Tools => "tools.gleam",
        Extension::Woodpecker => "listeners/woodpecker.gleam",
    }
}

#[must_use]
pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => include_str!("../extensions/src/activityline.gleam"),
        Extension::Accounts => include_str!("../extensions/src/accounts.gleam"),
        Extension::Agent => include_str!("../extensions/src/agent.gleam"),
        Extension::Block => include_str!("../extensions/src/block.gleam"),
        Extension::Cache => include_str!("../extensions/src/cache.gleam"),
        Extension::Commands => include_str!("../extensions/src/commands.gleam"),
        Extension::Conversation => include_str!("../extensions/src/conversation.gleam"),
        Extension::Config => include_str!("../extensions/src/config.gleam"),
        Extension::Exa => include_str!("../extensions/src/listeners/exa.gleam"),
        Extension::Goal => include_str!("../extensions/src/listeners/goal.gleam"),
        Extension::Facts => include_str!("../extensions/src/facts.gleam"),
        Extension::Help => include_str!("../extensions/src/help.gleam"),
        Extension::Input => include_str!("../extensions/src/input.gleam"),
        Extension::Instructions => include_str!("../extensions/src/instructions.gleam"),
        Extension::Interface => include_str!("../extensions/src/interface.gleam"),
        Extension::Keybindings => include_str!("../extensions/src/keybindings.gleam"),
        Extension::Lifecycle => include_str!("../extensions/src/lifecycle.gleam"),
        Extension::Layout => include_str!("../extensions/src/layout.gleam"),
        Extension::Mcp => include_str!("../extensions/src/mcp.gleam"),
        Extension::Messages => include_str!("../extensions/src/messages.gleam"),
        Extension::Messenger => include_str!("../extensions/src/listeners/messenger.gleam"),
        Extension::Models => include_str!("../extensions/src/models.gleam"),
        Extension::Mouse => include_str!("../extensions/src/mouse.gleam"),
        Extension::Statusline => include_str!("../extensions/src/statusline.gleam"),
        Extension::Stop => include_str!("../extensions/src/stop.gleam"),
        Extension::Theme => include_str!("../extensions/src/theme.gleam"),
        Extension::ToolView => include_str!("../extensions/src/tool_view.gleam"),
        Extension::Tools => include_str!("../extensions/src/tools.gleam"),
        Extension::Woodpecker => include_str!("../extensions/src/listeners/woodpecker.gleam"),
    }
}

pub async fn read_gleam(directory: &path::Path, extension: Extension) -> io::Result<String> {
    let name = file(extension);
    if let Some(selected) = config::gleam(name) {
        return crate::local_text::read(selected).await.map_err(|error| {
            let reason = format!("{}: {error}", selected.display());
            io::Error::other(reason)
        });
    }
    if config::discover() {
        let path = directory.join(name);
        if let Some(text) = config::optional(&path).await? {
            return Ok(text);
        }
    }
    let bundled = source(extension).to_owned();
    Ok(bundled)
}

pub fn location(extension: Extension, directory: &path::Path) -> io::Result<path::PathBuf> {
    let name = file(extension);
    if matches!(extension, Extension::Config) {
        let root = config::directory().map_err(io::Error::other)?;
        let settings = root.join(name);
        return Ok(settings);
    }
    let path = directory.join(name);
    Ok(path)
}

fn basename(extension: Extension) -> &'static str {
    let name = file(extension);
    name.rsplit_once('/').map_or(name, |(_, base)| base)
}

pub fn explicit(path: &path::Path) -> io::Result<String> {
    let invalid = || {
        let message = format!("Expected a Gleam extension: {}", path.display());
        io::Error::other(message)
    };
    let name = path
        .file_name()
        .and_then(ffi::OsStr::to_str)
        .filter(|_| path.extension().is_some_and(|kind| kind == "gleam"))
        .ok_or_else(invalid)?;
    if let Some(parent) = path.parent()
        && parent
            .parent()
            .is_some_and(|root| root.ends_with(config::PROVIDERS))
    {
        let provider = parent
            .file_name()
            .and_then(ffi::OsStr::to_str)
            .ok_or_else(invalid)?;
        let key = format!("{}{provider}/{name}", config::PROVIDERS);
        if config::is_registration(&key) {
            return Ok(key);
        }
        let error = invalid();
        return Err(error);
    }
    if path
        .parent()
        .is_some_and(|parent| parent.ends_with(config::PROVIDERS))
    {
        return Ok(format!("{}{name}", config::PROVIDERS));
    }
    if path
        .parent()
        .is_some_and(|parent| parent.ends_with(config::LISTENERS))
    {
        if config::listener_id(name).is_none() {
            let reason = format!("Expected a snake_case listener name: {name}");
            let error = io::Error::other(reason);
            return Err(error);
        }
        let key = format!("{}{name}", config::LISTENERS);
        return Ok(key);
    }
    if let Some(handler) = crate::providers::handlers()?
        .iter()
        .find(|handler| path.ends_with(handler.file))
    {
        let key = handler.file.to_owned();
        return Ok(key);
    }
    if name == file(Extension::Config) {
        let error = io::Error::other("Use --config for config.gleam");
        return Err(error);
    }
    let module = Extension::value_variants()
        .iter()
        .filter(|item| !matches!(item, Extension::Config | Extension::Block))
        .filter(|item| {
            let candidate = basename(**item);
            name == candidate
                || name
                    .strip_suffix(candidate)
                    .is_some_and(|prefix| prefix.ends_with('-'))
        })
        .max_by_key(|item| basename(**item).len());
    let key = match module {
        Some(item) => file(*item).to_owned(),
        None => name.to_owned(),
    };
    Ok(key)
}
