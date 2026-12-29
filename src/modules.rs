use crate::config::{self, Script, embedded};
use clap::ValueEnum as _;
use std::{ffi, io, path};

const DISPATCHERS: [(Extension, &str); 7] = [
    (
        Extension::Accounts,
        include_str!("../extensions/accounts-dispatch.scm"),
    ),
    (
        Extension::CodexModels,
        include_str!("../extensions/codex-models-dispatch.scm"),
    ),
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

const PROVIDERS: &[Extension] = &[
    Extension::Providers,
    Extension::Adapter,
    Extension::Codex,
    Extension::Openai,
    Extension::Deepseek,
    Extension::Claude,
    Extension::Agy,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Extension {
    Accounts,
    Activityline,
    Adapter,
    Agent,
    Agy,
    Block,
    Builtins,
    Claude,
    Codex,
    CodexModels,
    Commands,
    Config,
    Context,
    Conversation,
    Deepseek,
    DeepseekAccount,
    Exa,
    Facts,
    Handoff,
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
    Openai,
    Preview,
    Providers,
    Sessions,
    Statusline,
    Stop,
    Theme,
    ToolView,
    Tools,
    Usage,
    Woodpecker,
}

#[must_use]
pub fn file(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => "activityline.scm",
        Extension::Accounts => "accounts.scm",
        Extension::Adapter => "adapter.scm",
        Extension::Agent => "agent.scm",
        Extension::Agy => "providers/agy.scm",
        Extension::Claude => "providers/claude.scm",
        Extension::Block => "block.gleam",
        Extension::Builtins => "builtins.scm",
        Extension::Codex => "providers/codex.scm",
        Extension::CodexModels => "codex-models.scm",
        Extension::Commands => "commands.scm",
        Extension::Config => "config.scm",
        Extension::Context => "context.scm",
        Extension::Conversation => "conversation.scm",
        Extension::DeepseekAccount => "deepseek-account.scm",
        Extension::Deepseek => "providers/deepseek.scm",
        Extension::Exa => "exa.scm",
        Extension::Facts => "facts.gleam",
        Extension::Handoff => "handoff.scm",
        Extension::Help => "help.scm",
        Extension::Input => "input.gleam",
        Extension::Instructions => "instructions.scm",
        Extension::Interface => "interface.gleam",
        Extension::Keybindings => "keybindings.gleam",
        Extension::Lifecycle => "lifecycle.scm",
        Extension::Layout => "layout.gleam",
        Extension::Mcp => "mcp.scm",
        Extension::Messages => "messages.scm",
        Extension::Messenger => "messenger.scm",
        Extension::Models => "models.scm",
        Extension::Mouse => "mouse.gleam",
        Extension::Openai => "providers/openai.scm",
        Extension::Preview => "preview.scm",
        Extension::Providers => "providers.scm",
        Extension::Sessions => "sessions.scm",
        Extension::Statusline => "statusline.gleam",
        Extension::Stop => "stop.scm",
        Extension::Theme => "theme.gleam",
        Extension::ToolView => "tool-view.scm",
        Extension::Tools => "tools.scm",
        Extension::Usage => "usage.scm",
        Extension::Woodpecker => "woodpecker.scm",
    }
}

#[must_use]
pub fn source(extension: Extension) -> &'static str {
    match extension {
        Extension::Activityline => include_str!("../extensions/activityline.scm"),
        Extension::Accounts => include_str!("../extensions/accounts.scm"),
        Extension::Adapter => include_str!("../extensions/adapter.scm"),
        Extension::Agent => include_str!("../extensions/agent.scm"),
        Extension::Agy => include_str!("../extensions/providers/agy.scm"),
        Extension::Claude => include_str!("../extensions/providers/claude.scm"),
        Extension::Block => include_str!("../extensions/src/block.gleam"),
        Extension::Builtins => include_str!("../extensions/builtins.scm"),
        Extension::Codex => include_str!("../extensions/providers/codex.scm"),
        Extension::CodexModels => include_str!("../extensions/codex-models.scm"),
        Extension::Commands => include_str!("../extensions/commands.scm"),
        Extension::Config => include_str!("../extensions/config.scm"),
        Extension::Context => include_str!("../extensions/context.scm"),
        Extension::Conversation => include_str!("../extensions/conversation.scm"),
        Extension::DeepseekAccount => include_str!("../extensions/deepseek-account.scm"),
        Extension::Deepseek => include_str!("../extensions/providers/deepseek.scm"),
        Extension::Exa => include_str!("../extensions/exa.scm"),
        Extension::Facts => include_str!("../extensions/src/facts.gleam"),
        Extension::Handoff => include_str!("../extensions/handoff.scm"),
        Extension::Help => include_str!("../extensions/help.scm"),
        Extension::Input => include_str!("../extensions/src/input.gleam"),
        Extension::Instructions => include_str!("../extensions/instructions.scm"),
        Extension::Interface => include_str!("../extensions/src/interface.gleam"),
        Extension::Keybindings => include_str!("../extensions/src/keybindings.gleam"),
        Extension::Lifecycle => include_str!("../extensions/lifecycle.scm"),
        Extension::Layout => include_str!("../extensions/src/layout.gleam"),
        Extension::Mcp => include_str!("../extensions/mcp.scm"),
        Extension::Messages => include_str!("../extensions/messages.scm"),
        Extension::Messenger => include_str!("../extensions/messenger.scm"),
        Extension::Models => include_str!("../extensions/models.scm"),
        Extension::Mouse => include_str!("../extensions/src/mouse.gleam"),
        Extension::Openai => include_str!("../extensions/providers/openai.scm"),
        Extension::Preview => include_str!("../extensions/preview.scm"),
        Extension::Providers => include_str!("../extensions/providers.scm"),
        Extension::Sessions => include_str!("../extensions/sessions.scm"),
        Extension::Statusline => include_str!("../extensions/src/statusline.gleam"),
        Extension::Stop => include_str!("../extensions/stop.scm"),
        Extension::Theme => include_str!("../extensions/src/theme.gleam"),
        Extension::ToolView => include_str!("../extensions/tool-view.scm"),
        Extension::Tools => include_str!("../extensions/tools.scm"),
        Extension::Usage => include_str!("../extensions/usage.scm"),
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
    if matches!(extension, Extension::DeepseekAccount) {
        return vec![
            Extension::Providers,
            Extension::Adapter,
            Extension::Deepseek,
            extension,
        ];
    }
    if matches!(extension, Extension::Providers) {
        return PROVIDERS.to_vec();
    }
    if matches!(extension, Extension::Config) {
        return [PROVIDERS, &[Extension::Models, Extension::Config]].concat();
    }
    if matches!(extension, Extension::Mcp) {
        let settings = [Extension::Models, Extension::Config, Extension::Mcp];
        return [PROVIDERS, &settings].concat();
    }
    if matches!(extension, Extension::Activityline) {
        return vec![
            Extension::Usage,
            Extension::ToolView,
            Extension::Activityline,
        ];
    }
    if matches!(extension, Extension::ToolView) {
        return vec![Extension::Usage, Extension::ToolView];
    }
    if matches!(extension, Extension::Context) {
        return vec![Extension::Usage, Extension::Context];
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

async fn custom_providers(directory: &path::Path) -> io::Result<Vec<Script>> {
    let mut scripts = Vec::new();
    for name in config::providers(directory).await? {
        if is_bundled(&name) {
            continue;
        }
        let path = directory.join(&name);
        let source = config::source(&path, &name).await?;
        scripts.extend(source);
    }
    Ok(scripts)
}

fn provider(extension: Extension) -> Option<&'static str> {
    file(extension)
        .strip_prefix(config::PROVIDERS)?
        .strip_suffix(".scm")
}

pub async fn scripts(extension: Extension, directory: &path::Path) -> io::Result<Vec<Script>> {
    let mut scripts = Vec::new();
    for item in chain(extension) {
        let path = location(item, directory)?;
        let file = path.as_path();
        let source = Some(file);
        let assembly = module(item, source);
        let mut layers = Box::pin(assembly).await?;
        if let Some(name) = provider(item) {
            let restoration = config::models(name);
            let saved = Box::pin(restoration).await?;
            layers.splice(0..0, saved);
        }
        scripts.extend(layers);
        if PROVIDERS.last() == Some(&item) {
            let discovery = custom_providers(directory);
            let custom = Box::pin(discovery).await?;
            scripts.extend(custom);
        }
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
        let error = io::Error::other("Use --config for config.scm");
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
        let mut names = config::names(root).await?;
        let providers = config::providers(root).await?;
        names.extend(providers);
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
