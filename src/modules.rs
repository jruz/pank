use crate::config::{self, Script, embedded};
use clap::ValueEnum as _;
use std::{ffi, io, path};

const DISPATCHERS: [(Extension, &str); 5] = [
    (
        Extension::Exa,
        include_str!("../extensions/exa-dispatch.scm"),
    ),
    (
        Extension::Mcp,
        include_str!("../extensions/mcp-dispatch.scm"),
    ),
    (
        Extension::Messenger,
        include_str!("../extensions/messenger-dispatch.scm"),
    ),
    (
        Extension::Tools,
        include_str!("../extensions/tool-dispatch.scm"),
    ),
    (
        Extension::Woodpecker,
        include_str!("../extensions/woodpecker-dispatch.scm"),
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Extension {
    Accounts,
    Activityline,
    Agent,
    Block,
    Commands,
    Config,
    Conversation,
    Exa,
    Facts,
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
    Preview,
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
        Extension::Agent => "agent.scm",
        Extension::Block => "block.gleam",
        Extension::Commands => "commands.gleam",
        Extension::Conversation => "conversation.gleam",
        Extension::Config => "config.gleam",
        Extension::Exa => "exa.scm",
        Extension::Facts => "facts.gleam",
        Extension::Help => "help.gleam",
        Extension::Input => "input.gleam",
        Extension::Instructions => "instructions.gleam",
        Extension::Interface => "interface.gleam",
        Extension::Keybindings => "keybindings.gleam",
        Extension::Lifecycle => "lifecycle.gleam",
        Extension::Layout => "layout.gleam",
        Extension::Mcp => "mcp.scm",
        Extension::Messages => "messages.gleam",
        Extension::Messenger => "messenger.scm",
        Extension::Models => "models.gleam",
        Extension::Mouse => "mouse.gleam",
        Extension::Preview => "preview.gleam",
        Extension::Statusline => "statusline.gleam",
        Extension::Stop => "stop.gleam",
        Extension::Theme => "theme.gleam",
        Extension::ToolView => "tool_view.gleam",
        Extension::Tools => "tools.scm",
        Extension::Woodpecker => "woodpecker.scm",
    }
}

#[must_use]
pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => include_str!("../extensions/src/activityline.gleam"),
        Extension::Accounts => include_str!("../extensions/src/accounts.gleam"),
        Extension::Agent => include_str!("../extensions/agent.scm"),
        Extension::Block => include_str!("../extensions/src/block.gleam"),
        Extension::Commands => include_str!("../extensions/src/commands.gleam"),
        Extension::Conversation => include_str!("../extensions/src/conversation.gleam"),
        Extension::Config => include_str!("../extensions/src/config.gleam"),
        Extension::Exa => include_str!("../extensions/exa.scm"),
        Extension::Facts => include_str!("../extensions/src/facts.gleam"),
        Extension::Help => include_str!("../extensions/src/help.gleam"),
        Extension::Input => include_str!("../extensions/src/input.gleam"),
        Extension::Instructions => include_str!("../extensions/src/instructions.gleam"),
        Extension::Interface => include_str!("../extensions/src/interface.gleam"),
        Extension::Keybindings => include_str!("../extensions/src/keybindings.gleam"),
        Extension::Lifecycle => include_str!("../extensions/src/lifecycle.gleam"),
        Extension::Layout => include_str!("../extensions/src/layout.gleam"),
        Extension::Mcp => include_str!("../extensions/mcp.scm"),
        Extension::Messages => include_str!("../extensions/src/messages.gleam"),
        Extension::Messenger => include_str!("../extensions/messenger.scm"),
        Extension::Models => include_str!("../extensions/src/models.gleam"),
        Extension::Mouse => include_str!("../extensions/src/mouse.gleam"),
        Extension::Preview => include_str!("../extensions/src/preview.gleam"),
        Extension::Statusline => include_str!("../extensions/src/statusline.gleam"),
        Extension::Stop => include_str!("../extensions/src/stop.gleam"),
        Extension::Theme => include_str!("../extensions/src/theme.gleam"),
        Extension::ToolView => include_str!("../extensions/src/tool_view.gleam"),
        Extension::Tools => include_str!("../extensions/tools.scm"),
        Extension::Woodpecker => include_str!("../extensions/woodpecker.scm"),
    }
}

