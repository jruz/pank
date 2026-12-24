use crate::config::{self, Script, embedded};
use clap::ValueEnum as _;
use std::{ffi, io, path};

const DISPATCH: &str = include_str!("../extensions/tool-dispatch.scm");

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Extension {
    Activityline,
    Adapter,
    Agent,
    Block,
    Builtins,
    Codex,
    Commands,
    Config,
    Conversation,
    Facts,
    Handoff,
    Input,
    Instructions,
    Interface,
    Keybindings,
    Layout,
    Messages,
    Models,
    Mouse,
    Preview,
    Statusline,
    Stop,
    Theme,
    ToolView,
    Tools,
    Usage,
}

#[must_use]
pub fn file(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => "activityline.scm",
        Extension::Adapter => "adapter.scm",
        Extension::Agent => "agent.scm",
        Extension::Block => "block.scm",
        Extension::Builtins => "builtins.scm",
        Extension::Codex => "providers/codex.scm",
        Extension::Commands => "commands.scm",
        Extension::Config => "config.scm",
        Extension::Conversation => "conversation.scm",
        Extension::Facts => "facts.scm",
        Extension::Handoff => "handoff.scm",
        Extension::Input => "input.scm",
        Extension::Instructions => "instructions.scm",
        Extension::Interface => "interface.scm",
        Extension::Keybindings => "keybindings.scm",
        Extension::Layout => "layout.scm",
        Extension::Messages => "messages.scm",
        Extension::Models => "models.scm",
        Extension::Mouse => "mouse.scm",
        Extension::Preview => "preview.scm",
        Extension::Statusline => "statusline.scm",
        Extension::Stop => "stop.scm",
        Extension::Theme => "theme.scm",
        Extension::ToolView => "tool-view.scm",
        Extension::Tools => "tools.scm",
        Extension::Usage => "usage.scm",
    }
}

#[must_use]
pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => include_str!("../extensions/activityline.scm"),
        Extension::Adapter => include_str!("../extensions/adapter.scm"),
        Extension::Agent => include_str!("../extensions/agent.scm"),
        Extension::Block => "(define (render-block) \"\")",
        Extension::Builtins => include_str!("../extensions/builtins.scm"),
        Extension::Codex => include_str!("../extensions/providers/codex.scm"),
        Extension::Commands => include_str!("../extensions/commands.scm"),
        Extension::Config => include_str!("../extensions/config.scm"),
        Extension::Conversation => include_str!("../extensions/conversation.scm"),
        Extension::Facts => include_str!("../extensions/facts.scm"),
        Extension::Handoff => include_str!("../extensions/handoff.scm"),
        Extension::Input => include_str!("../extensions/input.scm"),
        Extension::Instructions => include_str!("../extensions/instructions.scm"),
        Extension::Interface => include_str!("../extensions/interface.scm"),
        Extension::Keybindings => include_str!("../extensions/keybindings.scm"),
        Extension::Layout => include_str!("../extensions/layout.scm"),
        Extension::Messages => include_str!("../extensions/messages.scm"),
        Extension::Models => include_str!("../extensions/models.scm"),
        Extension::Mouse => include_str!("../extensions/mouse.scm"),
        Extension::Preview => include_str!("../extensions/preview.scm"),
        Extension::Statusline => include_str!("../extensions/statusline.scm"),
        Extension::Stop => include_str!("../extensions/stop.scm"),
        Extension::Theme => include_str!("../extensions/theme.scm"),
        Extension::ToolView => include_str!("../extensions/tool-view.scm"),
        Extension::Tools => include_str!("../extensions/tools.scm"),
        Extension::Usage => include_str!("../extensions/usage.scm"),
    }
}

fn chain(extension: Extension) -> Vec<Extension> {
    if matches!(extension, Extension::Config) {
        return vec![Extension::Codex, Extension::Models, Extension::Config];
    }
    if matches!(extension, Extension::Models) {
        return vec![Extension::Codex, Extension::Models];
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
    let mut scripts = vec![embedded(bundled)];
    let overrides = config::overrides(local, bundled);
    scripts.extend(overrides);
    if matches!(extension, Extension::Tools) {
        let dispatcher = embedded(DISPATCH);
        scripts.push(dispatcher);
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
    let local = match path {
        Some(file) => config::source(file).await?,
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
        let layers = module(item, source).await?;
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
        .any(|script| matches!(script, Script::Local(..)))
}

fn basename(extension: Extension) -> &'static str {
    let name = file(extension);
    name.rsplit_once('/').map_or(name, |(_, base)| base)
}

pub fn explicit(path: &path::Path) -> io::Result<String> {
    let invalid = || {
        let message = format!(
            "Expected a Scheme extension such as theme.scm: {}",
            path.display()
        );
        io::Error::other(message)
    };
    let name = path
        .file_name()
        .and_then(ffi::OsStr::to_str)
        .filter(|_name| path.extension().is_some_and(|kind| kind == "scm"))
        .ok_or_else(invalid)?;
    if name == file(Extension::Config) {
        let error = io::Error::other("Use --config for config.scm");
        return Err(error);
    }
    let module = Extension::value_variants()
        .iter()
        .filter(|item| !matches!(item, Extension::Config | Extension::Block))
        .map(|item| basename(*item))
        .filter(|candidate| {
            name == *candidate
                || name
                    .strip_suffix(candidate)
                    .is_some_and(|prefix| prefix.ends_with('-'))
        })
        .max_by_key(|candidate| candidate.len());
    let selected = match module {
        Some(candidate) => candidate,
        None => name,
    };
    let key = selected.to_owned();
    Ok(key)
}