fn chain(extension: Extension) -> Vec<Extension> {
    let name = file(extension);
    if path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gleam"))
    {
        return Vec::new();
    }

    if matches!(extension, Extension::Mcp) {
        return vec![Extension::Mcp];
    }
    vec![extension]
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

fn assemble(extension: Extension, local: Vec<Script>) -> Vec<Script> {
    let bundled = source(extension);
    let mut scripts = config::layers(bundled, local);
    for (module, dispatch) in DISPATCHERS {
        if module == extension {
            let dispatcher = embedded(dispatch);
            scripts.push(dispatcher);
        }
    }
    scripts
}

#[must_use]
pub fn bundled(extension: Extension) -> Vec<Script> {
    chain(extension)
        .into_iter()
        .flat_map(|module| {
            let local = Vec::new();
            assemble(module, local)
        })
        .collect()
}

pub async fn module(extension: Extension, path: Option<&path::Path>) -> io::Result<Vec<Script>> {
    let name = file(extension);
    let local = match path {
        Some(script) => config::source(script, name).await?,
        None => Vec::new(),
    };
    let scripts = assemble(extension, local);
    Ok(scripts)
}

pub async fn scripts(extension: Extension, directory: &path::Path) -> io::Result<Vec<Script>> {
    let mut scripts = Vec::new();
    for item in chain(extension) {
        let path = location(item, directory)?;
        let file = path.as_path();
        let source = Some(file);
        let assembly = module(item, source);
        let layers = Box::pin(assembly).await?;
        scripts.extend(layers);
    }
    Ok(scripts)
}

#[must_use]
pub fn is_bundled(name: &str) -> bool {
    Extension::value_variants()
        .iter()
        .any(|item| !matches!(item, Extension::Block) && file(*item) == name)
}

#[must_use]
pub fn customized(scripts: &[Script]) -> bool {
    scripts
        .iter()
        .any(|script| !matches!(script, Script::Embedded(_)))
}

fn basename(extension: Extension) -> &'static str {
    let name = file(extension);
    name.rsplit_once('/').map_or(name, |(_, base)| base)
}

pub fn explicit(path: &path::Path) -> io::Result<String> {
    if path
        .parent()
        .is_some_and(|parent| parent.ends_with("providers"))
        && let Some(file) = path.file_name().and_then(ffi::OsStr::to_str)
    {
        if path.extension().is_some_and(|kind| kind == "scm") {
            let reason = format!("Replace providers/{file} with a Gleam provider");
            let error = io::Error::other(reason);
            return Err(error);
        }
        if path.extension().is_some_and(|kind| kind == "gleam") {
            return Ok(format!("{}{file}", config::PROVIDERS));
        }
    }
    let invalid = || {
        let message = format!("Expected a Gleam or Scheme extension: {}", path.display());
        io::Error::other(message)
    };
    let name = path
        .file_name()
        .and_then(ffi::OsStr::to_str)
        .filter(|_name| {
            path.extension()
                .is_some_and(|kind| kind == "scm" || kind == "gleam")
        })
        .ok_or_else(invalid)?;
    if path
        .parent()
        .is_some_and(|parent| parent.ends_with(config::LISTENERS))
        && path.extension().is_some_and(|kind| kind == "gleam")
    {
        if config::listener_id(name).is_none() {
            let reason = format!("Expected a snake_case listener name: {name}");
            let error = io::Error::other(reason);
            return Err(error);
        }
        let key = format!("{}{name}", config::LISTENERS);
        return Ok(key);
    }
    config::check_migration(name)?;
    if name == file(Extension::Config) {
        let error = io::Error::other("Use --config for config.gleam");
        return Err(error);
    }
    let provider = path
        .parent()
        .is_some_and(|parent| parent.ends_with("providers"));
    let module = Extension::value_variants()
        .iter()
        .filter(|item| !matches!(item, Extension::Config | Extension::Block))
        .filter(|item| !provider || file(**item).starts_with(config::PROVIDERS))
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
        None if provider => format!("{}{name}", config::PROVIDERS),
        None => name.to_owned(),
    };
    Ok(key)
}
pub async fn flags(
    directory: Option<&path::Path>,
    files: &[path::PathBuf],
    no_mcp: bool,
) -> io::Result<Vec<crate::flags::Declaration>> {
    let mut paths = Vec::new();
    if let Some(root) = directory {
        let names = config::names(root).await?;

        for name in names {
            if name != "config.scm" && !(no_mcp && name == "mcp.scm") {
                let file = root.join(name);
                paths.push(file);
            }
        }
    }
    for file in files {
        let name = explicit(file)?;
        if path::Path::new(&name)
            .extension()
            .is_none_or(|ext| ext != "gleam")
            && (!no_mcp || name != "mcp.scm")
        {
            let path = file.clone();
            paths.push(path);
        }
    }
    let mut declarations = Vec::new();
    for file in paths {
        let source = crate::local_text::read(&file)
            .await
            .map_err(|error| io::Error::other(format!("{}: {error}", file.display())))?;
        let flags = crate::flags::parse(&source)
            .map_err(|error| io::Error::other(format!("{}: {error}", file.display())))?;
        declarations.extend(flags);
    }
    Ok(declarations)
}
